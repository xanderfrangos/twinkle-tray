//! Updates (checklist SU1 to SU10): the version, the update state (Store
//! link, available with changelog and download, downloading with progress,
//! up to date), then outside the Store build the automatic-check toggle and
//! the update channel.
//!
//! SU3 (the check when the window opens) is the model's start-up; SU6 is
//! kept as today (the host decides when "up to date" shows); SU10's links go
//! through `open-url` ([`Ui::markdown`]).

use gpui::prelude::*;
use gpui::{AnyElement, FontWeight, div, px, relative};
use serde_json::Value;

use crate::model::Message;
use crate::settings::controls::{Choice, Row};
use crate::settings::model::{SettingsModel, message};
use crate::settings::window::Ui;

impl SettingsModel {
    /// "Download & Install" (SU5): `get-update` with `window.latestVersion`,
    /// then `clear-update` with its version.
    pub fn download_update(&mut self) -> Vec<Message> {
        let raw = self.update().raw.clone();
        let version = raw.get("version").cloned().unwrap_or(Value::Null);
        self.set_downloading_update(true);
        vec![message("get-update", raw), message("clear-update", version)]
    }

    /// The update channel the select shows (SU9): `branch`, or the first
    /// choice (`master`) while missing.
    pub fn update_branch(&self) -> String {
        match self.setting("branch") {
            None | Some(Value::Null) => "master".to_owned(),
            Some(_) => self.setting_text("branch"),
        }
    }
}

pub fn render(ui: &mut Ui) -> Vec<AnyElement> {
    let look = ui.look;
    let app = ui.model().app().clone();
    // SU1: React drew the version in bold inside the sentence
    let version = app.version_with_build();
    let mut items = vec![ui.paragraph_joined(ui.t_args("SETTINGS_UPDATES_VERSION", &[&version]))];

    let update = ui.model().update().clone();
    if app.store {
        // SU2
        let label = ui.t("SETTINGS_UPDATES_MS_STORE");
        items.push(ui.link("updates.store", label, "ms-store"));
    } else if let Some(latest) = update.latest.clone().filter(|l| *l != app.version_label()) {
        // SU4
        items.push(
            div()
                .my(px(14.0))
                .font_weight(FontWeight::BOLD)
                .text_color(look.accent)
                .child(format!("{} ({latest})", ui.t("SETTINGS_UPDATES_AVAILABLE")))
                .into_any_element(),
        );
        let changelog = ui.markdown("updates.changelog", &update.changelog);
        items.push(
            div()
                // `.changelog`: 20 px above, 5 px below, padding 10 20 20,
                // lines above and below
                .mt(px(20.0))
                .mb(px(5.0))
                .pt(px(10.0))
                .px(px(20.0))
                .pb(px(20.0))
                .border_t_1()
                .border_b_1()
                .border_color(look.text_mid)
                .child(
                    // `<h3>`: 18.72 px bold, its margins
                    div()
                        .my(px(18.72))
                        .text_size(px(18.72))
                        .line_height(px(26.2))
                        .font_weight(FontWeight::BOLD)
                        .child(latest.clone()),
                )
                // The markdown's 16 px text at `line-height: 1.4`
                .child(
                    div()
                        .text_size(px(16.0))
                        .line_height(relative(1.4))
                        .child(changelog),
                )
                .into_any_element(),
        );
        if ui.model().downloading_update() {
            // SU5
            let progress = ui.model().update_progress().clamp(0.0, 100.0) as f32 / 100.0;
            items.push(
                div()
                    .font_weight(FontWeight::BOLD)
                    .child(ui.t("SETTINGS_UPDATES_DOWNLOADING"))
                    .into_any_element(),
            );
            items.push(
                div()
                    .mt(px(10.0))
                    .w_full()
                    .max_w(px(320.0))
                    .h(px(5.0))
                    .bg(look.control_border)
                    .child(div().h_full().w(relative(progress)).bg(look.accent))
                    .into_any_element(),
            );
        } else {
            let label = ui.t_args("SETTINGS_UPDATES_DOWNLOAD", &[&latest]);
            let button = ui.button("updates.download", label, false, |m, _| m.download_update());
            // SU4: a red E783 when the last attempt failed. React put it
            // inside the button; here it sits just before it
            items.push(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .when(update.error, |d| {
                        d.child(
                            div()
                                .font_family(look.icon_font)
                                .text_color(gpui::rgb(0xff0000))
                                .child("\u{E783}"),
                        )
                    })
                    .child(button)
                    .into_any_element(),
            );
        }
    } else if update.latest.is_some() {
        // SU6
        items.push(ui.paragraph(ui.t("SETTINGS_UPDATES_NONE_AVAILABLE")));
        items.push(ui.markdown("updates.changelog", &update.changelog));
    }
    let mut sections = vec![ui.section(Some(ui.t("SETTINGS_UPDATES_TITLE")), items)];

    if !app.store {
        // SU8
        let title = ui.t("SETTINGS_UPDATES_AUTOMATIC_TITLE");
        let toggle = ui.toggle("checkForUpdates", title.clone(), false);
        let row = Row::new("updates.automatic")
            .title(title)
            .description(ui.t("SETTINGS_UPDATES_AUTOMATIC_DESC"))
            .input(toggle);
        let mut rows = vec![ui.row(row)];

        // SU9: the host clears `dismissedUpdate` and checks again
        let title = ui.t("SETTINGS_UPDATES_CHANNEL");
        let choices = vec![
            Choice::new("master", ui.t("SETTINGS_UPDATES_BRANCH_STABLE")),
            Choice::new("beta", ui.t("SETTINGS_UPDATES_BRANCH_BETA")),
        ];
        let branch = ui.model().update_branch();
        let select = ui.select(
            "updates.branch",
            choices,
            &branch,
            title.clone(),
            |m, v, now| m.set_setting("branch", Value::String(v.to_owned()), now),
        );
        rows.push(ui.row(Row::new("updates.branch").title(title).input(select)));
        sections.push(ui.section(None, rows));
    }
    sections
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::model::AppInfo;
    use serde_json::json;
    use std::time::Instant;

    #[test]
    fn download_then_a_failed_download() {
        let mut m = SettingsModel::new(AppInfo::default(), json!({}), Value::Null);
        let latest = json!({ "version": "v9.0.0", "changelog": "- x", "downloading": false });
        m.host_event("latest-version", &latest, Instant::now());
        let sent = m.download_update();
        assert_eq!(sent[0].channel, "get-update");
        assert_eq!(sent[0].data, latest);
        assert_eq!(sent[1].data, json!("v9.0.0"));
        assert!(m.downloading_update());
        // SU7
        m.host_event("latest-version", &latest, Instant::now());
        assert!(!m.downloading_update());
    }

    #[test]
    fn the_channel_shows_stable_while_missing() {
        // SU9
        let mut m = SettingsModel::new(AppInfo::default(), json!({}), Value::Null);
        assert_eq!(m.update_branch(), "master");
        let sent = m.set_setting("branch", json!("beta"), Instant::now());
        assert_eq!(sent[0].data["newSettings"], json!({ "branch": "beta" }));
        assert_eq!(m.update_branch(), "beta");
    }

    #[test]
    fn an_error_brings_the_button_back() {
        // SU4, SU7
        let mut m = SettingsModel::new(AppInfo::default(), json!({}), Value::Null);
        let latest = json!({ "version": "v9.0.0", "changelog": "", "error": false });
        m.host_event("latest-version", &latest, Instant::now());
        m.download_update();
        let failed = json!({ "version": "v9.0.0", "changelog": "", "error": true });
        m.host_event("latest-version", &failed, Instant::now());
        assert!(!m.downloading_update());
        assert!(m.update().error);
    }

    #[test]
    fn the_store_build_ignores_updates() {
        let app = AppInfo {
            store: true,
            ..AppInfo::default()
        };
        let mut m = SettingsModel::new(app, json!({}), Value::Null);
        m.host_event(
            "latest-version",
            &json!({ "version": "v9" }),
            Instant::now(),
        );
        assert_eq!(m.update().latest, None);
        assert!(
            !m.startup_messages()
                .iter()
                .any(|msg| msg.channel == "check-for-updates")
        );
    }
}
