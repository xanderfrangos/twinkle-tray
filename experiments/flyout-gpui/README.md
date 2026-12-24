# GPUI flyout test

The panel drawn by GPUI 0.3.0 instead of WebView2, inside the acrylic card from
experiments 1 and 4. The displays are made up; no monitor is touched.

    cargo run --release
    cargo run --release -- --test shots

The first command opens the flyout and adds a tray icon. Esc or a click elsewhere
hides it, the tray icon or Ctrl+Alt+Shift+F11 brings it back, right-click quits.
The second is the scripted run. `THEME=dark` or `THEME=light` overrides the theme.

`vendor/gpui_renderer_d3d11` is the published crate plus `gpui.patch`, which lets
the app put GPUI's drawing in the card instead of straight on the window.

GPUI 0.3.0 needs Rust 1.100. `.cargo/config.toml` makes 1.98.1 accept it.

## Results (24 December 2026, one PC, main display at 239 Hz, HDR, 100% scaling)

| | GPUI | WebView2 (experiment 5) |
|---|---|---|
| Ready to show | about 0.2 s (0.47 s on the first run) | 5.5 s |
| Private memory | 61 MB in one process | 96 MB in six WebView2 processes, plus the host |

Passed in the scripted run: slide, drag (also off the slider), wheel, arrow and
Home keys, linked levels, 15 show/hide cycles, and no redraws while idle. Windows'
accessibility tree lists the sliders and buttons, and can set a slider.

Not tested: Windows 10, other scaling, a real screen reader, touch, typing a level
into the number, and losing the graphics device.

GPUI clips children to a rectangle, so the bar at the bottom needs rounded corners
of its own.
