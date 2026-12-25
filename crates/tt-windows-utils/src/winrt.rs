//! What the WinRT ports (`app_startup`, `media_status`) share.

/// C++/WinRT's `wait_for`: `Some(result)` when the operation completed
/// within the timeout, `None` when it failed, was cancelled or is still
/// running (it is then left to finish on its own, as in the C++).
///
/// Port: polls the status every 10 ms rather than waiting on a completion
/// handler, which would need the `windows-future` crate directly.
macro_rules! wait_for {
    ($operation:expr, $timeout:expr) => {{
        let operation = $operation;
        let deadline = std::time::Instant::now() + $timeout;
        loop {
            match operation.Status().map(|s| s.0) {
                // AsyncStatus::Started
                Ok(0) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(10))
                }
                // AsyncStatus::Completed
                Ok(1) => break operation.GetResults().ok(),
                _ => break None,
            }
        }
    }};
}

pub(crate) use wait_for;
