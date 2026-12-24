//! Replacement for the npm module `global-mouse-events`
//! (`node_modules/global-mouse-events`, `global-mouse-events.cc` and
//! `index.js`). Twinkle Tray uses it for two things (`electron.js:837`):
//! scrolling over the tray icon changes brightness, and a click outside the
//! open panel or overlay closes it.
//!
//! [`MouseHook`] installs a `WH_MOUSE_LL` hook on a thread of its own, with
//! its own message loop. Windows calls the hook for every mouse event on the
//! desktop and removes hooks that answer slowly, so the hook only turns the
//! event into a [`MouseEvent`] and hands it to the callback, which must
//! return at once (push it into a channel, say).
//!
//! Coordinates are physical screen pixels: Windows gives a low-level hook
//! per-monitor-aware coordinates whatever the process's DPI awareness.

/// One mouse event, as the npm module reports it.
///
/// Port: the npm module can also report `mousemove`, when a listener asks
/// for it (`enableMouseMove`). Twinkle Tray never does, so moves are
/// dropped inside the hook and there is no `Move` variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseEvent {
    /// `mousewheel`. `delta` is the raw wheel distance, the high word of
    /// `mouseData` (120 per notch, positive away from the user or to the
    /// right); the JavaScript divides it by 120 (`index.js:31`).
    /// `horizontal` is the npm module's `axis`: false for `WM_MOUSEWHEEL`,
    /// true for `WM_MOUSEHWHEEL`. The JavaScript ignores it, so a tilt
    /// wheel over the tray changes brightness too.
    Wheel {
        x: i32,
        y: i32,
        delta: i32,
        horizontal: bool,
    },
    /// `mousedown`. `button` as the npm module numbers them: 1 left,
    /// 2 right, 3 middle, 4 and 5 the side buttons (`index.js:34`).
    Down { x: i32, y: i32, button: u8 },
    /// `mouseup`, with buttons numbered as for [`MouseEvent::Down`].
    Up { x: i32, y: i32, button: u8 },
}

const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_RBUTTONDOWN: u32 = 0x0204;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_MBUTTONDOWN: u32 = 0x0207;
const WM_MBUTTONUP: u32 = 0x0208;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_XBUTTONDOWN: u32 = 0x020B;
const WM_XBUTTONUP: u32 = 0x020C;
const WM_MOUSEHWHEEL: u32 = 0x020E;

/// The event a low-level hook message stands for, from the hook's `wParam`
/// (the message) and its `MSLLHOOKSTRUCT`'s point and `mouseData`. `None`
/// for messages the npm module doesn't report (moves and anything else).
///
/// From `onMainThread` (`global-mouse-events.cc:36`) and the JavaScript
/// callback (`index.js:28`).
///
/// Port: the JavaScript adds the high word of `mouseData` to 3 for any
/// button whose `mouseData` isn't 0. Windows only sets it for the side
/// buttons (1 or 2, giving 4 and 5), so that is the only case kept; a side
/// button with any other value is button 0 (the JavaScript's -1).
pub fn event_from_message(message: u32, x: i32, y: i32, mouse_data: u32) -> Option<MouseEvent> {
    let high_word = (mouse_data >> 16) as u16;
    let side_button = match high_word {
        1 => 4,
        2 => 5,
        _ => 0,
    };
    Some(match message {
        WM_LBUTTONDOWN => MouseEvent::Down { x, y, button: 1 },
        WM_RBUTTONDOWN => MouseEvent::Down { x, y, button: 2 },
        WM_MBUTTONDOWN => MouseEvent::Down { x, y, button: 3 },
        WM_XBUTTONDOWN => MouseEvent::Down {
            x,
            y,
            button: side_button,
        },
        WM_LBUTTONUP => MouseEvent::Up { x, y, button: 1 },
        WM_RBUTTONUP => MouseEvent::Up { x, y, button: 2 },
        WM_MBUTTONUP => MouseEvent::Up { x, y, button: 3 },
        WM_XBUTTONUP => MouseEvent::Up {
            x,
            y,
            button: side_button,
        },
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => MouseEvent::Wheel {
            x,
            y,
            delta: i32::from(high_word as i16),
            horizontal: message == WM_MOUSEHWHEEL,
        },
        _ => return None,
    })
}

#[cfg(windows)]
mod hook;
#[cfg(windows)]
pub use hook::MouseHook;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_are_numbered_as_the_npm_module_numbers_them() {
        assert_eq!(
            event_from_message(WM_LBUTTONDOWN, 10, -20, 0),
            Some(MouseEvent::Down {
                x: 10,
                y: -20,
                button: 1
            })
        );
        assert_eq!(
            event_from_message(WM_RBUTTONUP, 0, 0, 0),
            Some(MouseEvent::Up {
                x: 0,
                y: 0,
                button: 2
            })
        );
        assert_eq!(
            event_from_message(WM_MBUTTONDOWN, 0, 0, 0),
            Some(MouseEvent::Down {
                x: 0,
                y: 0,
                button: 3
            })
        );
        // XBUTTON1 and XBUTTON2 in the high word
        assert_eq!(
            event_from_message(WM_XBUTTONDOWN, 0, 0, 0x0001_0000),
            Some(MouseEvent::Down {
                x: 0,
                y: 0,
                button: 4
            })
        );
        assert_eq!(
            event_from_message(WM_XBUTTONUP, 0, 0, 0x0002_0000),
            Some(MouseEvent::Up {
                x: 0,
                y: 0,
                button: 5
            })
        );
    }

    #[test]
    fn wheel_delta_is_the_signed_high_word() {
        assert_eq!(
            event_from_message(WM_MOUSEWHEEL, 5, 6, 0x0078_0000),
            Some(MouseEvent::Wheel {
                x: 5,
                y: 6,
                delta: 120,
                horizontal: false
            })
        );
        // -120: 0xFF88 in the high word
        assert_eq!(
            event_from_message(WM_MOUSEWHEEL, 5, 6, 0xFF88_0000),
            Some(MouseEvent::Wheel {
                x: 5,
                y: 6,
                delta: -120,
                horizontal: false
            })
        );
        // A precision touchpad's small step
        assert_eq!(
            event_from_message(WM_MOUSEHWHEEL, 0, 0, 0xFFF6_0000),
            Some(MouseEvent::Wheel {
                x: 0,
                y: 0,
                delta: -10,
                horizontal: true
            })
        );
    }

    #[test]
    fn moves_and_other_messages_are_not_reported() {
        assert_eq!(event_from_message(0x0200, 0, 0, 0), None); // WM_MOUSEMOVE
        assert_eq!(event_from_message(0x0203, 0, 0, 0), None); // WM_LBUTTONDBLCLK
        assert_eq!(event_from_message(0, 0, 0, 0), None);
    }
}
