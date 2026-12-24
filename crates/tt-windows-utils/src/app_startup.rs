//! Start with Windows for the Store (MSIX) build. Port of
//! `windows_app_startup.cc`.
//!
//! A packaged app can't use the Run key; it declares a startup task in its
//! manifest and turns it on and off through WinRT's `StartupTask`. These
//! calls block (up to 1 s to find the task, plus up to 5 s to enable it), so
//! the core thread should make them through `spawn_blocking`.

use std::time::Duration;

/// `GetForCurrentPackageAsync` gets 1 s (`windows_app_startup.cc:17`).
pub const FIND_TASK_TIMEOUT: Duration = Duration::from_secs(1);
/// `RequestEnableAsync` gets 5 s (line 49): it can take a few seconds the
/// first time, while the package registers.
pub const ENABLE_TIMEOUT: Duration = Duration::from_secs(5);

#[cfg(windows)]
mod win {
    use super::*;
    use std::time::Instant;
    use windows::ApplicationModel::{StartupTask, StartupTaskState};
    use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};
    use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;

    pub fn is_packaged() -> bool {
        let mut length = 0u32;
        // SAFETY: a length query with no buffer.
        let result = unsafe { GetCurrentPackageFullName(&mut length, None) };
        // A packaged process answers "buffer too small";
        // APPMODEL_ERROR_NO_PACKAGE means it has no package.
        result == ERROR_INSUFFICIENT_BUFFER || result == ERROR_SUCCESS
    }

    /// C++/WinRT's `wait_for`: `Some(result)` when the operation completed
    /// within `timeout`, `None` when it failed, was cancelled or is still
    /// running (it is then left to finish on its own, as in the C++).
    ///
    /// Port: polls the status every 10 ms rather than waiting on a completion
    /// handler, which would need the `windows-future` crate directly.
    macro_rules! wait_for {
        ($operation:expr, $timeout:expr) => {{
            let operation = $operation;
            let deadline = Instant::now() + $timeout;
            loop {
                match operation.Status().map(|s| s.0) {
                    // AsyncStatus::Started
                    Ok(0) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(10))
                    }
                    // AsyncStatus::Completed
                    Ok(1) => break operation.GetResults().ok(),
                    _ => break None,
                }
            }
        }};
    }

    /// `getStartupTask` (line 11): the package's first startup task.
    fn startup_task() -> Option<StartupTask> {
        if !is_packaged() {
            // Port: the C++ let WinRT throw for an unpackaged process.
            return None;
        }
        let tasks = wait_for!(
            StartupTask::GetForCurrentPackageAsync().ok()?,
            FIND_TASK_TIMEOUT
        )?;
        let count = tasks.Size().ok()?;
        (0..count).find_map(|i| tasks.GetAt(i).ok())
    }

    pub fn enable() -> bool {
        let Some(task) = startup_task() else {
            return false;
        };
        let Ok(operation) = task.RequestEnableAsync() else {
            return false;
        };
        wait_for!(operation, ENABLE_TIMEOUT) == Some(StartupTaskState::Enabled)
    }

    pub fn disable() -> bool {
        let Some(task) = startup_task() else {
            return false;
        };
        task.Disable().is_ok()
            && task
                .State()
                .is_ok_and(|state| state != StartupTaskState::Enabled)
    }
}

/// Whether the process runs from an MSIX package (the Store build):
/// `GetCurrentPackageFullName` doesn't answer `APPMODEL_ERROR_NO_PACKAGE`.
pub fn is_packaged() -> bool {
    #[cfg(windows)]
    {
        win::is_packaged()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// `Enable` (`windows_app_startup.cc:36`): asks Windows to start the app at
/// sign-in. True when the task ends up enabled; false when it doesn't
/// (turned off in Task Manager or by policy, the user said no), when the
/// process isn't packaged, or on a timeout or error.
pub fn enable() -> bool {
    #[cfg(windows)]
    {
        win::enable()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// `Disable` (line 61): turns the startup task off. True when it is no
/// longer enabled; false when the process isn't packaged or on error.
pub fn disable() -> bool {
    #[cfg(windows)]
    {
        win::disable()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `cargo test` runs unpackaged, so both calls must say no at once
    /// rather than wait for WinRT.
    #[test]
    fn an_unpackaged_process_has_no_startup_task() {
        assert!(!is_packaged());
        let start = std::time::Instant::now();
        assert!(!enable());
        assert!(!disable());
        assert!(start.elapsed() < FIND_TASK_TIMEOUT);
    }
}
