//! Small safe wrappers around the Win32 calls the rest of the crate needs:
//! the current user's SID, a security descriptor that admits only that
//! user, the session id, the local time and the kill-on-close job object.

use std::ffi::c_void;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::sync::OnceLock;
use windows::Win32::Foundation::{HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows::Win32::System::Com::CoCreateGuid;
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{HSTRING, PCWSTR, PWSTR};

fn win_err(e: windows::core::Error) -> io::Error {
    io::Error::from_raw_os_error(e.code().0 & 0xFFFF)
}

/// Take ownership of a handle the windows crate returned.
fn own(handle: HANDLE) -> OwnedHandle {
    // SAFETY: the caller got `handle` from a successful Win32 call that
    // returns a new handle the caller must close; nothing else owns it.
    unsafe { OwnedHandle::from_raw_handle(handle.0 as RawHandle) }
}

fn borrow(handle: &impl AsRawHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

/// The current user's SID as text (`S-1-5-21-…`).
pub fn current_user_sid() -> io::Result<String> {
    static SID: OnceLock<String> = OnceLock::new();
    if let Some(sid) = SID.get() {
        return Ok(sid.clone());
    }
    let sid = read_user_sid()?;
    Ok(SID.get_or_init(|| sid).clone())
}

fn read_user_sid() -> io::Result<String> {
    let mut token = HANDLE::default();
    // SAFETY: GetCurrentProcess is a pseudo-handle; `token` receives a new
    // handle that `own` closes.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.map_err(win_err)?;
    let token = own(token);

    let mut needed = 0u32;
    // SAFETY: a size query with no buffer; it fails with
    // ERROR_INSUFFICIENT_BUFFER and fills `needed`.
    let _ = unsafe { GetTokenInformation(borrow(&token), TokenUser, None, 0, &mut needed) };
    if needed == 0 {
        return Err(io::Error::last_os_error());
    }
    // u64s so the TOKEN_USER at the start is suitably aligned
    let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
    // SAFETY: `buffer` holds at least `needed` bytes.
    unsafe {
        GetTokenInformation(
            borrow(&token),
            TokenUser,
            Some(buffer.as_mut_ptr().cast::<c_void>()),
            needed,
            &mut needed,
        )
    }
    .map_err(win_err)?;
    // SAFETY: GetTokenInformation(TokenUser) wrote a TOKEN_USER at the start
    // of the aligned buffer; its SID points inside the same buffer.
    let sid = unsafe { (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid };

    let mut text = PWSTR::null();
    // SAFETY: `sid` is valid while `buffer` lives; `text` receives a
    // LocalAlloc'd string freed below.
    unsafe { ConvertSidToStringSidW(sid, &mut text) }.map_err(win_err)?;
    // SAFETY: `text` is a NUL-terminated string from ConvertSidToStringSidW.
    let result = unsafe { text.to_string() };
    // SAFETY: `text` was allocated with LocalAlloc and is not used again.
    unsafe { LocalFree(Some(HLOCAL(text.0.cast()))) };
    result.map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// A security descriptor whose DACL admits only the current user (full
/// access), and denies network logons. Used for the named pipes (plan 9,
/// item 16).
pub struct UserOnlySecurity {
    descriptor: PSECURITY_DESCRIPTOR,
}

impl UserOnlySecurity {
    pub fn new() -> io::Result<Self> {
        let sid = current_user_sid()?;
        // P: protected, no inherited entries. Network users denied first,
        // then the user alone allowed everything.
        Self::from_sddl(&format!("D:P(D;;GA;;;NU)(A;;GA;;;{sid})"))
    }

    fn from_sddl(sddl: &str) -> io::Result<Self> {
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: `descriptor` receives a LocalAlloc'd descriptor that Drop
        // frees.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &HSTRING::from(sddl),
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )
        }
        .map_err(win_err)?;
        Ok(Self { descriptor })
    }

    /// `SECURITY_ATTRIBUTES` pointing at this descriptor, valid while
    /// `self` lives.
    pub fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.descriptor.0,
            bInheritHandle: false.into(),
        }
    }
}

impl Drop for UserOnlySecurity {
    fn drop(&mut self) {
        // SAFETY: the descriptor came from LocalAlloc in from_sddl and is
        // freed once.
        unsafe { LocalFree(Some(HLOCAL(self.descriptor.0))) };
    }
}

/// The Remote Desktop session this process runs in.
pub fn session_id() -> u32 {
    let mut session = 0u32;
    // SAFETY: plain out-parameter call.
    if unsafe { ProcessIdToSessionId(std::process::id(), &mut session) }.is_err() {
        return 0;
    }
    session
}

/// The local wall-clock time, to the millisecond.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub millis: u16,
}

impl LocalTime {
    pub fn now() -> Self {
        // SAFETY: GetLocalTime has no failure mode.
        let t = unsafe { GetLocalTime() };
        Self {
            year: t.wYear,
            month: t.wMonth,
            day: t.wDay,
            hour: t.wHour,
            minute: t.wMinute,
            second: t.wSecond,
            millis: t.wMilliseconds,
        }
    }
}

/// The job every child process joins. It is never closed, so when this
/// process ends, for any reason, Windows ends the children too (plan 4.2).
fn kill_on_close_job() -> Result<&'static OwnedHandle, String> {
    static JOB: OnceLock<Result<OwnedHandle, String>> = OnceLock::new();
    JOB.get_or_init(|| {
        // SAFETY: an unnamed job with default security; `own` closes it
        // (never, as it lives in a static).
        let job = own(unsafe { CreateJobObjectW(None, None) }.map_err(|e| e.to_string())?);
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `info` is the structure JobObjectExtendedLimitInformation
        // expects, with its exact size.
        unsafe {
            SetInformationJobObject(
                borrow(&job),
                JobObjectExtendedLimitInformation,
                (&raw const info).cast::<c_void>(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }
        .map_err(|e| e.to_string())?;
        Ok(job)
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// Put a process into the kill-on-close job.
pub fn assign_to_job(process: &impl AsRawHandle) -> Result<(), String> {
    let job = kill_on_close_job()?;
    // SAFETY: both handles are valid for the call.
    unsafe { AssignProcessToJobObject(borrow(job), borrow(process)) }.map_err(|e| e.to_string())
}

/// Whether a process is in the kill-on-close job.
pub fn is_in_job(process: &impl AsRawHandle) -> bool {
    use windows::Win32::System::JobObjects::IsProcessInJob;
    let Ok(job) = kill_on_close_job() else {
        return false;
    };
    let mut result = false.into();
    // SAFETY: both handles are valid for the call; `result` is an out
    // parameter.
    unsafe { IsProcessInJob(borrow(process), Some(borrow(job)), &mut result) }.is_ok()
        && result.as_bool()
}

/// A handle of our own to a child process (`raw` is only borrowed).
pub fn duplicate_process_handle(raw: RawHandle) -> io::Result<OwnedHandle> {
    use windows::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle};
    let mut out = HANDLE::default();
    // SAFETY: `raw` is a live process handle owned by the caller's Child;
    // `out` receives a new handle that `own` closes.
    unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            HANDLE(raw),
            GetCurrentProcess(),
            &mut out,
            0,
            false,
            DUPLICATE_SAME_ACCESS,
        )
    }
    .map_err(win_err)?;
    Ok(own(out))
}

/// `TerminateProcess(process, code)`.
pub fn terminate_process(process: &OwnedHandle, code: u32) -> bool {
    use windows::Win32::System::Threading::TerminateProcess;
    // SAFETY: `process` is a live process handle.
    unsafe { TerminateProcess(borrow(process), code) }.is_ok()
}

/// A named mutex, created or opened. `existed` is true when another process
/// had already created it.
pub struct NamedMutex {
    pub handle: OwnedHandle,
    pub existed: bool,
}

pub fn create_mutex(name: &str) -> io::Result<NamedMutex> {
    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Threading::CreateMutexW;
    // SAFETY: an unowned mutex with default security; the handle is closed
    // by `own`. GetLastError is read straight after the call.
    let (handle, existed) = unsafe {
        let handle = CreateMutexW(None, false, &HSTRING::from(name)).map_err(win_err)?;
        (handle, GetLastError() == ERROR_ALREADY_EXISTS)
    };
    Ok(NamedMutex {
        handle: own(handle),
        existed,
    })
}

/// The DACL of a kernel object as SDDL, to check what a pipe admits.
/// `powerMonitor.getSystemIdleTime()`: whole seconds since the last keyboard
/// or mouse input.
pub fn system_idle_seconds() -> f64 {
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `info` is a writable LASTINPUTINFO with its size set.
    if !unsafe { GetLastInputInfo(&mut info) }.as_bool() {
        return 0.0;
    }
    // SAFETY: no arguments.
    let now = unsafe { GetTickCount() };
    f64::from(now.wrapping_sub(info.dwTime) / 1000)
}

/// The local time zone's offset from UTC at `epoch_ms`, in minutes east of
/// UTC, daylight saving time included (`-getTimezoneOffset()`).
pub fn utc_offset_minutes(epoch_ms: f64) -> i64 {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::{
        FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
    };
    // 100 ns ticks since 1601. Out-of-range times (a huge sun-time offset)
    // have no offset rather than overflowing.
    let Some(ticks) = (epoch_ms.max(0.0) as u64)
        .checked_mul(10_000)
        .and_then(|t| t.checked_add(116_444_736_000_000_000))
        .filter(|t| *t <= i64::MAX as u64)
    else {
        return 0;
    };
    let utc_file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    let mut local_file = FILETIME::default();
    // SAFETY: every pointer is to a local value of the right type.
    let ok = unsafe {
        FileTimeToSystemTime(&utc_file, &mut utc).is_ok()
            && SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_ok()
            && SystemTimeToFileTime(&local, &mut local_file).is_ok()
    };
    if !ok {
        return 0;
    }
    let local_ticks =
        (u64::from(local_file.dwHighDateTime) << 32) | u64::from(local_file.dwLowDateTime);
    (local_ticks as i64 - ticks as i64) / 600_000_000
}
#[cfg(test)]
pub(crate) fn dacl_sddl(object: &impl AsRawHandle) -> io::Result<String> {
    use windows::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo, SE_KERNEL_OBJECT,
    };
    use windows::Win32::Security::DACL_SECURITY_INFORMATION;
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: `object` is a live handle; `descriptor` receives a
    // LocalAlloc'd descriptor freed below.
    let status = unsafe {
        GetSecurityInfo(
            borrow(object),
            SE_KERNEL_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            None,
            None,
            Some(&mut descriptor),
        )
    };
    if status.is_err() {
        return Err(io::Error::from_raw_os_error(status.0 as i32));
    }
    let mut text = PWSTR::null();
    // SAFETY: `descriptor` is valid; `text` receives a LocalAlloc'd string.
    let converted = unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &mut text,
            None,
        )
    };
    let result = converted.map_err(win_err).and_then(|()| {
        // SAFETY: a NUL-terminated string from the conversion.
        unsafe { text.to_string() }.map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    });
    // SAFETY: both were allocated with LocalAlloc (or are null) and are not
    // used again.
    unsafe {
        LocalFree(Some(HLOCAL(text.0.cast())));
        LocalFree(Some(HLOCAL(descriptor.0)));
    }
    result
}

/// Joins the calling thread to COM's multithreaded apartment, for the WinRT
/// calls the core thread makes (accent colours, the Store start-up task).
/// The apartment lasts as long as the thread.
pub fn init_com_multithreaded() {
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    // SAFETY: called once at the start of the thread; never uninitialized,
    // which is allowed for a thread's lifetime.
    let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if result.is_err() {
        log::info!("Couldn't initialize COM: {result:?}");
    }
}

/// `crypto.randomUUID()`: a random version-4 UUID in lower case, for the
/// settings defaults (`uuid`, `udpKey`, hotkey and profile ids).
pub fn new_uuid() -> String {
    // SAFETY: CoCreateGuid has no preconditions and returns the GUID by value.
    let guid = unsafe { CoCreateGuid() }.unwrap_or_default();
    let d4 = guid.data4;
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        guid.data1, guid.data2, guid.data3, d4[0], d4[1], d4[2], d4[3], d4[4], d4[5], d4[6], d4[7]
    )
}
/// `app.getLocale()`: the user's first display language (`en-US`, `zh-CN`,
/// …), as Chromium reads it. Not the regional format, which can differ (an
/// English Windows set to German dates).
pub fn user_locale() -> String {
    use windows::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
    let mut count = 0u32;
    let mut buffer = [0u16; 512];
    let mut len = buffer.len() as u32;
    // SAFETY: the buffer is writable and `len` holds its length in characters.
    let ok = unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut len,
        )
    }
    .is_ok();
    // A list of NUL-terminated names; the first is the one in use
    let first = buffer.split(|c| *c == 0).next().unwrap_or_default();
    if ok && count > 0 && !first.is_empty() {
        return String::from_utf16_lossy(first);
    }
    let mut buffer = [0u16; 85]; // LOCALE_NAME_MAX_LENGTH
    // SAFETY: the buffer is writable and its length is passed with it.
    let len = unsafe { windows::Win32::Globalization::GetUserDefaultLocaleName(&mut buffer) };
    if len <= 1 {
        return "en-US".into();
    }
    String::from_utf16_lossy(&buffer[..(len as usize - 1)])
}

/// The user's short time format, as Chromium's time inputs showed it:
/// whether it uses a 12-hour clock (an `h` in the pattern; `H` is 24-hour),
/// and the AM and PM designators. A 24-hour clock with "AM" and "PM" when
/// Windows doesn't answer.
pub fn clock_format() -> (bool, String, String) {
    use windows::Win32::Globalization::{
        GetLocaleInfoEx, LOCALE_S1159, LOCALE_S2359, LOCALE_SSHORTTIME,
    };
    let read = |kind: u32| {
        let mut buffer = [0u16; 80];
        // SAFETY: the buffer is writable and passed as a slice with its
        // length; a null name is the user's default locale.
        let len = unsafe { GetLocaleInfoEx(PCWSTR::null(), kind, Some(&mut buffer)) };
        if len <= 1 {
            String::new()
        } else {
            String::from_utf16_lossy(&buffer[..len as usize - 1])
        }
    };
    let pattern = read(LOCALE_SSHORTTIME);
    let or = |text: String, fallback: &str| {
        if text.is_empty() {
            fallback.to_owned()
        } else {
            text
        }
    };
    (
        pattern.contains('h'),
        or(read(LOCALE_S1159), "AM"),
        or(read(LOCALE_S2359), "PM"),
    )
}

/// The Windows build number (`os.release()`'s third part): 22000 and up is
/// Windows 11. 0 when it can't be read.
pub fn windows_build_number() -> u32 {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let mut buffer = [0u16; 32];
    let mut size = (buffer.len() * 2) as u32;
    // SAFETY: the buffer is writable and `size` holds its length in bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            windows::core::w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            windows::core::w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status.is_err() {
        return 0;
    }
    let text = buffer.split(|c| *c == 0).next().unwrap_or_default();
    String::from_utf16_lossy(text).trim().parse().unwrap_or(0)
}

/// Whether some process serves the pipe `name`: the installed Electron app
/// serves the command pipe whenever it runs.
pub fn pipe_exists(name: &str) -> bool {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, GetLastError};
    use windows::Win32::System::Pipes::WaitNamedPipeW;
    // SAFETY: the name is a NUL-terminated wide string that outlives the call.
    // Waiting doesn't connect, so the server sees nothing.
    if unsafe { WaitNamedPipeW(&HSTRING::from(name), 1) }.as_bool() {
        return true;
    }
    // A pipe whose instances are all busy times out; a missing one is "not found"
    // SAFETY: no preconditions.
    let error = unsafe { GetLastError() };
    error != ERROR_FILE_NOT_FOUND
}

/// The "turn off displays" broadcast: `SC_MONITORPOWER` with 2 (off) to
/// every top-level window, as the JavaScript's PowerShell one-liner posts.
pub fn turn_off_displays() {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, PostMessageW, SC_MONITORPOWER, WM_SYSCOMMAND,
    };
    let _ = HWND::default();
    // SAFETY: posting a system command to the broadcast handle has no
    // pointer arguments.
    let _ = unsafe {
        PostMessageW(
            Some(HWND_BROADCAST),
            WM_SYSCOMMAND,
            WPARAM(SC_MONITORPOWER as usize),
            LPARAM(2),
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_user_sid() {
        let sid = current_user_sid().unwrap();
        assert!(sid.starts_with("S-1-"), "{sid}");
    }

    #[test]
    fn builds_a_user_only_descriptor() {
        let security = UserOnlySecurity::new().unwrap();
        assert!(!security.attributes().lpSecurityDescriptor.is_null());
    }

    #[test]
    fn local_time_is_plausible() {
        let t = LocalTime::now();
        assert!(t.year >= 2024 && (1..=12).contains(&t.month) && t.hour < 24);
    }

    #[test]
    fn mutex_reports_a_second_open() {
        let name = format!("Local\\tt-app-test-mutex-{}", std::process::id());
        let first = create_mutex(&name).unwrap();
        assert!(!first.existed);
        let second = create_mutex(&name).unwrap();
        assert!(second.existed);
        drop((first, second));
        assert!(!create_mutex(&name).unwrap().existed);
    }
}

#[cfg(test)]
mod system_tests {
    use super::*;

    #[test]
    fn reads_the_windows_build_and_display_language() {
        assert!(windows_build_number() >= 10240, "Windows 10 or later");
        let locale = user_locale();
        assert!(locale.len() >= 2 && !locale.contains('\0'), "{locale:?}");
    }

    #[test]
    fn finds_a_served_pipe_and_not_a_missing_one() {
        let name = format!(r"\\.\pipe\tt-app-test-{}", std::process::id());
        assert!(!pipe_exists(&name));
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let _server = tokio::net::windows::named_pipe::ServerOptions::new()
                .first_pipe_instance(true)
                .create(&name)
                .unwrap();
            assert!(pipe_exists(&name));
        });
    }

    #[test]
    fn a_time_too_far_out_has_no_offset() {
        assert_eq!(utc_offset_minutes(f64::MAX), 0);
        assert_eq!(utc_offset_minutes(1e30), 0);
    }
}
