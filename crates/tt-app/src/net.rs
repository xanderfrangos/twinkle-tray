//! HTTP for the update check and download, geolocation and the usage ping,
//! through WinHTTP.
//!
//! Port: the JavaScript used Node's `fetch` and axios (`ga4-mp`). WinHTTP is
//! Windows' own HTTP stack, so the app needs no TLS library of its own, uses
//! the system's certificates, and follows the system proxy settings as
//! Chromium's network stack did (plan section 6 had suggested `ureq` or
//! `reqwest`).
//!
//! Every call here blocks. The `*_async` wrappers run them on tokio's
//! blocking threads, so the core thread never waits on the network.

use std::io::Write;
use std::path::{Path, PathBuf};
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_RAW_HEADERS_CRLF,
    WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetTimeouts,
};
use windows::core::{HSTRING, PCWSTR};

/// What the requests call themselves. GitHub's API refuses requests without
/// a user agent. Generic on purpose: nothing about the user or the machine.
const USER_AGENT: &str = "Twinkle-Tray";

/// Limits for resolving, connecting, sending and each receive, in ms.
const TIMEOUT_MS: i32 = 30_000;

/// A response with its body read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    /// Header names as sent, in order.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    /// The first header with this name, ignoring case.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// The body as text (lossy, as `response.text()` decodes UTF-8).
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// `GET url`.
pub fn get(url: &str) -> Result<Response, String> {
    let mut body = Vec::new();
    let (status, headers) = request("GET", url, None, &mut |chunk| {
        body.extend_from_slice(chunk);
        Ok(())
    })?;
    Ok(Response {
        status,
        headers,
        body,
    })
}

/// `POST url` with a JSON body, as axios sends an object. Returns the status.
pub fn post_json(url: &str, json: &str) -> Result<u16, String> {
    let (status, _) = request(
        "POST",
        url,
        Some(("application/json", json.as_bytes())),
        &mut |_| Ok(()),
    )?;
    Ok(status)
}

/// `GET url` into a file, calling `progress` with the bytes written so far
/// after each chunk. Returns the size written. Fails on an HTTP error status
/// (`!update.ok`), leaving whatever was written for the caller to delete.
pub fn download(url: &str, path: &Path, progress: &mut dyn FnMut(u64)) -> Result<u64, String> {
    let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut file = std::io::BufWriter::new(file);
    let mut written = 0u64;
    let (status, _) = request("GET", url, None, &mut |chunk| {
        file.write_all(chunk).map_err(|e| e.to_string())?;
        written += chunk.len() as u64;
        progress(written);
        Ok(())
    })?;
    file.flush().map_err(|e| e.to_string())?;
    if !(200..300).contains(&status) {
        return Err(format!("Update download failed with HTTP {status}"));
    }
    Ok(written)
}

/// [`get`] on a blocking thread.
pub async fn get_async(url: String) -> Result<Response, String> {
    tokio::task::spawn_blocking(move || get(&url))
        .await
        .map_err(|e| e.to_string())?
}

/// [`post_json`] on a blocking thread.
pub async fn post_json_async(url: String, json: String) -> Result<u16, String> {
    tokio::task::spawn_blocking(move || post_json(&url, &json))
        .await
        .map_err(|e| e.to_string())?
}

/// [`download`] on a blocking thread. `progress` runs on the calling task's
/// thread (the core's), with the bytes written so far.
pub async fn download_async(
    url: String,
    path: PathBuf,
    progress: impl Fn(u64),
) -> Result<u64, String> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let task = tokio::task::spawn_blocking(move || {
        download(&url, &path, &mut |written| {
            let _ = tx.send(written);
        })
    });
    while let Some(written) = rx.recv().await {
        progress(written);
    }
    task.await.map_err(|e| e.to_string())?
}

/// The parts of a URL WinHTTP needs.
#[derive(Debug, PartialEq, Eq)]
struct Url {
    secure: bool,
    host: String,
    port: u16,
    /// Path and query, starting with `/`.
    path: String,
}

fn parse_url(url: &str) -> Result<Url, String> {
    let bad = || format!("Not an http(s) URL: {url}");
    let (secure, rest) = if let Some(rest) = url.strip_prefix("https://") {
        (true, rest)
    } else if let Some(rest) = url.strip_prefix("http://") {
        (false, rest)
    } else {
        return Err(bad());
    };
    let split = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(split);
    // Drop a fragment; servers never see it
    let path = path.split('#').next().unwrap_or_default();
    let path = match path {
        "" => "/".to_owned(),
        p if p.starts_with('?') => format!("/{p}"),
        p => p.to_owned(),
    };
    if authority.contains('@') {
        return Err(bad());
    }
    let default_port = if secure { 443 } else { 80 };
    let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
        let (host, after) = v6.split_once(']').ok_or_else(bad)?;
        let port = match after.strip_prefix(':') {
            Some(port) => port.parse().map_err(|_| bad())?,
            None if after.is_empty() => default_port,
            None => return Err(bad()),
        };
        (host.to_owned(), port)
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host.to_owned(), port.parse().map_err(|_| bad())?),
            None => (authority.to_owned(), default_port),
        }
    };
    if host.is_empty() {
        return Err(bad());
    }
    Ok(Url {
        secure,
        host,
        port,
        path,
    })
}

/// Closes a WinHTTP handle when dropped.
struct Handle(*mut core::ffi::c_void);

impl Handle {
    fn new(raw: *mut core::ffi::c_void, what: &str) -> Result<Self, String> {
        if raw.is_null() {
            Err(format!("{what}: {}", windows::core::Error::from_thread()))
        } else {
            Ok(Self(raw))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from WinHTTP and is closed once.
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// One request. The body arrives in chunks through `on_chunk`; an error it
/// returns stops the transfer. Returns the status and the headers.
fn request(
    method: &str,
    url: &str,
    body: Option<(&str, &[u8])>,
    on_chunk: &mut dyn FnMut(&[u8]) -> Result<(), String>,
) -> Result<(u16, Vec<(String, String)>), String> {
    let url = parse_url(url)?;
    // SAFETY: every pointer passed lives until the call returns, and every
    // handle is closed by `Handle` after the handles that depend on it.
    unsafe {
        let agent = HSTRING::from(USER_AGENT);
        // The system's proxy, including automatic configuration (Windows
        // 8.1 and later), else the WinHTTP proxy setting
        let mut session = WinHttpOpen(
            &agent,
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            session = WinHttpOpen(
                &agent,
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            );
        }
        let session = Handle::new(session, "Couldn't start WinHTTP")?;
        WinHttpSetTimeouts(session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS)
            .map_err(|e| e.to_string())?;
        let connection = Handle::new(
            WinHttpConnect(session.0, &HSTRING::from(url.host.as_str()), url.port, 0),
            "Couldn't connect",
        )?;
        let flags = if url.secure {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let request = Handle::new(
            WinHttpOpenRequest(
                connection.0,
                &HSTRING::from(method),
                &HSTRING::from(url.path.as_str()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                flags,
            ),
            "Couldn't open the request",
        )?;

        let headers: Option<Vec<u16>> = body.map(|(content_type, _)| {
            format!("Content-Type: {content_type}\r\n")
                .encode_utf16()
                .collect()
        });
        let (data, length) = match body {
            Some((_, bytes)) => (
                Some(bytes.as_ptr().cast::<core::ffi::c_void>()),
                u32::try_from(bytes.len()).map_err(|_| "Request body too large".to_owned())?,
            ),
            None => (None, 0),
        };
        WinHttpSendRequest(request.0, headers.as_deref(), data, length, length, 0)
            .map_err(|e| format!("Couldn't send the request: {e}"))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())
            .map_err(|e| format!("No response: {e}"))?;

        let mut status = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut size,
            std::ptr::null_mut(),
        )
        .map_err(|e| format!("No status code: {e}"))?;
        let headers = parse_headers(&raw_headers(request.0));

        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let mut available = 0u32;
            WinHttpQueryDataAvailable(request.0, &mut available)
                .map_err(|e| format!("The transfer stopped: {e}"))?;
            if available == 0 {
                break;
            }
            let want = (available as usize).min(buffer.len()) as u32;
            let mut read = 0u32;
            WinHttpReadData(request.0, buffer.as_mut_ptr().cast(), want, &mut read)
                .map_err(|e| format!("The transfer stopped: {e}"))?;
            if read == 0 {
                break;
            }
            on_chunk(&buffer[..read as usize])?;
        }
        Ok((status as u16, headers))
    }
}

/// The response headers as WinHTTP gives them (`\r\n` separated, status line
/// first). Empty if they can't be read.
///
/// # Safety
/// `request` must be a WinHTTP request handle with a received response.
unsafe fn raw_headers(request: *mut core::ffi::c_void) -> String {
    let mut size = 0u32;
    // SAFETY: the first call only asks for the size.
    let _ = unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_RAW_HEADERS_CRLF,
            PCWSTR::null(),
            None,
            &mut size,
            std::ptr::null_mut(),
        )
    };
    if size == 0 {
        return String::new();
    }
    let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
    // SAFETY: the buffer holds `size` bytes.
    let ok = unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_RAW_HEADERS_CRLF,
            PCWSTR::null(),
            Some(buffer.as_mut_ptr().cast()),
            &mut size,
            std::ptr::null_mut(),
        )
    };
    if ok.is_err() {
        return String::new();
    }
    let chars = (size as usize / 2).min(buffer.len());
    String::from_utf16_lossy(&buffer[..chars])
}

/// `Name: value` lines after the status line.
fn parse_headers(raw: &str) -> Vec<(String, String)> {
    raw.split("\r\n")
        .skip(1)
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some((name.trim().to_owned(), value.trim().to_owned()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read};
    use std::net::TcpListener;

    #[test]
    fn parses_urls() {
        assert_eq!(
            parse_url("https://api.github.com/repos/xanderfrangos/twinkle-tray/releases").unwrap(),
            Url {
                secure: true,
                host: "api.github.com".into(),
                port: 443,
                path: "/repos/xanderfrangos/twinkle-tray/releases".into(),
            }
        );
        assert_eq!(
            parse_url("https://www.google-analytics.com/mp/collect?measurement_id=G&api_secret=S")
                .unwrap()
                .path,
            "/mp/collect?measurement_id=G&api_secret=S"
        );
        let local = parse_url("http://127.0.0.1:8080").unwrap();
        assert_eq!(
            (local.secure, local.port, local.path.as_str()),
            (false, 8080, "/")
        );
        assert_eq!(parse_url("http://[::1]:99/x#frag").unwrap().host, "::1");
        assert_eq!(parse_url("http://[::1]:99/x#frag").unwrap().path, "/x");
        assert_eq!(
            parse_url("https://geo.twinkletray.com?x").unwrap().path,
            "/?x"
        );
        assert!(parse_url("ftp://example.com/").is_err());
        assert!(parse_url("https://user:pw@example.com/").is_err());
        assert!(parse_url("https://:443/").is_err());
    }

    #[test]
    fn parses_headers() {
        let headers = parse_headers("HTTP/1.1 200 OK\r\nX-Geo-Lat: 40.1\r\nx-geo-long:-74\r\n\r\n");
        let response = Response {
            status: 200,
            headers,
            body: Vec::new(),
        };
        assert_eq!(response.header("x-geo-lat"), Some("40.1"));
        assert_eq!(response.header("X-Geo-Long"), Some("-74"));
        assert_eq!(response.header("missing"), None);
    }

    /// A one-request HTTP server on 127.0.0.1 that answers with `reply` and
    /// hands back what it received.
    fn serve_once(reply: Vec<u8>) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let thread = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut head = String::new();
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
                head.push_str(&line);
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0u8; length];
            reader.read_exact(&mut body).unwrap();
            reader.get_mut().write_all(&reply).unwrap();
            head + &String::from_utf8(body).unwrap()
        });
        (url, thread)
    }

    #[test]
    fn gets_a_body_and_headers() {
        let (url, server) = serve_once(
            b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nX-Geo-Lat: 1.5\r\nConnection: close\r\n\r\nhello"
                .to_vec(),
        );
        let response = get(&format!("{url}/releases?x=1")).unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.text(), "hello");
        assert_eq!(response.header("x-geo-lat"), Some("1.5"));
        let request = server.join().unwrap();
        assert!(
            request.starts_with("GET /releases?x=1 HTTP/1.1\r\n"),
            "{request}"
        );
        assert!(
            request.contains("User-Agent: Twinkle-Tray\r\n"),
            "{request}"
        );
    }

    #[test]
    fn posts_json() {
        let (url, server) =
            serve_once(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".to_vec());
        let status = post_json(&format!("{url}/mp/collect"), r#"{"client_id":"x"}"#).unwrap();
        assert_eq!(status, 204);
        let request = server.join().unwrap();
        assert!(
            request.starts_with("POST /mp/collect HTTP/1.1\r\n"),
            "{request}"
        );
        assert!(
            request.contains("Content-Type: application/json\r\n"),
            "{request}"
        );
        assert!(request.ends_with(r#"{"client_id":"x"}"#), "{request}");
    }

    #[test]
    fn downloads_with_progress_and_reports_http_errors() {
        let dir = std::env::temp_dir().join(format!("tt-net-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("update.exe");

        let mut reply =
            b"HTTP/1.1 200 OK\r\nContent-Length: 200000\r\nConnection: close\r\n\r\n".to_vec();
        reply.extend(std::iter::repeat_n(7u8, 200_000));
        let (url, server) = serve_once(reply);
        let mut seen = Vec::new();
        let size = download(&url, &path, &mut |written| seen.push(written)).unwrap();
        server.join().unwrap();
        assert_eq!(size, 200_000);
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 200_000);
        assert_eq!(seen.last(), Some(&200_000));
        assert!(seen.windows(2).all(|w| w[0] < w[1]));

        let (url, server) = serve_once(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
        );
        let error = download(&url, &path, &mut |_| {}).unwrap_err();
        server.join().unwrap();
        assert_eq!(error, "Update download failed with HTTP 404");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn async_download_reports_progress_on_the_caller() {
        let dir = std::env::temp_dir().join(format!("tt-net-async-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut reply =
            b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\nConnection: close\r\n\r\n".to_vec();
        reply.extend(std::iter::repeat_n(1u8, 1000));
        let (url, server) = serve_once(reply);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let last = std::cell::Cell::new(0);
        let size = runtime
            .block_on(download_async(url, dir.join("f"), |w| last.set(w)))
            .unwrap();
        server.join().unwrap();
        assert_eq!((size, last.get()), (1000, 1000));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn connection_errors_are_errors() {
        // Nothing listens on a port that was just freed
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        assert!(get(&format!("http://127.0.0.1:{port}/")).is_err());
    }
}
