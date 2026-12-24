//! A fake `ShellPlatform`: the registry, accent, network answers and dialog
//! choices the tests set, and the tray, start-up, mouse-hook, installer and
//! quit calls the core makes.

use futures::future::LocalBoxFuture;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::path::{Path, PathBuf};
use tt_host::shell::{DownloadProgress, HttpResponse, ShellPlatform, ThemeRegistry, TrayMenuItem};

#[derive(Default)]
pub struct FakeShell {
    /// `Platform::has_tray`.
    pub has_tray: Cell<bool>,
    pub tooltips: RefCell<Vec<String>>,
    /// `(light, icon)` of each icon set.
    pub tray_icons: RefCell<Vec<(bool, String)>>,
    pub menus: RefCell<Vec<Vec<TrayMenuItem>>>,
    /// Whether the mouse hook starts; counts the starts.
    pub mouse_hook_works: Cell<bool>,
    pub mouse_hook_starts: Cell<usize>,
    /// The theme values (`None`: the key can't be opened) and the taskbar's
    /// `StuckRects3` bytes.
    pub theme: RefCell<Option<ThemeRegistry>>,
    pub taskbar: RefCell<Option<Vec<u8>>>,
    pub accent: RefCell<Option<String>>,
    pub palette: RefCell<Vec<(String, [u8; 3])>>,
    pub native_themes: RefCell<Vec<String>>,
    pub run_at_login: RefCell<Vec<(String, bool)>>,
    pub startup_tasks: RefCell<Vec<bool>>,
    pub portable: Cell<bool>,
    /// URLs fetched, and the answer after 10 ms (`None`: offline).
    pub gets: RefCell<Vec<String>>,
    pub get_reply: RefCell<Option<HttpResponse>>,
    /// JSON posted, by URL.
    pub posts: RefCell<Vec<(String, Value)>>,
    /// Downloads asked for, and how they go: chunks of this many bytes,
    /// 10 ms apart, then the error if there is one.
    pub downloads: RefCell<Vec<(String, PathBuf)>>,
    pub download_chunks: RefCell<Vec<u64>>,
    pub download_error: RefCell<Option<String>>,
    /// Installers started, and the error starting one gives.
    pub installers: RefCell<Vec<PathBuf>>,
    pub installer_error: RefCell<Option<String>>,
    pub quits: Cell<usize>,
    /// `(title, default path)` of each save dialog, and what it answers.
    pub save_dialogs: RefCell<Vec<(String, PathBuf)>>,
    pub save_to: RefCell<Option<PathBuf>>,
    pub desktop: RefCell<Option<PathBuf>>,
}

impl ShellPlatform for FakeShell {
    fn set_tray_icon(&self, light: bool, icon: &str) {
        self.tray_icons.borrow_mut().push((light, icon.to_owned()));
    }
    fn set_tray_menu(&self, items: &[TrayMenuItem]) {
        self.menus.borrow_mut().push(items.to_vec());
    }
    fn enable_mouse_events(&self) -> bool {
        self.mouse_hook_starts.set(self.mouse_hook_starts.get() + 1);
        self.mouse_hook_works.get()
    }
    fn read_theme_registry(&self) -> Result<ThemeRegistry, String> {
        self.theme.borrow().ok_or_else(|| "no key".to_owned())
    }
    fn read_taskbar_registry(&self) -> Result<Vec<u8>, String> {
        self.taskbar
            .borrow()
            .clone()
            .ok_or_else(|| "no key".to_owned())
    }
    fn accent_color(&self) -> Option<String> {
        self.accent.borrow().clone()
    }
    fn accent_palette(&self) -> Vec<(String, [u8; 3])> {
        self.palette.borrow().clone()
    }
    fn set_native_theme(&self, theme: &str) {
        self.native_themes.borrow_mut().push(theme.to_owned());
    }
    fn set_run_at_login(&self, value_name: &str, enabled: bool) -> Result<(), String> {
        self.run_at_login
            .borrow_mut()
            .push((value_name.to_owned(), enabled));
        Ok(())
    }
    fn set_startup_task(&self, enabled: bool) -> Result<(), String> {
        self.startup_tasks.borrow_mut().push(enabled);
        Ok(())
    }
    fn is_portable(&self) -> bool {
        self.portable.get()
    }
    fn http_get(&self, url: &str) -> LocalBoxFuture<'static, Result<HttpResponse, String>> {
        self.gets.borrow_mut().push(url.to_owned());
        let reply = self.get_reply.borrow().clone();
        Box::pin(async move {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            reply.ok_or_else(|| "offline".to_owned())
        })
    }
    fn http_post_json(
        &self,
        url: &str,
        body: &Value,
    ) -> LocalBoxFuture<'static, Result<u16, String>> {
        self.posts.borrow_mut().push((url.to_owned(), body.clone()));
        Box::pin(async { Ok(204) })
    }
    fn download(
        &self,
        url: &str,
        path: &Path,
        progress: DownloadProgress,
    ) -> LocalBoxFuture<'static, Result<u64, String>> {
        self.downloads
            .borrow_mut()
            .push((url.to_owned(), path.to_owned()));
        let chunks = self.download_chunks.borrow().clone();
        let error = self.download_error.borrow().clone();
        let path = path.to_owned();
        Box::pin(async move {
            let mut file = std::fs::File::create(&path).map_err(|e| e.to_string())?;
            let mut written = 0;
            for chunk in chunks {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                file.write_all(&vec![0u8; chunk as usize])
                    .map_err(|e| e.to_string())?;
                written += chunk;
                progress(written);
            }
            match error {
                Some(error) => Err(error),
                None => Ok(written),
            }
        })
    }
    fn run_installer(&self, path: &Path) -> Result<(), String> {
        self.installers.borrow_mut().push(path.to_owned());
        match self.installer_error.borrow().clone() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
    fn os_release(&self) -> String {
        "10.0.26300".into()
    }
    fn quit(&self) {
        self.quits.set(self.quits.get() + 1);
    }
    fn save_file_dialog(
        &self,
        title: &str,
        default_path: &Path,
    ) -> LocalBoxFuture<'static, Option<PathBuf>> {
        self.save_dialogs
            .borrow_mut()
            .push((title.to_owned(), default_path.to_owned()));
        let answer = self.save_to.borrow().clone();
        Box::pin(async move {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            answer
        })
    }
    fn desktop_dir(&self) -> Option<PathBuf> {
        self.desktop.borrow().clone()
    }
}
