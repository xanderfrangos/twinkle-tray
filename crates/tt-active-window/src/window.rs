//! Describing a window: `ActiveWindow::getActiveWindow` and its helpers
//! (`ActiveWindow.cpp:18` to 260).

use crate::WindowInfo;
use crate::rules::{
    application_name, file_description_key, first_translation, is_frame_host, text_until_nul,
};
use std::ffi::c_void;
use windows::Win32::Foundation::{
    APPMODEL_ERROR_NO_PACKAGE, CloseHandle, ERROR_INSUFFICIENT_BUFFER, HANDLE, HWND, LPARAM,
    MAX_PATH,
};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::Storage::Packaging::Appx::GetPackageFamilyName;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetForegroundWindow, GetWindowThreadProcessId, InternalGetWindowText,
};
use windows::core::{BOOL, PCWSTR, PWSTR, w};

/// The longest path Windows supports, in UTF-16 units with the NUL.
const LONGEST_PATH: usize = 32_768;

/// The longest title read; anything past it is cut off.
const LONGEST_TITLE: usize = 65_536;

/// The foreground window now, or `None` when there is none or it can't be
/// described (`getActiveWindow`, `ActiveWindow.cpp:18`). `None` is what the
/// npm module reports as `null` to `subscribe` callbacks; its
/// `getActiveWindow` throws "Failed to get active window" instead.
///
/// There is no window during a switch between windows, on the secure
/// desktop (the lock screen, a UAC prompt) and for a moment after the
/// foreground window closes. A window can't be described when its process
/// can't be opened, or when it is a Store app's frame whose app can't be
/// found (a minimised or suspended Store app has left its frame).
pub fn get_active_window() -> Option<WindowInfo> {
    // SAFETY: takes no arguments.
    let window = unsafe { GetForegroundWindow() };
    if window.is_invalid() {
        return None;
    }
    describe(window)
}

/// `getActiveWindow` from line 27 on: everything about `window` except how
/// it was found.
pub(crate) fn describe(window: HWND) -> Option<WindowInfo> {
    let title = window_title(window);

    let mut pid = 0;
    // SAFETY: `pid` is a valid u32 to write; a stale window leaves it 0.
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };

    let process = Process::open(pid)?;
    let mut path = process.image_path();
    drop(process);

    if is_frame_host(&String::from_utf16_lossy(&path)) {
        path = store_app_path(window)?;
    }

    let path_text = String::from_utf16_lossy(&path);
    let application = application_name(&file_description(&path), &path_text);
    Some(WindowInfo {
        title,
        application,
        path: path_text,
        pid,
    })
}

/// The window's title bar text (`getWindowTitle`, `ActiveWindow.cpp:125`).
///
/// Port: the C++ calls `GetWindowTextLengthW` and `GetWindowTextW`. For a
/// window of this process those send it `WM_GETTEXTLENGTH` and `WM_GETTEXT`
/// and wait for the answer, so this thread would hang if the window's thread
/// were waiting on it (in [`Subscription::stop`](crate::Subscription::stop),
/// say). `InternalGetWindowText` reads the text Windows keeps for the window
/// and sends nothing, which is what `GetWindowTextW` already returns for
/// windows of other processes. It also gives the length actually copied,
/// where the C++ trusts the length asked for first and keeps any NULs a
/// shorter title leaves.
fn window_title(window: HWND) -> String {
    let mut capacity = 256;
    loop {
        let mut buffer = vec![0u16; capacity];
        // SAFETY: the buffer is valid to write for its length; the call
        // sends the window no message.
        let copied = unsafe { InternalGetWindowText(window, &mut buffer) };
        let copied = usize::try_from(copied).unwrap_or(0).min(capacity - 1);
        // A full buffer may mean the title was cut short
        if copied + 1 < capacity || capacity >= LONGEST_TITLE {
            buffer.truncate(copied);
            return String::from_utf16_lossy(&buffer);
        }
        capacity *= 4;
    }
}

/// A process opened for `PROCESS_QUERY_LIMITED_INFORMATION`, closed when
/// dropped.
struct Process(HANDLE);

impl Process {
    fn open(pid: u32) -> Option<Process> {
        // SAFETY: opening a process has no memory effects; Drop closes the
        // handle.
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
            .ok()
            .map(Process)
    }

    /// The executable's full path, without a NUL; empty when it can't be
    /// read (`getProcessPath`, `ActiveWindow.cpp:141`).
    ///
    /// Port: the C++ reads at most `MAX_PATH` characters and reports "" for
    /// a longer path. Here a longer path is read again with room for the
    /// longest path Windows allows.
    fn image_path(&self) -> Vec<u16> {
        for capacity in [MAX_PATH as usize, LONGEST_PATH] {
            let mut buffer = vec![0u16; capacity];
            let mut length = capacity as u32;
            // SAFETY: `length` is the buffer's size in characters; on
            // success it becomes the count written, without the NUL.
            let result = unsafe {
                QueryFullProcessImageNameW(
                    self.0,
                    PROCESS_NAME_WIN32,
                    PWSTR(buffer.as_mut_ptr()),
                    &mut length,
                )
            };
            match result {
                Ok(()) => {
                    buffer.truncate((length as usize).min(capacity));
                    return buffer;
                }
                Err(error) if error.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult() => {}
                Err(_) => break,
            }
        }
        Vec::new()
    }

    /// Whether the process belongs to an app package. As in the C++
    /// (`ActiveWindow.cpp:357`), only "no package" counts as no; any other
    /// answer, the expected "buffer too small" included, counts as yes.
    fn has_package(&self) -> bool {
        let mut length = 0;
        // SAFETY: with no buffer, only `length` is written.
        let result = unsafe { GetPackageFamilyName(self.0, &mut length, None) };
        result != APPMODEL_ERROR_NO_PACKAGE
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: the handle came from OpenProcess and is closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// The path of the Store app behind a frame host window: the first process
/// among the frame's child windows (at any depth) that belongs to an app
/// package. `None` when there is none, as when the app is minimised or
/// suspended and has left the frame (`ActiveWindow.cpp:48` and the
/// `EnumChildWindowsCb` at line 343).
fn store_app_path(frame: HWND) -> Option<Vec<u16>> {
    let mut found: Option<Vec<u16>> = None;
    // SAFETY: `found` outlives the call, which runs the callback on this
    // thread before returning. The result only says whether the callback
    // stopped the enumeration.
    let _ = unsafe {
        EnumChildWindows(
            Some(frame),
            Some(visit_child),
            LPARAM(&raw mut found as isize),
        )
    };
    found
}

/// `EnumChildWindowsCb` (`ActiveWindow.cpp:343`): stops at the first child
/// window whose process is packaged, keeping that process's path.
unsafe extern "system" fn visit_child(child: HWND, found: LPARAM) -> BOOL {
    let mut pid = 0;
    // SAFETY: `pid` is a valid u32 to write.
    unsafe { GetWindowThreadProcessId(child, Some(&mut pid)) };
    let Some(process) = Process::open(pid) else {
        return BOOL::from(true);
    };
    if !process.has_package() {
        return BOOL::from(true);
    }
    // SAFETY: `found` is the `Option` that `store_app_path` passed, alive
    // and not otherwise borrowed while the enumeration runs.
    let found = unsafe { &mut *(found.0 as *mut Option<Vec<u16>>) };
    *found = Some(process.image_path());
    BOOL::from(false)
}

/// The executable's `FileDescription` version string, in the first
/// language its version resource lists; "" when it has none
/// (`getProcessName`, `ActiveWindow.cpp:152`). `path` has no NUL.
fn file_description(path: &[u16]) -> String {
    let path: Vec<u16> = path.iter().copied().chain([0]).collect();
    let path = PCWSTR(path.as_ptr());

    // SAFETY: `path` is NUL-terminated and outlives the call.
    let size = unsafe { GetFileVersionInfoSizeW(path, None) };
    if size == 0 {
        return String::new();
    }
    // u32s so the block is aligned for the u16 and u32 fields read from it
    let mut block = vec![0u32; (size as usize).div_ceil(4)];
    // SAFETY: the block holds at least `size` bytes.
    if unsafe { GetFileVersionInfoW(path, None, size, block.as_mut_ptr().cast()) }.is_err() {
        return String::new();
    }

    // SAFETY: the block was filled by GetFileVersionInfoW and the key is
    // NUL-terminated.
    let (language, code_page) = match unsafe { query(&block, w!("\\VarFileInfo\\Translation")) } {
        Some((table, bytes)) => {
            // SAFETY: the table is `bytes` bytes of 16-bit words inside the
            // block, 4-byte aligned as every value in a version block is.
            let words = unsafe { std::slice::from_raw_parts(table.cast::<u16>(), bytes / 2) };
            first_translation(words)
        }
        None => first_translation(&[]),
    };

    let key: Vec<u16> = file_description_key(language, code_page)
        .encode_utf16()
        .chain([0])
        .collect();
    // SAFETY: as above; `key` is NUL-terminated and outlives the call.
    let Some((text, length)) = (unsafe { query(&block, PCWSTR(key.as_ptr())) }) else {
        return String::new();
    };
    if length == 0 {
        return String::new();
    }
    // SAFETY: a string value's length is in UTF-16 units; the value lies
    // inside the block and is 2-byte aligned.
    let text = unsafe { std::slice::from_raw_parts(text.cast::<u16>(), length) };
    text_until_nul(text)
}

/// `VerQueryValueW` on a version block: a pointer to the value and its
/// length (bytes for binary values, UTF-16 units for strings), or `None`
/// when the block has no such value.
///
/// # Safety
/// `block` must have been filled by `GetFileVersionInfoW`, and `key` must be
/// NUL-terminated. The pointer returned points into `block`.
unsafe fn query(block: &[u32], key: PCWSTR) -> Option<(*const c_void, usize)> {
    let mut value: *mut c_void = std::ptr::null_mut();
    let mut length = 0u32;
    // SAFETY: passed on from the caller; `value` and `length` are valid to
    // write.
    let found = unsafe { VerQueryValueW(block.as_ptr().cast(), key, &mut value, &mut length) };
    (found.as_bool() && !value.is_null()).then_some((value.cast_const(), length as usize))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::basename;
    use windows::Win32::Foundation::HINSTANCE;
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, FindWindowExW, WINDOW_EX_STYLE, WINDOW_STYLE, WS_CHILD,
    };

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    /// A hidden window of this process with the given title, destroyed
    /// when dropped. It is never shown, so it never takes the foreground.
    struct TestWindow(HWND);

    impl TestWindow {
        fn new(title: &str) -> TestWindow {
            TestWindow::make(title, None)
        }

        /// A child window of `parent`, as the frame of a Store app has.
        fn child(parent: &TestWindow, title: &str) -> TestWindow {
            TestWindow::make(title, Some(parent.0))
        }

        fn make(title: &str, parent: Option<HWND>) -> TestWindow {
            let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
            let style = if parent.is_some() {
                WS_CHILD
            } else {
                WINDOW_STYLE(0)
            };
            // SAFETY: "STATIC" is a system class; the title outlives the
            // call. No WS_VISIBLE, so the window stays hidden.
            let window = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("STATIC"),
                    PCWSTR(title.as_ptr()),
                    style,
                    0,
                    0,
                    10,
                    10,
                    parent,
                    None,
                    None::<HINSTANCE>,
                    None,
                )
            }
            .expect("a hidden test window");
            TestWindow(window)
        }
    }

    impl Drop for TestWindow {
        fn drop(&mut self) {
            // SAFETY: the window was made on this thread and is destroyed once.
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }

    #[test]
    fn describes_a_window_of_this_process() {
        let window = TestWindow::new("tt-active-window test");
        let info = describe(window.0).expect("this process can be opened");

        let exe = std::env::current_exe().expect("the test's path");
        assert_eq!(info.title, "tt-active-window test");
        assert!(
            info.path.eq_ignore_ascii_case(&exe.to_string_lossy()),
            "{} is not {}",
            info.path,
            exe.display()
        );
        // SAFETY: takes no arguments.
        assert_eq!(info.pid, unsafe { GetCurrentProcessId() });
        // A test executable has no version information
        assert_eq!(info.application, basename(&info.path));
    }

    #[test]
    fn reads_long_and_empty_titles_whole() {
        let long = "Twinkle ".repeat(500);
        let window = TestWindow::new(&long);
        assert_eq!(window_title(window.0), long);

        let window = TestWindow::new("");
        assert_eq!(window_title(window.0), "");

        let window = TestWindow::new("Café 🌙");
        assert_eq!(window_title(window.0), "Café 🌙");
    }

    #[test]
    fn a_closed_window_is_not_described() {
        let window = TestWindow::new("closing");
        let handle = window.0;
        drop(window);
        assert_eq!(describe(handle), None);
    }

    #[test]
    fn reads_the_description_of_system_executables() {
        let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        for file in [
            r"explorer.exe",
            r"System32\notepad.exe",
            r"System32\kernel32.dll",
        ] {
            let path = format!(r"{windows}\{file}");
            let description = file_description(&wide(&path));
            println!("{path}: {description:?}");
            assert!(!description.is_empty(), "{path} has a description");
            assert!(!description.contains('\0'));
        }
        assert_eq!(file_description(&wide(r"C:\no\such\file.exe")), "");
        assert_eq!(file_description(&[]), "");
    }

    #[test]
    fn reads_this_process_path() {
        // SAFETY: takes no arguments.
        let process = Process::open(unsafe { GetCurrentProcessId() }).expect("opens itself");
        let path = String::from_utf16_lossy(&process.image_path());
        let exe = std::env::current_exe().expect("the test's path");
        assert!(path.eq_ignore_ascii_case(&exe.to_string_lossy()));
        // A test executable is not packaged
        assert!(!process.has_package());
        assert!(Process::open(u32::MAX - 2).is_none());
    }

    #[test]
    fn the_store_app_lookup_skips_children_without_a_package() {
        let frame = TestWindow::new("frame");
        assert_eq!(store_app_path(frame.0), None);
        let _child = TestWindow::child(&frame, "child");
        // The child's process (this one) has no package
        assert_eq!(store_app_path(frame.0), None);
    }

    /// Runs the Store app lookup over the windows open on this machine,
    /// only reading them. Store apps' frames get their app's path. Any
    /// other window of a packaged app stands in for a frame, since its
    /// children belong to packaged processes too. With neither open there
    /// is nothing to check.
    #[test]
    fn the_store_app_lookup_finds_packaged_processes_among_children() {
        let (mut frames, mut packaged) = (0, 0);
        let mut after = None;
        // SAFETY: with no class or title, FindWindowExW walks the top-level
        // windows; it only reads the window list.
        while let Ok(window) = unsafe { FindWindowExW(None, after, PCWSTR::null(), PCWSTR::null()) }
        {
            after = Some(window);
            let mut pid = 0;
            // SAFETY: `pid` is a valid u32 to write.
            unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
            let Some(process) = Process::open(pid) else {
                continue;
            };
            let owner = String::from_utf16_lossy(&process.image_path());
            if is_frame_host(&owner) {
                frames += 1;
                let info = describe(window);
                println!("Store app frame {:?}: {info:?}", window.0);
                if let Some(info) = info {
                    assert!(!is_frame_host(&info.path), "{info:?}");
                    assert!(!info.application.is_empty());
                }
            } else if process.has_package()
                && let Some(path) = store_app_path(window)
            {
                packaged += 1;
                let path = String::from_utf16_lossy(&path);
                if packaged <= 3 {
                    println!("children of {owner}: {path}");
                }
                assert!(!path.is_empty());
            }
        }
        println!("{frames} Store app frames, {packaged} packaged windows with packaged children");
    }
}
