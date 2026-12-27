//! The settings window as a GPUI view: the title bar, the navigation, the
//! scrolling page, and the plumbing every page uses ([`Ui`]). Row ids in
//! comments (SW11, …) are rows of `FEATURE_CHECKLIST.md`.

use std::any::{Any, TypeId};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, CursorStyle, FocusHandle, FontWeight, KeyDownEvent, Role,
    ScrollHandle, SharedString, Subscription, Task, Window, WindowBackgroundAppearance,
    WindowControlArea, div, point, px, relative, rgb,
};
use gpui_component::scroll::ScrollableElement as _;
use serde_json::Value;

use crate::model::Message;
use crate::motion::{self, Transition};
use crate::panel::Send;
use crate::theme::Fonts;

use super::controls::Controls;
use super::look::{Look, apply_component_theme};
use super::model::{AppInfo, Page, SettingsModel};
use super::pages;

/// Below this window width the navigation shows icons only (SW33).
pub const NARROW_WIDTH: f32 = 880.0;
/// The title bar's height (SW11).
pub const TITLE_BAR_HEIGHT: f32 = 30.0;

/// Windows 11's page slide in (`pageSectionIn`, 0.6 s).
const PAGE_IN: Duration = Duration::from_millis(600);
/// The navigation indicator's grow and fade (`transition: transform 0.2s,
/// opacity 0.2s`).
const NAV_INDICATOR: Duration = Duration::from_millis(200);
/// A card's children sliding in (`settingsOptionChildrenIn`, 0.3 s).
pub(crate) const CHILDREN_IN: Duration = Duration::from_millis(300);
/// The expand arrow turning (`transition: transform 0.2s`).
pub(crate) const ARROW_TURN: Duration = Duration::from_millis(200);
/// The display cards fading in when Monitor Settings appears
/// (`sliderFadeIn`, 0.4 s).
pub(crate) const DISPLAYS_IN: Duration = Duration::from_millis(400);

/// What the settings window needs from the app.
pub struct SettingsOptions {
    /// Where the window's messages go: every page-to-host message, as the
    /// React window sent it (channel and JSON payload, `null` for none). See
    /// [`crate::settings`] for which ones the shell handles.
    pub send: Send,
    /// The app's version, Store build, settings path and Mica support.
    pub app: AppInfo,
    /// The settings as the window opens (`jsVars.settings`), or `null`.
    pub settings: Value,
    /// The last `theme-settings` payload (`jsVars.lastTheme`), or `null`.
    pub theme: Value,
    /// Tells Windows whether the window is dark, for its frame and the Mica
    /// behind it (`tt_shell::flyout::dark_frame`). Called when the theme
    /// changes and after GPUI sets it back to the apps' theme. `None` leaves
    /// GPUI's choice.
    pub dark_frame: Option<DarkFrame>,
}

/// What [`SettingsOptions::dark_frame`] calls, with whether the window is
/// dark.
pub type DarkFrame = Rc<dyn Fn(&mut Window, bool)>;

/// The settings window.
pub struct SettingsWindow {
    pub(crate) model: SettingsModel,
    send: Send,
    focus: HashMap<String, FocusHandle>,
    expanded: HashSet<String>,
    pub(crate) controls: Controls,
    page_states: HashMap<TypeId, Box<dyn Any>>,
    scroll: ScrollHandle,
    /// When the shown page appeared, for its slide in.
    page_shown: Instant,
    /// The last page change: the page left, the page shown, and when.
    nav_change: Option<(Page, Page, Instant)>,
    /// Cards expanded or collapsed lately: whether they opened, and when.
    expand_changes: HashMap<String, (bool, Instant)>,
    /// Holds every animation this long after it began (the example's
    /// frame captures).
    motion_at: Option<Duration>,
    flush_task: Option<Task<()>>,
    applied_look: Option<Look>,
    dark_frame: Option<DarkFrame>,
    pub(crate) subscriptions: Vec<Subscription>,
}

impl SettingsWindow {
    /// A window on the General page. Sends the start-up requests through
    /// `options.send` straight away, and the closing messages
    /// ([`SettingsModel::close_messages`]) when the view is dropped.
    ///
    /// The app must have called [`crate::settings::init`], and must put the
    /// view in a [`gpui_component::Root`] ([`crate::settings::root`]), which
    /// gives Tab its focus order.
    pub fn new(options: SettingsOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut model = SettingsModel::new(options.app, options.settings, options.theme);
        model.set_fonts(Fonts::from_names(&cx.text_system().all_font_names()));
        let send = options.send;
        let close = cx.on_release({
            let send = send.clone();
            move |this: &mut Self, _| {
                for message in this.model.close_messages(Instant::now()) {
                    send(&message.channel, message.data);
                }
            }
        });
        let mut this = Self {
            model,
            send,
            focus: HashMap::new(),
            expanded: HashSet::new(),
            controls: Controls::default(),
            page_states: HashMap::new(),
            scroll: ScrollHandle::new(),
            page_shown: Instant::now(),
            nav_change: None,
            expand_changes: HashMap::new(),
            motion_at: None,
            flush_task: None,
            applied_look: None,
            dark_frame: options.dark_frame,
            subscriptions: vec![close],
        };
        // GPUI sets the frame back to the apps' theme when Windows' theme
        // changes; put ours back
        let appearance = cx.observe_window_appearance(window, |this, window, _| {
            if let (Some(frame), Some(look)) = (&this.dark_frame, this.applied_look) {
                frame(window, look.dark);
            }
        });
        this.subscriptions.push(appearance);
        this.apply_look(window, cx);
        for message in this.model.startup_messages() {
            (this.send)(&message.channel, message.data);
        }
        this
    }

    /// A host-to-page event, by channel, with its JSON payload (the
    /// `ipc.on` handlers of settings-preload.js and the light sensor pages,
    /// ME1 to ME13): `settings-updated`, `monitors-updated`,
    /// `localization-updated`, `theme-settings`, `update-colors`,
    /// `latest-version`, `updateProgress`, `native-brightness-key`,
    /// `ddc-safety-status`, `window-history`, `light-sensor--windows` and
    /// `light-sensor--yocto`. Others are ignored.
    pub fn host_event(&mut self, channel: &str, data: &Value, cx: &mut Context<Self>) {
        let messages = self.model.host_event(channel, data, Instant::now());
        self.dispatch(messages, cx);
    }

    /// The state behind the view.
    pub fn model(&self) -> &SettingsModel {
        &self.model
    }

    /// The look the window draws with, so the app can pick the backdrop when
    /// it makes the window ([`Look::mica`]).
    pub fn look(&self) -> Look {
        self.model.look()
    }

    /// Shows a page, as a click on its navigation item does (SW39): scrolls
    /// to the top, collapses the cards (only the shown page existed in
    /// React, so leaving one threw its state away) and asks for the displays
    /// again.
    pub fn set_page(&mut self, page: Page, cx: &mut Context<Self>) {
        let from = self.model.page();
        if page != from {
            self.expanded.clear();
            self.expand_changes.clear();
            // React mounted a new page, which played the slide in
            let now = Instant::now();
            self.page_shown = now;
            self.nav_change = Some((from, page, now));
        }
        let messages = self.model.set_page(page);
        self.scroll.set_offset(point(px(0.0), px(0.0)));
        self.dispatch(messages, cx);
    }

    /// Runs `f` on the model, then sends what it returns and redraws.
    pub fn apply(
        &mut self,
        f: impl FnOnce(&mut SettingsModel, Instant) -> Vec<Message>,
        cx: &mut Context<Self>,
    ) {
        let messages = f(&mut self.model, Instant::now());
        self.dispatch(messages, cx);
    }

    /// Sends messages, each after its delay, and sees to the throttle.
    pub fn dispatch(&mut self, messages: Vec<Message>, cx: &mut Context<Self>) {
        for message in messages {
            if message.delay.is_zero() {
                (self.send)(&message.channel, message.data);
            } else {
                let send = self.send.clone();
                cx.spawn(async move |_, cx| {
                    cx.background_executor().timer(message.delay).await;
                    send(&message.channel, message.data);
                })
                .detach();
            }
        }
        self.schedule_flush(cx);
        cx.notify();
    }

    /// Sends one message, with no change to the model.
    pub fn send(&self, channel: &str, data: Value) {
        (self.send)(channel, data);
    }

    /// Wakes when the throttle or the debounce is due, for as long as one is.
    fn schedule_flush(&mut self, cx: &mut Context<Self>) {
        if self.flush_task.is_some() {
            return;
        }
        let Some(wait) = self.model.next_flush(Instant::now()) else {
            return;
        };
        self.flush_task = Some(cx.spawn(async move |this, cx| {
            let mut wait = wait;
            loop {
                cx.background_executor()
                    .timer(wait.max(Duration::from_millis(1)))
                    .await;
                let next = this.update(cx, |this, cx| {
                    let now = Instant::now();
                    for message in this.model.flush(now) {
                        (this.send)(&message.channel, message.data);
                    }
                    let next = this.model.next_flush(now);
                    if next.is_none() {
                        this.flush_task = None;
                    }
                    cx.notify();
                    next
                });
                match next {
                    Ok(Some(next)) => wait = next,
                    _ => break,
                }
            }
        }));
    }

    /// A focus handle kept by name, made on first use. It is a tab stop:
    /// GPUI takes `.tab_index` from an element only when the element makes
    /// its handle, so a handle passed to `.track_focus` must say so itself,
    /// or Tab skips it.
    pub fn focus_handle(&mut self, key: &str, cx: &mut Context<Self>) -> FocusHandle {
        self.focus
            .entry(key.to_owned())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    /// Whether a card is expanded.
    pub fn is_expanded(&self, id: &str) -> bool {
        self.expanded.contains(id)
    }

    /// Expands or collapses a card.
    pub fn toggle_expanded(&mut self, id: &str, cx: &mut Context<Self>) {
        let opening = !self.expanded.remove(id);
        if opening {
            self.expanded.insert(id.to_owned());
        }
        self.expand_changes
            .insert(id.to_owned(), (opening, Instant::now()));
        cx.notify();
    }

    /// Holds every animation `at` after it began, and draws no more frames
    /// for them, or with `None` lets them run. For checking the animations
    /// frame by frame.
    #[doc(hidden)]
    pub fn hold_motion_at(&mut self, at: Option<Duration>, cx: &mut Context<Self>) {
        self.motion_at = at;
        cx.notify();
    }

    /// Scrolls the page to `y` px from its top (the example's captures).
    #[doc(hidden)]
    pub fn scroll_page_to(&mut self, y: f32, cx: &mut Context<Self>) {
        self.scroll.set_offset(point(px(0.0), px(-y)));
        cx.notify();
    }

    /// How long ago an animation that began at `start` did, as it is drawn.
    fn since(&self, start: Instant) -> Duration {
        self.motion_at.unwrap_or_else(|| start.elapsed())
    }

    /// How long ago the shown page appeared, as it is drawn: React mounted
    /// a page each time it was shown, which replayed its animations.
    pub(crate) fn page_age(&self) -> Duration {
        self.since(self.page_shown)
    }

    /// How far along an animation that began at `start` is, 0 to 1.
    fn progress(&self, start: Instant, duration: Duration) -> f32 {
        let now = start + self.since(start);
        Transition::new(start, duration).progress(now)
    }

    /// A card's last expand or collapse, if it is recent enough to still be
    /// moving: whether it opened, and how long ago.
    pub(crate) fn expand_change(&self, id: &str) -> Option<(bool, Duration)> {
        let (opening, at) = self.expand_changes.get(id)?;
        let ago = self.since(*at);
        (ago < CHILDREN_IN.max(ARROW_TURN)).then_some((*opening, ago))
    }

    /// Whether anything is still moving, so the next frame must be drawn.
    fn animating(&self, look: &Look) -> bool {
        if self.motion_at.is_some() {
            return false;
        }
        let page = (look.windows11 && self.progress(self.page_shown, PAGE_IN) < 1.0)
            || (self.model.page() == Page::Monitors && self.page_age() < DISPLAYS_IN);
        let nav = self
            .nav_change
            .is_some_and(|(_, _, at)| self.progress(at, NAV_INDICATOR) < 1.0);
        let cards = self
            .expand_changes
            .values()
            .any(|(_, at)| self.progress(*at, CHILDREN_IN.max(ARROW_TURN)) < 1.0);
        page || nav || cards
    }

    /// How far the navigation indicator of `page` has grown, 0 to 1: it
    /// grows from its left edge and fades in as the item is chosen, and the
    /// reverse as another is (SW37).
    fn indicator_scale(&self, page: Page) -> f32 {
        let active = self.model.page() == page;
        let Some((from, to, at)) = self.nav_change else {
            return if active { 1.0 } else { 0.0 };
        };
        let t = motion::ease(self.progress(at, NAV_INDICATOR));
        if page == to {
            t
        } else if page == from {
            1.0 - t
        } else if active {
            1.0
        } else {
            0.0
        }
    }

    /// A page's own view state, made with `Default` on first use and kept
    /// until the window closes.
    pub fn page_state<T: Default + 'static>(&mut self) -> &mut T {
        self.page_states
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Box::new(T::default()))
            .downcast_mut::<T>()
            .expect("keyed by type")
    }

    /// Follows a theme change: gpui-component's colours, and the backdrop.
    fn apply_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let look = self.model.look();
        if self.applied_look == Some(look) {
            return;
        }
        let backdrop_changed = self.applied_look.is_none_or(|l| l.mica != look.mica);
        let dark_changed = self.applied_look.is_none_or(|l| l.dark != look.dark);
        self.applied_look = Some(look);
        if dark_changed && let Some(frame) = &self.dark_frame {
            frame(window, look.dark);
        }
        apply_component_theme(&look, cx);
        if backdrop_changed {
            // SW5: switches live with the Mica setting and the style
            window.set_background_appearance(if look.mica {
                WindowBackgroundAppearance::MicaBackdrop
            } else {
                WindowBackgroundAppearance::Opaque
            });
        }
    }

    fn title_bar(
        &mut self,
        look: &Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let narrow = f32::from(window.viewport_size().width) < NARROW_WIDTH;
        let maximized = window.is_maximized();
        let icons = if look.icon_font == "Segoe Fluent Icons" {
            "Segoe Fluent Icons"
        } else {
            "Segoe MDL2 Assets"
        };
        let title = self.model.t("SETTINGS_TITLE");
        // SW12, SW13: GPUI hands these areas to Windows, so mouse presses act
        // as the system's caption buttons (with Snap). Clicks from the
        // keyboard or the accessibility tree reach the handlers.
        let button = |id: &'static str,
                      glyph: &'static str,
                      label: &'static str,
                      area: WindowControlArea,
                      close: bool| {
            let hover_bg = if close {
                look.close_hover
            } else {
                look.caption_hover
            };
            let hover_text = if close {
                rgb(0xffffff)
            } else {
                look.caption_icon_hover
            };
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .window_control_area(area)
                .w(px(46.0))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .font_family(icons)
                .text_size(px(10.0))
                .text_color(look.caption_icon)
                .hover(move |s| s.bg(hover_bg).text_color(hover_text))
                .child(glyph)
        };
        let min = button("min", "\u{E921}", "Minimize", WindowControlArea::Min, false)
            .on_click(|_, window, _| window.minimize_window());
        // Fix (checklist SW14): the restore glyph while maximised
        let max = button(
            "max",
            if maximized { "\u{E923}" } else { "\u{E922}" },
            if maximized { "Restore" } else { "Maximize" },
            WindowControlArea::Max,
            false,
        )
        .on_click(cx.listener(|this, _, window, _| {
            if window.is_maximized() {
                // GPUI can maximise but not restore; the shell does (MS25)
                this.send("windowToggleMaximize", Value::Null);
            } else {
                window.zoom_window();
            }
        }));
        let close = button("close", "\u{E8BB}", "Close", WindowControlArea::Close, true)
            .on_click(|_, window, _| window.remove_window());

        // SW11: Windows 10 drops the title in a narrow window
        let show_title = look.windows11 || !narrow;
        div()
            .id("title-bar")
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(px(TITLE_BAR_HEIGHT))
            .flex()
            .flex_row()
            .child(
                // SW15: the rest of the bar moves the window
                div()
                    .id("title-drag")
                    .window_control_area(WindowControlArea::Drag)
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .px(px(10.0))
                    .when(look.windows11, |d| d.pt(px(16.0)).pl(px(20.0)))
                    .text_size(px(12.0))
                    .when(look.variable_font(), |d| d.font_family("Segoe UI Variable"))
                    .when(show_title, |d| d.child(title)),
            )
            .child(
                div()
                    .h_full()
                    .flex()
                    .flex_row()
                    .child(min)
                    .child(max)
                    .child(close),
            )
            .into_any_element()
    }

    fn nav_item(
        &mut self,
        page: Page,
        look: &Look,
        narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.model.page() == page;
        let focus = self.focus_handle(&format!("nav-{}", page.id()), cx);
        let focused = focus.is_focused(window);
        let label = match page.label_key() {
            Some(key) => self.model.t(key),
            None => "Debug".to_owned(),
        };
        // SW38: Debug is a faint icon with no label until it is shown (or,
        // now, focused)
        let faint = page == Page::Debug && !active && !focused;
        // SW37: a 4 by 23 px bar at the item's left edge (`.item:before`),
        // rounded on Windows 11, which grows from the left and fades in
        let scale = self.indicator_scale(page);
        let indicator = div().flex_none().w(px(4.0)).h(px(23.0)).child(
            div()
                .h_full()
                .w(px(4.0 * scale))
                .when(look.windows11, |d| d.rounded(px(2.0)))
                .bg(look.nav_indicator)
                .opacity(scale),
        );
        let mut item = div()
            .id(SharedString::from(format!("nav-{}", page.id())))
            // Fix (checklist SW48): items are reached with Tab and taken with
            // Enter or Space; the arrow keys move between them
            .track_focus(&focus)
            .tab_index(0)
            .role(Role::Tab)
            .aria_label(label.clone())
            .aria_selected(active)
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .w_full()
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(|s| s.border_color(look.focus))
            .cursor(CursorStyle::PointingHand)
            .hover(|s| s.bg(look.nav_hover))
            .on_click(cx.listener(move |this, _, _, cx| this.set_page(page, cx)))
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                this.nav_key(page, e.keystroke.key.as_str(), window, cx);
            }));
        // `padding: 8px 10px; margin: 4px 0` around the 23 px indicator on
        // Windows 11, `padding: 13px` on Windows 10
        if look.windows11 {
            item = item
                .rounded(px(6.0))
                .my(px(4.0))
                .pr(px(10.0))
                .h(px(39.0))
                .when(active, |d| {
                    d.when_some(look.nav_active_bg, |d, bg| d.bg(bg))
                });
        } else {
            item = item.h(px(49.0)).pr(px(13.0));
        }
        if page == Page::Debug {
            item = item.mt_auto();
        }
        // The icon starts after the item's padding and the indicator's room
        let gap = if look.windows11 { 10.0 } else { 13.0 };
        item.child(indicator)
            .child(
                div()
                    .flex_none()
                    .ml(px(gap))
                    .w(px(31.0))
                    .font_family(look.icon_font)
                    .text_size(px(18.0))
                    .when(faint, |d| d.opacity(0.1))
                    .child(page.glyph()),
            )
            .when(!narrow && !faint, |d| {
                d.child(
                    div()
                        .whitespace_nowrap()
                        .text_size(px(if look.variable_font() { 13.0 } else { 14.0 }))
                        .when(look.variable_font(), |d| d.font_family("Segoe UI Variable"))
                        .child(label),
                )
            })
            .into_any_element()
    }

    /// Arrow keys, Home and End in the navigation: move to that item and
    /// show its page.
    fn nav_key(&mut self, from: Page, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let pages = Page::ALL;
        let at = pages.iter().position(|p| *p == from).unwrap_or(0);
        let to = match key {
            "down" => pages[(at + 1).min(pages.len() - 1)],
            "up" => pages[at.saturating_sub(1)],
            "home" => pages[0],
            "end" => pages[pages.len() - 1],
            _ => return,
        };
        cx.stop_propagation();
        self.set_page(to, cx);
        let focus = self.focus_handle(&format!("nav-{}", to.id()), cx);
        window.focus(&focus, cx);
    }
}

/// What a page's render function works with: the view, GPUI's window and
/// context, and the look. Controls are made through its methods (in
/// `controls/`), which keep their state between frames by id.
pub struct Ui<'a, 'b> {
    pub win: &'a mut SettingsWindow,
    pub window: &'a mut Window,
    pub cx: &'a mut Context<'b, SettingsWindow>,
    pub look: Look,
}

impl Ui<'_, '_> {
    /// The state behind the window.
    pub fn model(&self) -> &SettingsModel {
        &self.win.model
    }

    /// `T.t(key)`.
    pub fn t(&self, key: &str) -> String {
        self.win.model.t(key)
    }

    /// `T.t(key, ...args)`.
    pub fn t_args(&self, key: &str, args: &[&str]) -> String {
        self.win.model.t_args(key, args)
    }

    /// A page's own view state (see [`SettingsWindow::page_state`]).
    pub fn page_state<T: Default + 'static>(&mut self) -> &mut T {
        self.win.page_state::<T>()
    }

    /// An event handler that runs `f` on the model and sends what it
    /// returns.
    pub fn on<E: ?Sized + 'static>(
        &mut self,
        f: impl Fn(&mut SettingsModel, &E, Instant) -> Vec<Message> + 'static,
    ) -> impl Fn(&E, &mut Window, &mut App) + 'static {
        self.cx.listener(move |this, e: &E, _, cx| {
            let messages = f(&mut this.model, e, Instant::now());
            this.dispatch(messages, cx);
        })
    }

    /// An event handler with the whole view, for page code that needs more
    /// than the model (focus, page state, scrolling).
    pub fn on_view<E: ?Sized + 'static>(
        &mut self,
        f: impl Fn(&mut SettingsWindow, &E, &mut Window, &mut Context<SettingsWindow>) + 'static,
    ) -> impl Fn(&E, &mut Window, &mut App) + 'static {
        self.cx.listener(f)
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.apply_look(window, cx);
        let look = self.model.look();
        let narrow = f32::from(window.viewport_size().width) < NARROW_WIDTH;
        let page = self.model.page();

        let title_bar = self.title_bar(&look, window, cx);
        let nav_items: Vec<AnyElement> = Page::ALL
            .into_iter()
            .map(|p| self.nav_item(p, &look, narrow, window, cx))
            .collect();
        // SW33
        let nav = div()
            .id("nav")
            .role(Role::TabList)
            .aria_label(self.model.t("SETTINGS_TITLE"))
            .flex_none()
            .h_full()
            // 300 px (44 px narrow), plus Windows 11's 15 px padding
            .w(px(match (narrow, look.windows11) {
                (false, true) => 315.0,
                (false, false) => 300.0,
                (true, true) => 59.0,
                (true, false) => 44.0,
            }))
            .flex()
            .flex_col()
            .overflow_hidden()
            .when_some(look.sidebar_bg, |d, bg| d.bg(bg))
            .map(|d| {
                // As Electron drew them, inside its 1 px window border
                if look.windows11 {
                    d.pt(px(47.0)).pb(px(15.0)).pl(px(15.0))
                } else {
                    d.pt(px(TITLE_BAR_HEIGHT + 2.0))
                }
            })
            .children(nav_items);

        let page_title = match page.label_key() {
            Some(key) => self.model.t(key),
            None => "Debug".to_owned(),
        };
        let content = {
            let mut ui = Ui {
                win: self,
                window,
                cx,
                look,
            };
            pages::render(page, &mut ui)
        };
        // SW42
        let max_width = if look.windows11 { 1000.0 } else { 540.0 };
        // Windows 11 slides each page up 90 px and fades it in
        // (`pageSectionIn`): the fade takes the first 80 % of the time, both
        // eased out
        let (rise, fade) = if look.windows11 {
            let t = self.progress(self.page_shown, PAGE_IN);
            (
                90.0 * (1.0 - motion::ease_out_circ(t)),
                motion::ease_out_circ(motion::stretch(t, 0.0, 0.8)),
            )
        } else {
            (0.0, 1.0)
        };
        if self.animating(&look) {
            window.request_animation_frame();
        }
        let page_view = div()
            .id("page")
            .role(Role::TabPanel)
            .aria_label(page_title)
            .flex_1()
            .h_full()
            .min_w_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            // Chromium's 10 px scroll bar took room from the page when it
            // scrolled; ours is drawn over the page, so leave that room
            .pl(px(20.0))
            .pr(px(if f32::from(self.scroll.max_offset().y) > 0.0 {
                30.0
            } else {
                20.0
            }))
            .pt(px(if look.windows11 { 51.0 } else { 62.0 }))
            .pb(px(20.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .when(look.windows11, |d| d.items_center())
                    .child(
                        div()
                            .w_full()
                            .max_w(px(max_width))
                            .flex()
                            .flex_col()
                            .relative()
                            .top(px(rise))
                            .opacity(fade)
                            .children(content),
                    ),
            )
            .vertical_scrollbar(&self.scroll);

        div()
            .id("settings-window")
            .size_full()
            .relative()
            .flex()
            .flex_row()
            .font_family(look.font)
            // GPUI 0.3.0 leaves DirectWrite's kerning off; Chromium has it on
            .font_features(crate::text::kerning())
            .text_size(px(14.0))
            // Chromium's `line-height: normal` for Segoe UI: its ascent and
            // descent, 2724/2048 of the size (GPUI's default is 1.618)
            .line_height(relative(2724.0 / 2048.0))
            .font_weight(FontWeight::NORMAL)
            .text_color(look.text)
            .when_some(look.window_bg, |d, bg| d.bg(bg))
            .child(nav)
            .child(page_view)
            .child(title_bar)
    }
}
