//! Whether media is playing, from the system's media sessions. Port of
//! `windows_media_status.cc`.
//!
//! Windows keeps a list of the apps playing media (the list behind the media
//! controls in the volume flyout) and picks one as the current session. The
//! idle detection asks every second whether that session is playing, so it
//! doesn't dim the displays during a video.
//!
//! [`MediaWatcher`] owns a thread that holds the session manager and keeps
//! the answer in a cache, so [`MediaWatcher::playback_status`] never waits.
//! The thread reads the status again when the manager says the current
//! session changed, when that session says its playback changed, and every
//! [`RECHECK_INTERVAL`] in case an app updates without the event.
//!
//! Port: the C++ asked for the manager and read the status on every call,
//! on the caller's thread, giving up after 100 ms with "closed". Here the
//! thread asks for the manager once (again only if that fails), keeps it
//! while the watcher lives, and the status is the one read at the last
//! event or recheck.

use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long the thread waits for the session manager each time it asks
/// (`RequestAsync`).
///
/// Port: the C++ waited 100 ms on the calling thread
/// (`windows_media_status.cc:24`). The module's thread can wait longer, which
/// helps at sign-in, when the media service may still be starting.
pub const MANAGER_TIMEOUT: Duration = Duration::from_secs(1);

/// How long `TryGetMediaPropertiesAsync` gets, as in the C++ (line 78).
pub const INFO_TIMEOUT: Duration = Duration::from_millis(100);

/// How often the thread reads the status again without an event.
pub const RECHECK_INTERVAL: Duration = Duration::from_secs(5);

/// How long [`MediaWatcher::start`] waits for the first read before
/// answering anyway (the cache says "closed" until it lands).
pub const START_TIMEOUT: Duration = Duration::from_secs(2);

/// How long dropping the watcher waits for its thread to end. A thread stuck
/// in a call to a hung app is left to end with the process.
pub const STOP_TIMEOUT: Duration = Duration::from_secs(2);

/// `GlobalSystemMediaTransportControlsSessionPlaybackStatus::Closed`, also
/// cached when there is no session or it can't be read.
const CLOSED: i32 = 0;

/// The name `getPlaybackStatus` gives a
/// `GlobalSystemMediaTransportControlsSessionPlaybackStatus` value
/// (`windows_media_status.cc:38`). `Closed` (0), and any value the C++
/// didn't list, keep its starting value "closed".
pub fn status_name(status: i32) -> &'static str {
    match status {
        1 => "opened",
        2 => "changing",
        3 => "stopped",
        4 => "playing",
        5 => "paused",
        _ => "closed",
    }
}

/// The name `getPlaybackInfo` gives a `MediaPlaybackType` value for its
/// `type` (line 118): "music", "video", "image", or "unknown" for anything
/// else, including an app that doesn't say.
pub fn playback_type_name(kind: i32) -> &'static str {
    match kind {
        1 => "music",
        2 => "video",
        3 => "image",
        _ => "unknown",
    }
}

/// What the current session is playing, shaped as `getPlaybackInfo`'s
/// result (`windows_media_status.cc:61`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaInfo {
    pub title: String,
    pub subtitle: String,
    pub artist: String,
    /// `album`
    pub album: String,
    /// `albumartist`
    pub album_artist: String,
    /// `source`: the app's AppUserModelID, such as `Spotify.exe`.
    pub source: String,
    /// `tracks`: the album's track count; 0 when the app doesn't say.
    pub tracks: i32,
    /// `tracknumber`
    pub track_number: i32,
    /// `type`: see [`playback_type_name`].
    pub kind: &'static str,
}

/// Work for the module's thread.
enum Message {
    /// Read the status again (an event fired).
    Refresh,
    /// Read the current session's [`MediaInfo`] and send it back.
    Info(SyncSender<Option<MediaInfo>>),
    Stop,
}

/// Watches the system's current media session on a thread it owns and
/// keeps its playback status ready to read. Dropping it stops the thread.
pub struct MediaWatcher {
    /// The current session's raw playback status, [`CLOSED`] when there is
    /// none.
    status: Arc<AtomicI32>,
    inbox: Sender<Message>,
    thread: Option<JoinHandle<()>>,
}

impl MediaWatcher {
    /// Starts the thread, which joins the multithreaded COM apartment, asks
    /// for the session manager and reads the status once. Waits for that
    /// first read, at most [`START_TIMEOUT`].
    ///
    /// Err when the thread can't be started or can't join the apartment.
    /// A manager that can't be had is not an error: the status reads
    /// "closed", as the C++ answered, and the thread keeps asking.
    pub fn start() -> Result<MediaWatcher, String> {
        #[cfg(not(windows))]
        {
            Err("media status needs Windows".into())
        }
        #[cfg(windows)]
        {
            let status = Arc::new(AtomicI32::new(CLOSED));
            let (inbox, messages) = mpsc::channel();
            let (ready_sender, ready) = mpsc::sync_channel(1);
            let thread = {
                let status = Arc::clone(&status);
                let outbox = inbox.clone();
                std::thread::Builder::new()
                    .name("tt-media-status".into())
                    .spawn(move || {
                        let _exit = win::Exit(&status);
                        win::run(&messages, outbox, &status, &ready_sender);
                    })
                    .map_err(|error| format!("couldn't start the media status thread: {error}"))?
            };
            let watcher = MediaWatcher {
                status,
                inbox,
                thread: Some(thread),
            };
            Self::ready(watcher, &ready)
        }
    }

    /// The thread's first answer: ready, failed, or still working after
    /// [`START_TIMEOUT`] (the watcher is returned and catches up).
    #[cfg(windows)]
    fn ready(
        watcher: MediaWatcher,
        ready: &Receiver<Result<(), String>>,
    ) -> Result<MediaWatcher, String> {
        match ready.recv_timeout(START_TIMEOUT) {
            Ok(Ok(())) | Err(RecvTimeoutError::Timeout) => Ok(watcher),
            // The thread has ended; dropping the watcher joins it.
            Ok(Err(error)) => Err(error),
            Err(RecvTimeoutError::Disconnected) => {
                Err("the media status thread stopped while starting".into())
            }
        }
    }

    /// `getPlaybackStatus` (`windows_media_status.cc:19`), from the cache:
    /// "playing", "paused", "stopped", "changing" (between tracks),
    /// "opened", or "closed" when there is no current session, the manager
    /// isn't available, the session can't be read or the thread has
    /// stopped.
    ///
    /// Never Err: the C++ caught every failure and answered "closed", and so
    /// does this.
    pub fn playback_status(&self) -> Result<String, String> {
        Ok(status_name(self.status.load(Ordering::Relaxed)).to_owned())
    }

    /// `getPlaybackInfo` (line 61): what the current session is playing.
    /// `None` where the C++ returned an empty object: no session, no
    /// manager, or the app didn't answer within [`INFO_TIMEOUT`].
    ///
    /// Unlike [`playback_status`](Self::playback_status) this asks the
    /// session and waits for the answer (usually a few milliseconds; at
    /// most about [`MANAGER_TIMEOUT`] plus [`INFO_TIMEOUT`]). The app only
    /// needs the status.
    ///
    /// Port: the asking happens on the module's thread, not the caller's.
    /// A field the session fails to give is left empty (or 0), where the C++
    /// left that key and every later one out.
    pub fn playback_info(&self) -> Option<MediaInfo> {
        let (reply, answer) = mpsc::sync_channel(1);
        self.inbox.send(Message::Info(reply)).ok()?;
        answer
            .recv_timeout(MANAGER_TIMEOUT + INFO_TIMEOUT + Duration::from_secs(1))
            .ok()
            .flatten()
    }
}

impl Drop for MediaWatcher {
    fn drop(&mut self) {
        let _ = self.inbox.send(Message::Stop);
        let Some(thread) = self.thread.take() else {
            return;
        };
        // A thread still stuck after the timeout is detached rather than
        // holding up whoever drops the watcher (the app, on its way out).
        let deadline = Instant::now() + STOP_TIMEOUT;
        while !thread.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        if thread.is_finished() {
            let _ = thread.join();
        }
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use crate::winrt::wait_for;
    use windows::Foundation::TypedEventHandler;
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
    };
    use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
    use windows::core::{IUnknown, Interface, RuntimeType};

    /// Runs as the thread ends, however it ends (a panic included): the
    /// cache goes back to "closed", the answer the C++ gave on any failure.
    pub struct Exit<'a>(pub &'a AtomicI32);

    impl Drop for Exit<'_> {
        fn drop(&mut self) {
            self.0.store(CLOSED, Ordering::Relaxed);
        }
    }

    /// Leaves the apartment joined in [`run`].
    struct Apartment;

    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: balances the RoInitialize that made this value, on the
            // same thread, after the WinRT objects made here were released
            // (they are declared after it, so dropped first).
            unsafe { RoUninitialize() };
        }
    }

    /// The thread: joins the apartment, reads the status once and says it's
    /// ready, then reads it again on each event and every
    /// [`RECHECK_INTERVAL`] until told to stop.
    pub fn run(
        messages: &Receiver<Message>,
        outbox: Sender<Message>,
        status: &AtomicI32,
        ready: &SyncSender<Result<(), String>>,
    ) {
        // SAFETY: the thread's first COM call; the multithreaded apartment,
        // so the manager's events arrive on pool threads without a message
        // loop here.
        if let Err(error) = unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
            let _ = ready.send(Err(format!("couldn't join the COM apartment: {error}")));
            return;
        }
        let _apartment = Apartment;
        let mut watch = Watch {
            outbox,
            status,
            manager: None,
            session: None,
        };
        watch.refresh();
        let _ = ready.send(Ok(()));
        loop {
            match messages.recv_timeout(RECHECK_INTERVAL) {
                Ok(Message::Refresh) | Err(RecvTimeoutError::Timeout) => watch.refresh(),
                Ok(Message::Info(reply)) => {
                    let _ = reply.send(watch.info());
                }
                Ok(Message::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            }
        }
    }

    /// An event handler that only asks the thread to read the status again,
    /// so it never blocks the pool thread it runs on.
    fn refresh_handler<S, A>(outbox: &Sender<Message>) -> TypedEventHandler<S, A>
    where
        S: RuntimeType + 'static,
        A: RuntimeType + 'static,
    {
        let outbox = outbox.clone();
        TypedEventHandler::new(move |_, _| {
            let _ = outbox.send(Message::Refresh);
            Ok(())
        })
    }

    /// COM identity: whether two references are to the same session.
    fn same_object(a: &Session, b: &Session) -> bool {
        match (a.cast::<IUnknown>(), b.cast::<IUnknown>()) {
            (Ok(a), Ok(b)) => a.as_raw() == b.as_raw(),
            _ => false,
        }
    }

    /// What the thread holds. Every WinRT object here is made and released
    /// on the module's thread.
    struct Watch<'a> {
        outbox: Sender<Message>,
        status: &'a AtomicI32,
        /// With its `CurrentSessionChanged` registration.
        manager: Option<(Manager, Option<i64>)>,
        /// The session followed, with its `PlaybackInfoChanged`
        /// registration.
        session: Option<(Session, Option<i64>)>,
    }

    impl Watch<'_> {
        fn refresh(&mut self) {
            let status = self.read().unwrap_or(CLOSED);
            self.status.store(status, Ordering::Relaxed);
        }

        /// `getPlaybackStatus`'s reading (line 29 to 36), with the manager
        /// kept and the current session followed for its events.
        fn read(&mut self) -> Option<i32> {
            let manager = self.manager()?;
            let current = match manager.GetCurrentSession() {
                Ok(session) => Some(session),
                // A null session (no app playing) comes back as an empty
                // error.
                Err(error) if error.code().is_ok() => None,
                Err(_) => {
                    // The manager has failed (the media service restarted,
                    // say): ask for a new one next time.
                    self.drop_manager();
                    None
                }
            };
            self.follow(current.as_ref());
            let info = current?.GetPlaybackInfo().ok()?;
            info.PlaybackStatus().ok().map(|status| status.0)
        }

        /// The manager, asked for (and its event registered) if there is
        /// none yet.
        fn manager(&mut self) -> Option<Manager> {
            if self.manager.is_none() {
                let manager = wait_for!(Manager::RequestAsync().ok()?, MANAGER_TIMEOUT)?;
                // A failed registration leaves the recheck to notice changes.
                let token = manager
                    .CurrentSessionChanged(&refresh_handler(&self.outbox))
                    .ok();
                self.manager = Some((manager, token));
            }
            self.manager.as_ref().map(|(manager, _)| manager.clone())
        }

        fn drop_manager(&mut self) {
            self.follow(None);
            if let Some((manager, Some(token))) = self.manager.take() {
                let _ = manager.RemoveCurrentSessionChanged(token);
            }
        }

        /// Moves the `PlaybackInfoChanged` registration to `current` when the
        /// current session has changed.
        fn follow(&mut self, current: Option<&Session>) {
            let unchanged = match (&self.session, current) {
                (Some((followed, _)), Some(current)) => same_object(followed, current),
                (None, None) => true,
                _ => false,
            };
            if unchanged {
                return;
            }
            if let Some((followed, Some(token))) = self.session.take() {
                let _ = followed.RemovePlaybackInfoChanged(token);
            }
            if let Some(current) = current {
                let token = current
                    .PlaybackInfoChanged(&refresh_handler(&self.outbox))
                    .ok();
                self.session = Some((current.clone(), token));
            }
        }

        /// `getPlaybackInfo` (line 61) for the current session.
        fn info(&mut self) -> Option<MediaInfo> {
            let session = self.manager()?.GetCurrentSession().ok()?;
            let properties = wait_for!(session.TryGetMediaPropertiesAsync().ok()?, INFO_TIMEOUT)?;
            let text = |value: windows::core::Result<windows::core::HSTRING>| {
                value.map(|text| text.to_string_lossy()).unwrap_or_default()
            };
            let kind = properties
                .PlaybackType()
                .and_then(|kind| kind.Value())
                .map_or(0, |kind| kind.0);
            Some(MediaInfo {
                title: text(properties.Title()),
                subtitle: text(properties.Subtitle()),
                artist: text(properties.Artist()),
                album: text(properties.AlbumTitle()),
                album_artist: text(properties.AlbumArtist()),
                source: text(session.SourceAppUserModelId()),
                tracks: properties.AlbumTrackCount().unwrap_or_default(),
                track_number: properties.TrackNumber().unwrap_or_default(),
                kind: playback_type_name(kind),
            })
        }
    }

    impl Drop for Watch<'_> {
        fn drop(&mut self) {
            self.drop_manager();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_are_named_as_the_cpp_names_them() {
        let names: Vec<_> = (0..=5).map(status_name).collect();
        assert_eq!(
            names,
            [
                "closed", "opened", "changing", "stopped", "playing", "paused"
            ]
        );
        // Values the C++ didn't list keep its starting value
        assert_eq!(status_name(6), "closed");
        assert_eq!(status_name(-1), "closed");
    }

    #[test]
    fn playback_types_are_named_as_the_cpp_names_them() {
        let names: Vec<_> = (0..=4).map(playback_type_name).collect();
        assert_eq!(names, ["unknown", "music", "video", "image", "unknown"]);
    }

    #[test]
    fn the_watcher_can_be_shared_between_threads() {
        fn shareable<T: Send + Sync>() {}
        shareable::<MediaWatcher>();
    }

    #[cfg(windows)]
    #[test]
    fn the_numbers_match_the_windows_sdk() {
        use windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus as S;
        use windows::Media::MediaPlaybackType as T;
        for (status, name) in [
            (S::Closed, "closed"),
            (S::Opened, "opened"),
            (S::Changing, "changing"),
            (S::Stopped, "stopped"),
            (S::Playing, "playing"),
            (S::Paused, "paused"),
        ] {
            assert_eq!(status_name(status.0), name);
        }
        for (kind, name) in [
            (T::Unknown, "unknown"),
            (T::Music, "music"),
            (T::Video, "video"),
            (T::Image, "image"),
        ] {
            assert_eq!(playback_type_name(kind.0), name);
        }
    }

    /// Reads whatever this machine is playing (changing nothing): the
    /// status comes from the cache at once, and dropping stops the thread.
    #[cfg(windows)]
    #[test]
    fn the_watcher_answers_from_its_cache_and_stops() {
        let watcher = MediaWatcher::start().expect("the watcher starts");
        let start = Instant::now();
        for _ in 0..100 {
            let status = watcher.playback_status().expect("never Err");
            assert!(
                [
                    "closed", "opened", "changing", "stopped", "playing", "paused"
                ]
                .contains(&status.as_str()),
                "{status}"
            );
        }
        assert!(start.elapsed() < Duration::from_millis(50));
        let _ = watcher.playback_info();
        let start = Instant::now();
        drop(watcher);
        assert!(start.elapsed() < STOP_TIMEOUT);
    }
}
