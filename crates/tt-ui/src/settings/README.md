# The settings window

`SettingsWindow` (in `window.rs`) is the frame: title bar, sidebar, the
scrolling page. Each page is one file in `pages/`. What the app must do to
open it, and which messages go where, is in the docs of `mod.rs`.

## Where things live

| File | What |
| --- | --- |
| `model.rs` | `SettingsModel`: everything the window knows, no GPUI. Host events, setting reads, sending. |
| `look.rs` | `Look`: the colours and sizes for Windows 11 / 10, light / dark, and the gpui-component theme. |
| `window.rs` | `SettingsWindow` and `Ui`, the handle a page draws with. |
| `controls/mod.rs` | `Row`, `ChildRow`, sections, buttons, links, toggles, selects, text and number boxes, time fields, sliders, Markdown. |
| `controls/hotkey.rs` | The hotkey recorder. |
| `controls/reorder.rs` | The reorderable list. |
| `pages/<page>.rs` | One page: its `render`, its model functions and its tests. |

## Porting a page

Work in your page's file only. The page has
`pub fn render(ui: &mut Ui) -> Vec<AnyElement>`, returning its sections.

**Reading settings.** `ui.model()` is the `SettingsModel`. Use
`setting(key)`, `setting_bool`, `setting_str`, `setting_text`,
`setting_number`, `setting_or(key, default)` or `per_display(setting, key)`
(`rawSettings[setting][key]`). Monitors: `monitor_list()`,
`adjustable_monitors()`, `sorted_adjustable_monitors()`, `monitor_name(m)`.

**Changing settings.** Controls take a closure
`|model: &mut SettingsModel, value, now| -> Vec<Message>`. Inside it, call:

- `set_setting(key, value, now)`: `setSetting`. Shows the change at once,
  turns `"on"`/`"off"` into booleans, sends through the 500 ms throttle.
- `send_settings(map, now)`: `sendSettings` with several keys (use
  `change(key, value)` for one). Call `apply_local` first so the page shows it.
- `send_settings_immediate(map)`: `sendSettingsImmediate` (`sendUpdate:
  false`).
- `send_settings_debounced(map, now)`: `sendSettingsThrottle`, the 2 s wait
  the Time page uses. Whatever is still waiting is sent when the window
  closes.
- `send(channel, data)`: any other message. `open_url(name)` for links.

Return the messages the model gives back; the window sends them and
schedules the throttle. Put any logic longer than a line in an
`impl SettingsModel { … }` block in your page's file, so it can be tested
without a window (see `pages/monitors.rs`, `pages/time.rs`).

**Drawing.** Every row is a `Row` passed to `ui.row(...)`:

```rust
let title = ui.t("SETTINGS_GENERAL_BRIGHTNESS_STARTUP_TITLE");
let toggle = ui.toggle("brightnessAtStartup", title.clone(), false);
let row = Row::new("general.brightnessAtStartup")
    .title(title)
    .description(ui.t("SETTINGS_GENERAL_BRIGHTNESS_STARTUP_DESC"))
    .input(toggle);
rows.push(ui.row(row));
```

`.expandable()` makes the card fold (`expandable="true"`); its children are
`ChildRow`s drawn with `ui.child(...)`. Group rows with
`ui.section(Some(title), rows)`. Controls: `toggle`, `switch`, `select`,
`select_setting`, `text_input`, `number_input`, `time_field`, `slider`,
`button`, `link`, `markdown`, `hotkey_field`, `reorder_list`. Each needs an
id that is unique in the window and stays the same between frames (use the
setting key, plus the display or item id).

Text that can wrap goes through `ui.paragraph(text)` or `description(text)`
(`crate::text::paragraph`, which handles right-to-left text). Don't write
`div().child(long_text)`.

**View state** (what a box holds while typing, a picked tab) goes in a
struct of your page: `ui.page_state::<MyState>()` gives a `&mut` to one
kept for the window's life. `#[derive(Default)]` it.

**Things to do on close**: `model.add_close_hook(fn)`; the hook runs before
the waiting settings are sent.

**Checklist rows.** Name the row id (`// SG3`) where it drives the code. Keep
today's behaviour, bugs included, unless the row is on the fix list; then
write `// Fix (checklist XX): …`.

## Testing

Unit tests go in your page's file (`#[cfg(test)] mod tests`), against the
model. `cargo run -p tt-ui --example settings -- win11-dark <page-id>`
opens the window on your page; with no arguments every style and page is
captured into `target/tt-ui-shots/settings`.
