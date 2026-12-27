//! General (checklist SG1 to SG24): start-up, language, theme, style,
//! Mica, the tray icon and analytics, then the troubleshooting options
//! (detection methods, the legacy DDC/CI method, the overlay, auto-apply,
//! report and reset).
//!
//! SG13, SG15, SG23 and SG24 are the host's (what a change or a reset
//! does); the page only sends the change. SG22 sends `reset-settings` at
//! once with no question, as today.

use std::sync::{Arc, LazyLock};
use std::time::Instant;

use gpui::prelude::*;
use gpui::{
    AnyElement, CursorStyle, FontWeight, Hsla, Image, ImageFormat, Role, SharedString, div, img,
};
use gpui::{px, rgb, rgba};
use serde_json::{Value, json};

use crate::json::str_field;
use crate::model::Message;
use crate::settings::controls::{ChildRow, Choice, Row, description};
use crate::settings::model::{SettingsModel, change};
use crate::settings::window::Ui;

/// The tray icon tiles (SG10): the 4× dark images, as React imported them.
static TRAY_ICONS: LazyLock<[(&'static str, Arc<Image>); 3]> = LazyLock::new(|| {
    let png = |bytes: &[u8]| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()));
    [
        (
            "icon",
            png(include_bytes!("../../../assets/tray-icons/icon.png")),
        ),
        (
            "mdl2",
            png(include_bytes!("../../../assets/tray-icons/mdl2.png")),
        ),
        (
            "fluent",
            png(include_bytes!("../../../assets/tray-icons/fluent.png")),
        ),
    ]
});

/// The detection methods (SG12): English title and the "disable" setting
/// each inverted toggle stands for.
pub const DETECTION_METHODS: [(&str, &str); 6] = [
    ("Apple Studio Displays", "disableAppleStudio"),
    ("DDC/CI HL", "disableHighLevel"),
    ("HDR", "disableHDR"),
    ("WMIC", "disableWMIC"),
    ("WMI-Bridge", "disableWMI"),
    ("Win32-DisplayConfig", "disableWin32"),
];

impl SettingsModel {
    /// A display's id in `userSkipReapply` (SG18): `hwid[1]`, such as
    /// `DELA0FF`.
    pub fn skip_reapply_id(monitor: &Value) -> Option<String> {
        monitor
            .get("hwid")
            .and_then(|h| h.get(1))
            .and_then(Value::as_str)
            .map(str::to_owned)
    }

    /// Whether `userSkipReapply` holds this display (SG18).
    pub fn skips_reapply(&self, monitor: &Value) -> bool {
        let Some(id) = Self::skip_reapply_id(monitor) else {
            return false;
        };
        match self.setting("userSkipReapply") {
            Some(Value::Array(list)) => list.iter().any(|v| v.as_str() == Some(id.as_str())),
            _ => false,
        }
    }

    /// `setSkipRestoreMonitor` (SG18): adds or removes the display's
    /// `hwid[1]` and saves the whole array. With the array missing React's
    /// handler did nothing useful (it saved `undefined`, which JSON drops);
    /// nothing is sent here.
    pub fn set_skip_reapply(&mut self, monitor: &Value, skip: bool, now: Instant) -> Vec<Message> {
        let Some(Value::Array(mut list)) = self.setting("userSkipReapply").cloned() else {
            return Vec::new();
        };
        let id = Self::skip_reapply_id(monitor);
        let index = list
            .iter()
            .position(|v| v.as_str().is_some() && v.as_str() == id.as_deref());
        match (index, skip) {
            (Some(i), false) => {
                list.remove(i);
            }
            (None, true) => list.push(id.map_or(Value::Null, Value::String)),
            _ => {}
        }
        self.set_setting("userSkipReapply", Value::Array(list), now)
    }

    /// The legacy DDC/CI toggle (SG14): on is `"legacy"`. Off was always
    /// `"accurate"`, so a method picked on the Debug page (`"auto"`,
    /// `"fast"`) was lost. Fix (checklist SG14): off goes back to the method
    /// from before it was turned on in this window, else `"accurate"` (the
    /// default).
    pub fn set_legacy_ddc(&mut self, on: bool, now: Instant) -> Vec<Message> {
        const BEFORE: &str = "legacyDdcBefore";
        let method = if on {
            let current = self.setting_text("preferredDDCCIMethod");
            if current != "legacy" && !current.is_empty() {
                self.scratch().insert(BEFORE.into(), json!(current));
            }
            "legacy".to_owned()
        } else {
            match self.scratch().remove(BEFORE) {
                Some(Value::String(before)) => before,
                _ => "accurate".to_owned(),
            }
        };
        self.set_setting("preferredDDCCIMethod", json!(method), now)
    }

    /// A tray icon tile clicked (SG10): `window.sendSettings({ icon })`. The
    /// highlight moves when the host sends the settings back, as today.
    pub fn choose_tray_icon(&mut self, icon: &str, now: Instant) -> Vec<Message> {
        self.send_settings(change("icon", json!(icon)), now)
    }

    /// The value a `<select>` shows: the setting, or the first choice when
    /// it is missing (React's select then had no value, so the browser
    /// showed its first option).
    pub fn select_value(&self, key: &str, first: &str) -> String {
        match self.setting(key) {
            None | Some(Value::Null) => first.to_owned(),
            Some(_) => self.setting_text(key),
        }
    }

    /// `T.h(key, link)`: the text before and after `{{1}}`, where the link
    /// goes. A missing string shows its key (SX1).
    pub fn text_around_link(&self, key: &str) -> (String, String) {
        let text = self.t(key);
        let text = if text.is_empty() {
            key.to_owned()
        } else {
            text
        };
        match text.split_once("{{1}}") {
            Some((before, after)) => (before.trim_end().to_owned(), after.trim().to_owned()),
            None => (text, String::new()),
        }
    }
}

/// A select bound to a string setting that shows its first choice while
/// the setting is missing.
fn select_or_first(ui: &mut Ui, key: &str, choices: Vec<Choice>, label: String) -> AnyElement {
    let first = choices.first().map(|c| c.value.clone()).unwrap_or_default();
    let selected = ui.model().select_value(key, &first);
    let setting = key.to_owned();
    ui.select(
        &format!("setting.{key}"),
        choices,
        &selected,
        label,
        move |m, v, now| m.set_setting(&setting, Value::String(v.to_owned()), now),
    )
}

/// Text with a "Learn more" link where `{{1}}` is (SG11, SG12). The link
/// takes its own line: wrapped text here can't hold an inline link.
pub(crate) fn text_with_link(
    ui: &mut Ui,
    id: &str,
    key: &str,
    link_label: String,
    target: &str,
) -> AnyElement {
    let (before, after) = ui.model().text_around_link(key);
    let link = ui.link(id.to_owned(), link_label, target);
    div()
        .flex()
        .flex_col()
        .items_start()
        .when(!before.is_empty(), |d| d.child(description(before)))
        .child(link)
        .when(!after.is_empty(), |d| d.child(description(after)))
        .into_any_element()
}

/// A per-display list's rows (SG18, SD16): the monitor glyph, the display
/// name and a toggle with no text; `GENERIC_NO_COMPATIBLE_DISPLAYS` when
/// there are none.
pub(crate) fn per_display_rows(
    ui: &mut Ui,
    id: &str,
    checked: impl Fn(&SettingsModel, &Value) -> bool,
    on_change: impl Fn(&mut SettingsModel, &Value, bool, Instant) -> Vec<Message> + Clone + 'static,
) -> Vec<AnyElement> {
    let monitors: Vec<Value> = ui.model().monitor_list().into_iter().cloned().collect();
    if monitors.is_empty() {
        let none = ui.t("GENERIC_NO_COMPATIBLE_DISPLAYS");
        return vec![ui.child(ChildRow::new().title(none))];
    }
    let mut rows = Vec::new();
    for monitor in monitors {
        let name = ui.model().monitor_name(&monitor);
        let on = checked(ui.model(), &monitor);
        let key = str_field(&monitor, "key").unwrap_or_default().to_owned();
        let handler = on_change.clone();
        let switch = ui.switch(
            &format!("{id}.{key}"),
            on,
            name.clone(),
            false,
            move |m, value, now| handler(m, &monitor, value, now),
        );
        rows.push(ui.child(ChildRow::new().icon("\u{E7F4}").title(name).input(switch)));
    }
    rows
}

/// The three tray icon tiles (SG10).
fn tray_icons(ui: &mut Ui) -> AnyElement {
    let look = ui.look;
    let accent = ui.model().theme().accent;
    let current = ui.model().setting_str("icon").map(str::to_owned);
    // `.icons-row { margin: -7px -5px -11px }`
    let mut row = div()
        .flex()
        .flex_row()
        .mx(px(-5.0))
        .mt(px(-7.0))
        .mb(px(-11.0));
    for (value, image) in TRAY_ICONS.iter() {
        let active = current.as_deref() == Some(*value);
        let focus = ui.focus_handle(&format!("tray-icon-{value}"));
        let handler = ui.on(move |m, _: &gpui::ClickEvent, now| m.choose_tray_icon(value, now));
        let (bg, border) = match (active, look.windows11) {
            (true, _) => (rgb(accent.dark1), rgb(accent.light2)),
            (false, true) => (rgba(0x8181_8145), look.button_border),
            (false, false) => (rgb(accent.dark2), rgb(accent.dark1)),
        };
        // `filter: saturate(0)` greys the whole tile, not only the image
        let (bg, border): (Hsla, Hsla) = if active {
            (bg.into(), border.into())
        } else {
            (Hsla::from(bg).grayscale(), Hsla::from(border).grayscale())
        };
        let tile = div()
            .id(SharedString::from(format!("tray-icon-{value}")))
            // Fix (checklist SW48): the tiles are reached with Tab and taken
            // with Enter or Space
            .track_focus(&focus)
            .tab_index(0)
            .role(Role::RadioButton)
            .aria_label(SharedString::from(*value))
            .aria_selected(active)
            .m(px(5.0))
            .p(px(1.0))
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(look.focus))
            .rounded(px(if look.windows11 { 6.0 } else { 0.0 }))
            .cursor(CursorStyle::PointingHand)
            .on_click(handler)
            .child(
                div()
                    .p(px(10.0))
                    .border_2()
                    .border_color(border)
                    .bg(bg)
                    .when(look.windows11, |d| d.rounded(px(4.0)))
                    .child(img(image.clone()).size(px(32.0)).grayscale(!active)),
            );
        row = row.child(tile);
    }
    row.into_any_element()
}

pub fn render(ui: &mut Ui) -> Vec<AnyElement> {
    let mut rows = Vec::new();

    // SG2
    let title = ui.t("SETTINGS_GENERAL_STARTUP");
    let toggle = ui.toggle("openAtLogin", title.clone(), false);
    rows.push(ui.row(Row::new("general.openAtLogin").title(title).input(toggle)));

    // SG3
    let title = ui.t("SETTINGS_GENERAL_BRIGHTNESS_STARTUP_TITLE");
    let toggle = ui.toggle("brightnessAtStartup", title.clone(), false);
    let row = Row::new("general.brightnessAtStartup")
        .title(title)
        .description(ui.t("SETTINGS_GENERAL_BRIGHTNESS_STARTUP_DESC"))
        .input(toggle);
    rows.push(ui.row(row));

    // SG4
    let title = ui.t("SETTINGS_GENERAL_DISABLE_ON_LOCK_SCREEN_TITLE");
    let toggle = ui.toggle("disableOnLockScreen", title.clone(), false);
    let row = Row::new("general.disableOnLockScreen")
        .title(title)
        .description(ui.t("SETTINGS_GENERAL_DISABLE_ON_LOCK_SCREEN_DESC"))
        .input(toggle);
    rows.push(ui.row(row));

    // SG5, SG6: "system", then the languages `localization-updated` lists
    // (one per file in `src/localization`)
    let title = ui.t("SETTINGS_GENERAL_LANGUAGE_TITLE");
    let mut choices = vec![Choice::new(
        "system",
        ui.t("SETTINGS_GENERAL_LANGUAGE_SYSTEM"),
    )];
    choices.extend(
        ui.model()
            .languages()
            .iter()
            .map(|(id, name)| Choice::new(id.clone(), name.clone())),
    );
    let select = select_or_first(ui, "language", choices, title.clone());
    rows.push(ui.row(Row::new("general.language").title(title).input(select)));

    // SG7
    let title = ui.t("SETTINGS_GENERAL_THEME_TITLE");
    let choices = vec![
        Choice::new("default", ui.t("SETTINGS_GENERAL_THEME_SYSTEM")),
        Choice::new("dark", ui.t("SETTINGS_GENERAL_THEME_DARK")),
        Choice::new("light", ui.t("SETTINGS_GENERAL_THEME_LIGHT")),
    ];
    let select = select_or_first(ui, "theme", choices, title.clone());
    rows.push(ui.row(Row::new("general.theme").title(title).input(select)));

    // SG8: the style names aren't translated (SX2)
    let title = ui.t("SETTINGS_GENERAL_WINDOWS_UI_STYLE_TITLE");
    let choices = vec![
        Choice::new("system", ui.t("SETTINGS_GENERAL_THEME_SYSTEM")),
        Choice::new("win10", "Windows 10"),
        Choice::new("win11", "Windows 11"),
    ];
    let select = select_or_first(ui, "windowsStyle", choices, title.clone());
    rows.push(ui.row(Row::new("general.windowsStyle").title(title).input(select)));

    // SG9: one card or the other, by the style the window is drawn in
    // (`win10only`, `win11only`). The Mica card shows on Windows 11 before
    // 22H2 too: the setting also drives the panel's backdrop.
    let (title, desc) = if ui.look.windows11 {
        ("SETTINGS_GENERAL_MICA_TITLE", "SETTINGS_GENERAL_MICA_DESC")
    } else {
        (
            "SETTINGS_GENERAL_ACRYLIC_TITLE",
            "SETTINGS_GENERAL_ACRYLIC_DESC",
        )
    };
    let title = ui.t(title);
    let toggle = ui.toggle("useAcrylic", title.clone(), false);
    let row = Row::new("general.useAcrylic")
        .title(title)
        .description(ui.t(desc))
        .input(toggle);
    rows.push(ui.row(row));

    // SG10
    let icons = tray_icons(ui);
    let row = Row::new("general.icon")
        .title(ui.t("SETTINGS_GENERAL_TRAY_ICON_TITLE"))
        .input(icons);
    rows.push(ui.row(row));

    // SG11
    let title = ui.t("SETTINGS_GENERAL_ANALYTICS_TITLE");
    let toggle = ui.toggle("analytics", title.clone(), false);
    let learn_more = ui.t("SETTINGS_GENERAL_ANALYTICS_LINK");
    let desc = text_with_link(
        ui,
        "general.analytics.link",
        "SETTINGS_GENERAL_ANALYTICS_DESC",
        learn_more,
        "privacy-policy",
    );
    let row = Row::new("general.analytics")
        .title(title)
        .description_element(desc)
        .input(toggle);
    rows.push(ui.row(row));

    // SG1
    let general = ui.section(Some(ui.t("SETTINGS_GENERAL_TITLE")), rows);
    let mut rows = Vec::new();

    // SG12: inverted toggles with English titles (SX2)
    let mut children = Vec::new();
    for (name, key) in DETECTION_METHODS {
        let toggle = ui.toggle(key, name, true);
        children.push(ui.child(ChildRow::new().title(name).input(toggle)));
    }
    let learn_more = ui.t("SETTINGS_GENERAL_ANALYTICS_LINK");
    let desc = text_with_link(
        ui,
        "general.detection.link",
        "SETTINGS_GENERAL_DIS_MONITOR_FEATURES_DESC",
        learn_more,
        "troubleshooting-features",
    );
    let row = Row::new("general.detection")
        .title(ui.t("SETTINGS_GENERAL_DIS_MONITOR_FEATURES_TITLE"))
        .description_element(desc)
        .expandable()
        .children(children);
    rows.push(ui.row(row));

    // SG14, SG15 (the host's flush and refresh)
    let title = ui.t("SETTINGS_GENERAL_LEGACY_DDC_TITLE");
    let legacy = ui.model().setting_str("preferredDDCCIMethod") == Some("legacy");
    let toggle = ui.switch(
        "general.legacyDDC",
        legacy,
        title.clone(),
        true,
        |m, on, now| m.set_legacy_ddc(on, now),
    );
    let row = Row::new("general.legacyDDC")
        .title(title)
        .description(ui.t("SETTINGS_GENERAL_LEGACY_DDC_DESC"))
        .input(toggle);
    rows.push(ui.row(row));

    // SG16
    let title = ui.t("SETTINGS_GENERAL_OVERLAY_TITLE");
    let modes = [
        ("disabled", "SETTINGS_GENERAL_DIS_OVERLAY"),
        ("safe", "SETTINGS_GENERAL_ON_OVERLAY"),
        ("aggressive", "SETTINGS_GENERAL_FORCE_OVERLAY"),
    ];
    let choices = modes
        .iter()
        .map(|(value, key)| Choice::new(*value, ui.t(&format!("{key}_TITLE"))))
        .collect();
    let select = select_or_first(ui, "defaultOverlayType", choices, title.clone());
    // The names in bold, each over its description in italics: wrapped text
    // here has one style, so a name can't share a line with its text
    let mut explained = div().flex().flex_col().italic().gap(px(4.0)).my(px(14.0));
    for (_, key) in modes {
        let name = format!("{}:", ui.t(&format!("{key}_TITLE")));
        explained = explained.child(
            div()
                .child(div().font_weight(FontWeight::BOLD).child(name))
                .child(description(ui.t(&format!("{key}_DESC")))),
        );
    }
    let child = ui.child(ChildRow::new().content(explained));
    let row = Row::new("general.overlay")
        .title(title)
        .description(ui.t("SETTINGS_GENERAL_OVERLAY_DESC"))
        .input(select)
        .expandable()
        .child(child);
    rows.push(ui.row(row));

    // SG17
    let title = ui.t("SETTINGS_GENERAL_AUTOBRIGHT_TITLE");
    let toggle = ui.toggle("disableAutoApply", title.clone(), true);
    let row = Row::new("general.autoApply")
        .title(title)
        .description(ui.t("SETTINGS_GENERAL_AUTOBRIGHT_DESC"))
        .input(toggle);
    rows.push(ui.row(row));

    // SG18
    let children = per_display_rows(
        ui,
        "general.skipReapply",
        |m, monitor| m.skips_reapply(monitor),
        |m, monitor, on, now| m.set_skip_reapply(monitor, on, now),
    );
    let row = Row::new("general.skipReapply")
        .title(ui.t("SETTINGS_GENERAL_SKIP_APPLY_TITLE"))
        .description(ui.t("SETTINGS_GENERAL_SKIP_APPLY_DESC"))
        .expandable()
        .children(children);
    rows.push(ui.row(row));

    // SG19: no default, so it shows On; Debug has it uninverted (SD18)
    let title = ui.t("SETTINGS_GENERAL_SKIP_THEME_CHANGES_TITLE");
    let toggle = ui.toggle("disableThemeChanges", title.clone(), true);
    let row = Row::new("general.themeChanges")
        .title(title)
        .description(ui.t("SETTINGS_GENERAL_SKIP_THEME_CHANGES_DESC"))
        .input(toggle);
    rows.push(ui.row(row));

    // SG20
    let title = ui.t("SETTINGS_GENERAL_SKIP_POWER_EVENTS_TITLE");
    let toggle = ui.toggle("disablePowerNotifications", title.clone(), true);
    let row = Row::new("general.powerEvents")
        .title(title)
        .description(ui.t("SETTINGS_GENERAL_SKIP_POWER_EVENTS_DESC"))
        .input(toggle);
    rows.push(ui.row(row));

    // SG21: the button has the title as its label
    let title = ui.t("SETTINGS_GENERAL_REPORT_TITLE");
    let button = ui.button("general.report", title.clone(), false, |m, _| {
        m.send("save-report", Value::Null)
    });
    let row = Row::new("general.report")
        .title(title)
        .description(ui.t("SETTINGS_GENERAL_REPORT_DESC"))
        .input(button);
    rows.push(ui.row(row));

    // SG22: at once, with no question (kept as today)
    let label = ui.t("SETTINGS_GENERAL_RESET_BUTTON");
    let button = ui.button("general.reset", label, false, |m, _| {
        m.send("reset-settings", Value::Null)
    });
    let row = Row::new("general.reset")
        .title(ui.t("SETTINGS_GENERAL_RESET_TITLE"))
        .description(ui.t("SETTINGS_GENERAL_RESET_DESC"))
        .input(button);
    rows.push(ui.row(row));

    let troubleshooting = ui.section(Some(ui.t("SETTINGS_GENERAL_TROUBLESHOOTING")), rows);
    vec![general, troubleshooting]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::model::AppInfo;
    use std::time::Duration;

    /// The settings a fresh install starts with (`fixtures/settings-load.json`).
    fn defaults() -> Value {
        let path = format!(
            "{}/../../fixtures/settings-load.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let file: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        serde_json::from_str(file["cases"][0]["output"].as_str().unwrap()).unwrap()
    }

    fn display(hwid: &str) -> Value {
        json!({ "key": hwid, "id": hwid, "name": hwid, "hwid": ["\\\\?\\DISPLAY", hwid, "uid"] })
    }

    #[test]
    fn skip_reapply_adds_and_removes_the_internal_name() {
        let mut m = SettingsModel::new(AppInfo::default(), defaults(), Value::Null);
        let dell = display("DELA0FF");
        let t0 = Instant::now();
        assert!(!m.skips_reapply(&dell));
        let sent = m.set_skip_reapply(&dell, true, t0);
        assert_eq!(
            sent[0].data["newSettings"],
            json!({ "userSkipReapply": ["DELA0FF"] })
        );
        assert!(m.skips_reapply(&dell));
        // Ticking it again changes nothing
        let later = t0 + Duration::from_secs(1);
        m.set_skip_reapply(&dell, true, later);
        assert_eq!(m.setting("userSkipReapply"), Some(&json!(["DELA0FF"])));
        m.set_skip_reapply(&dell, false, later);
        let sent = m.flush(later);
        assert_eq!(sent[0].data["newSettings"]["userSkipReapply"], json!([]));
    }

    #[test]
    fn skip_reapply_without_the_array_sends_nothing() {
        let mut m = SettingsModel::new(AppInfo::default(), json!({}), Value::Null);
        assert!(
            m.set_skip_reapply(&display("X"), true, Instant::now())
                .is_empty()
        );
    }

    #[test]
    fn legacy_ddc_off_goes_back_to_the_method_before() {
        // Fix (checklist SG14): "fast" was replaced with "accurate"
        let mut settings = defaults();
        settings["preferredDDCCIMethod"] = json!("fast");
        let mut m = SettingsModel::new(AppInfo::default(), settings, Value::Null);
        let t0 = Instant::now();
        let on = m.set_legacy_ddc(true, t0);
        assert_eq!(
            on[0].data["newSettings"],
            json!({ "preferredDDCCIMethod": "legacy" })
        );
        m.set_legacy_ddc(false, t0 + Duration::from_millis(100));
        let off = m.flush(t0 + Duration::from_secs(1));
        assert_eq!(
            off[0].data["newSettings"],
            json!({ "preferredDDCCIMethod": "fast" })
        );
        // Already on when the window opened: off is the default
        let mut settings = defaults();
        settings["preferredDDCCIMethod"] = json!("legacy");
        let mut m = SettingsModel::new(AppInfo::default(), settings, Value::Null);
        let off = m.set_legacy_ddc(false, t0);
        assert_eq!(
            off[0].data["newSettings"],
            json!({ "preferredDDCCIMethod": "accurate" })
        );
    }

    #[test]
    fn tray_icon_waits_for_the_echo() {
        // SG10
        let mut m = SettingsModel::new(AppInfo::default(), defaults(), Value::Null);
        let sent = m.choose_tray_icon("fluent", Instant::now());
        assert_eq!(sent[0].data["newSettings"], json!({ "icon": "fluent" }));
        assert_eq!(m.setting_str("icon"), Some("icon"));
    }

    #[test]
    fn selects_show_the_first_choice_while_missing() {
        let m = SettingsModel::new(AppInfo::default(), json!({ "language": "de" }), Value::Null);
        assert_eq!(m.select_value("language", "system"), "de");
        assert_eq!(m.select_value("defaultOverlayType", "disabled"), "disabled");
        let m = SettingsModel::new(AppInfo::default(), defaults(), Value::Null);
        assert_eq!(m.select_value("defaultOverlayType", "disabled"), "safe");
        assert_eq!(m.select_value("windowsStyle", "system"), "system");
    }

    #[test]
    fn links_go_where_the_placeholder_is() {
        let mut m = SettingsModel::new(AppInfo::default(), json!({}), Value::Null);
        let (before, after) = m.text_around_link("SETTINGS_GENERAL_ANALYTICS_DESC");
        assert_eq!(
            before,
            "Send usage data to help improve Twinkle Tray. No personal info is sent."
        );
        assert_eq!(after, "");
        m.host_event(
            "localization-updated",
            &json!({ "desired": { "K": "a {{1}} b" }, "default": {} }),
            Instant::now(),
        );
        assert_eq!(m.text_around_link("K"), ("a".to_owned(), "b".to_owned()));
        assert_eq!(m.text_around_link("MISSING").0, "MISSING");
    }

    #[test]
    fn detection_toggles_are_inverted() {
        // SG12: on screen "On" means the method is not disabled
        let mut m = SettingsModel::new(AppInfo::default(), defaults(), Value::Null);
        for (_, key) in DETECTION_METHODS {
            assert!(!m.setting_bool(key), "{key}");
        }
        m.set_toggle("disableWMI", true, Instant::now());
        assert!(m.setting_bool("disableWMI"));
    }
}
