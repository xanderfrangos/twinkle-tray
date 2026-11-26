//! Reading and writing ramps through GDI, and the per-display state.

use super::curve::{self, GammaState, RAMP_LEN, SET_ATTEMPTS};
use super::normalize_display_name;
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use windows::Win32::Graphics::Gdi::{CreateDCW, DeleteDC, HDC};
use windows::Win32::UI::ColorSystem::{GetDeviceGammaRamp, SetDeviceGammaRamp};
use windows::core::{HSTRING, PCWSTR, w};

/// Per display (normalized name): the ramp before dimming, and the level.
/// One lock also keeps two threads from writing a ramp at once.
static STATES: Mutex<Option<HashMap<String, GammaState>>> = Mutex::new(None);

/// A display DC, deleted when dropped.
struct DisplayDc(HDC);

impl DisplayDc {
    fn open(display_name: &str) -> Option<Self> {
        let normalized = normalize_display_name(display_name);
        if normalized.is_empty() {
            return None;
        }
        let device = HSTRING::from(normalized);
        // SAFETY: both strings live for the call; no DEVMODE.
        let dc = unsafe { CreateDCW(w!("DISPLAY"), &device, PCWSTR::null(), None) };
        (!dc.is_invalid()).then_some(Self(dc))
    }

    fn read_ramp(&self) -> Option<Vec<u16>> {
        let mut ramp = vec![0u16; RAMP_LEN];
        // SAFETY: the buffer holds the 3 x 256 WORDs the call writes.
        unsafe { GetDeviceGammaRamp(self.0, ramp.as_mut_ptr().cast()) }
            .as_bool()
            .then_some(ramp)
    }

    fn set_ramp(&self, ramp: &[u16]) -> bool {
        debug_assert_eq!(ramp.len(), RAMP_LEN);
        // SAFETY: the buffer holds the 3 x 256 WORDs the call reads.
        unsafe { SetDeviceGammaRamp(self.0, ramp.as_ptr().cast()) }.as_bool()
    }
}

impl Drop for DisplayDc {
    fn drop(&mut self) {
        // SAFETY: the DC came from CreateDCW and is deleted once.
        let _ = unsafe { DeleteDC(self.0) };
    }
}

pub fn read_ramp_by_name(display_name: &str) -> Option<Vec<u16>> {
    DisplayDc::open(display_name)?.read_ramp()
}

/// `syncState`: brings the stored state in line with the display's ramp.
fn sync(
    states: &mut HashMap<String, GammaState>,
    display_name: &str,
    dc: &DisplayDc,
) -> Option<GammaState> {
    let current = dc.read_ramp()?;
    let key = normalize_display_name(display_name).to_owned();
    let state = curve::sync_state(states.get(&key), &current);
    states.insert(key, state.clone());
    Some(state)
}

pub fn get_brightness(display_name: &str) -> i32 {
    let mut guard = STATES.lock().unwrap_or_else(PoisonError::into_inner);
    let states = guard.get_or_insert_with(HashMap::new);
    let Some(dc) = DisplayDc::open(display_name) else {
        return -1;
    };
    sync(states, display_name, &dc).map_or(-1, |s| s.brightness)
}

pub fn set_brightness(display_name: &str, requested: i32) -> bool {
    let mut guard = STATES.lock().unwrap_or_else(PoisonError::into_inner);
    let states = guard.get_or_insert_with(HashMap::new);
    let Some(state) = DisplayDc::open(display_name).and_then(|dc| sync(states, display_name, &dc))
    else {
        return false;
    };

    let ramp = curve::build_brightness_ramp(&state.base_ramp, requested);
    let mut ok = false;
    for attempt in 0..SET_ATTEMPTS {
        // A fresh DC per attempt, as in the C++
        if let Some(dc) = DisplayDc::open(display_name) {
            ok = dc.set_ramp(&ramp)
                && dc
                    .read_ramp()
                    .is_some_and(|applied| curve::ramps_match(&ramp, &applied));
        }
        if ok {
            break;
        }
        if attempt + 1 < SET_ATTEMPTS {
            std::thread::sleep(std::time::Duration::from_millis(
                20 * u64::from(attempt + 1),
            ));
        }
    }
    if ok && let Some(stored) = states.get_mut(normalize_display_name(display_name)) {
        stored.brightness = requested;
    }
    ok
}
