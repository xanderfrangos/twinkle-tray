//! Time-of-day adjustments, the background update that runs them, and the
//! coordinates for sun-based times. Port of `src/electron.js` lines 5780–5795
//! and 5938–6189. The schedule maths is `tt_core::schedule` and the sun
//! times `tt_core::suncalc`.

use crate::app::App;
use crate::rt::{self, Timeout};
use log::{error, info};
use serde_json::Value;
use std::collections::HashSet;
use tt_core::schedule::{self, Blend};
use tt_core::suncalc;
use tt_jsval::{Js, obj};

const DAY_MS: f64 = 86_400_000.0;

/// The time-of-day part of `electron.js`'s module-level variables.
/// (`lastTimeEvent` is `State::last_time_event`, which settings and
/// start-up also reset.)
#[derive(Default)]
pub struct TimeOfDayState {
    /// `restartBackgroundUpdateThrottle`.
    pub restart_background_update_throttle: Option<Timeout>,
    /// `backgroundInterval`.
    pub background_interval: Option<Timeout>,
    /// `lastCoordCheck`: the last coordinates and when they were fetched.
    pub last_coord_check: Option<(Js, f64)>,
}

/// The value `lastTimeEvent` starts with: `{ hour, minute, day }` of the
/// app's start. It isn't `false`, so before the first background update
/// sees a new event (or something resets it), the current event isn't
/// applied: `checkTimeAtStartup` is the setting for that.
///
/// Port: the day is filled in on first use, from the clock then, because
/// the state is created without one.
pub fn initial_last_time_event() -> Js {
    obj([("day", Js::Undefined)])
}

/// Days since 1970-01-01 to the day of the month (`Date.getDate()`), by
/// Howard Hinnant's `civil_from_days`.
fn day_of_month(days: i64) -> u32 {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    (doy - (153 * mp + 2) / 5 + 1) as u32
}

impl App {
    /// The local time zone's offset at `epoch_ms`, in minutes east of UTC.
    ///
    /// Port: JavaScript's `Date` knows the time zone; the core asks the
    /// platform, and uses UTC on a host without it.
    pub fn utc_offset_minutes(&self, epoch_ms: f64) -> i64 {
        self.automation_platform()
            .map_or(0, |p| p.utc_offset_minutes(epoch_ms))
    }

    /// `new Date()` as `(getHours() * 60 + getMinutes(), getDate())`.
    pub fn local_minutes_and_date(&self) -> (f64, f64) {
        let now = self.wall_now();
        let local = now + (self.utc_offset_minutes(now) * 60_000) as f64;
        let days = (local / DAY_MS).floor();
        let minutes = ((local - days * DAY_MS) / 60_000.0).floor();
        (minutes, f64::from(day_of_month(days as i64)))
    }

    /// `getSunCalcTime(timeName, offsetMinutes)`: today's sun time by name,
    /// moved by the offset, as local `"H:M"`. An unknown name gives
    /// `"NaN:NaN"`.
    pub fn get_sun_calc_time(&self, time_name: &Value, offset_minutes: &Value) -> String {
        let settings = self.settings();
        let times = suncalc::get_times(
            self.wall_now(),
            settings.get("adjustmentTimeLatitude").to_number(),
            settings.get("adjustmentTimeLongitude").to_number(),
        );
        // Default parameters: a missing name is solar noon
        let name = match time_name {
            Value::Null => "solarNoon".to_owned(),
            other => tt_settings::js::to_js_string(other),
        };
        let time = times.get(&name).flatten();
        // `parseInt(offsetMinutes) || 0`
        let offset = tt_settings::js::parse_int(offset_minutes);
        let offset = if offset.is_nan() { 0 } else { offset as i64 };
        let utc_offset = time.map_or(0, |t| self.utc_offset_minutes(t + offset as f64 * 60_000.0));
        suncalc::format_sun_time(time, utc_offset, offset)
    }

    /// `getSunCalcTimes()`: every sun time today as local `"H:M"`.
    ///
    /// Nothing in `electron.js` calls it (the settings window computes its
    /// own); kept for the outside interfaces.
    pub fn get_sun_calc_times(&self) -> Js {
        let settings = self.settings();
        let times = suncalc::get_times(
            self.wall_now(),
            settings.get("adjustmentTimeLatitude").to_number(),
            settings.get("adjustmentTimeLongitude").to_number(),
        );
        let out = Js::obj();
        for (name, time) in times.iter() {
            let utc_offset = time.map_or(0, |t| self.utc_offset_minutes(t));
            out.put(name, suncalc::format_sun_time(time, utc_offset, 0));
        }
        out
    }

    /// `settings.adjustmentTimes` as the schedule reads it, and each
    /// event's time in minutes, up to the first that throws. `None` where
    /// `for...of` over it throws.
    fn adjustment_event_times(&self) -> Option<(Vec<Js>, Vec<f64>)> {
        let events = self.settings().get("adjustmentTimes");
        if !events.is_array() {
            error!("Error getting adjustment times! adjustmentTimes is not iterable");
            return None;
        }
        let items = events.items();
        let values: Vec<Value> = items
            .iter()
            .map(|e| e.to_json().unwrap_or(Value::Null))
            .collect();
        let times = schedule::event_times(&values, &mut |name, offset| {
            self.get_sun_calc_time(name, offset)
        });
        Some((items, times))
    }

    /// A copy of a schedule event, as `getCurrentAdjustmentEvent` returns it:
    /// its own `monitors` object and its time in minutes as `value`.
    fn adjustment_event_copy(event: &Js, minutes: f64) -> Js {
        let copy = event.shallow_copy();
        copy.put("monitors", event.get("monitors").shallow_copy());
        copy.put("value", minutes);
        copy
    }

    /// `getCurrentAdjustmentEvent()`: the latest event at or before now.
    pub fn get_current_adjustment_event(&self) -> Option<Js> {
        let (events, times) = self.adjustment_event_times()?;
        let (now, _) = self.local_minutes_and_date();
        let picked = schedule::current_event(&times, now)?;
        Some(Self::adjustment_event_copy(
            &events[picked.index],
            picked.minutes,
        ))
    }

    /// `getNextAdjustmentEvent()`: the event after the current one, or the
    /// day's first.
    pub fn get_next_adjustment_event(&self) -> Option<Js> {
        let (events, times) = self.adjustment_event_times()?;
        let (now, _) = self.local_minutes_and_date();
        let picked = schedule::next_event(&times, now)?;
        Some(Self::adjustment_event_copy(
            &events[picked.index],
            picked.minutes,
        ))
    }

    /// `getCurrentAdjustmentEventLERP()`: the level between the current and
    /// next events, by how far between them now is.
    pub fn get_current_adjustment_event_lerp(&self) -> Option<Blend> {
        let (events, times) = self.adjustment_event_times()?;
        let (now, _) = self.local_minutes_and_date();
        let values: Vec<Value> = events
            .iter()
            .map(|e| e.to_json().unwrap_or(Value::Null))
            .collect();
        let individual = self
            .settings()
            .get("adjustmentTimeIndividualDisplays")
            .truthy();
        schedule::blend(&values, &times, now, individual)
    }

    /// `applyCurrentAdjustmentEvent(force, instant)`: if applicable, apply
    /// the current time-of-day adjustment. Returns the event applied.
    pub fn apply_current_adjustment_event(&self, force: bool, instant: bool) -> Option<Js> {
        let paused = self.st().automation.temp_settings.pause_time_adjustments;
        let profile_brightness = self
            .st()
            .automation
            .profiles
            .current_profile
            .get("setBrightness")
            .truthy();
        if paused || profile_brightness {
            return None;
        }
        let settings = self.settings();
        let adjustment_times = settings.get("adjustmentTimes");
        if adjustment_times.is_nullish() {
            // `.length` of nothing throws
            error!("Error applying current Time of Day Adjustment");
            return None;
        }
        if adjustment_times.get("length").strict_eq(&Js::Num(0.0))
            || self.st().automation.idle.user_idle_dimmed
        {
            return None;
        }

        let (_, today) = self.local_minutes_and_date();

        // Reset when the selected schedule can have changed. Animated
        // schedules still run once per background tick, but do not need to
        // clear this cache.
        {
            let mut s = self.st();
            let new_day = match &s.last_time_event {
                Some(last) => {
                    if last.get("day").is_undefined() {
                        last.put("day", today);
                    }
                    !last.get("day").loose_eq(&Js::Num(today))
                }
                None => false,
            };
            if force || new_day {
                info!("New day (or forced)... resetting lastTimeEvent");
                s.last_time_event = None;
            }
        }

        // Find most recent event
        let found_event = self.get_current_adjustment_event()?;
        let is_new_schedule_event = match &self.st().last_time_event {
            None => true,
            Some(last) => last.get("value").to_number() < found_event.get("value").to_number(),
        };
        let animate = settings.get("adjustmentTimeAnimate").truthy();
        if !(is_new_schedule_event || animate) {
            return None;
        }

        if animate {
            // If LERPing, override foundEvent with interpolated value
            match self.get_current_adjustment_event_lerp() {
                Some(Blend::Linked(level)) => found_event.put("brightness", level),
                Some(Blend::PerDisplay(monitors)) => {
                    found_event.put("monitors", Js::from_json(&Value::Object(monitors)))
                }
                None => {}
            }
        }

        info!(
            "Adjusting brightness automatically {}",
            found_event.stringify()
        );
        let last = found_event.shallow_copy();
        last.put("day", today);
        self.st().last_time_event = Some(last);

        if animate {
            let now = self.now();
            let request_id = format!("{now}-{}", rt::next_id());
            let read_started_at = now;
            let event = found_event.clone();
            self.spawn(move |app| async move {
                match app
                    .read_known_brightness_job(request_id, true, Js::Bool(false))
                    .await
                {
                    Ok((known_brightness, _)) => {
                        app.apply_known_brightness(&known_brightness, read_started_at);
                        let readable: HashSet<String> =
                            known_brightness.keys().into_iter().collect();
                        app.apply_adjustment(&event, instant, Some(&readable));
                    }
                    Err(e) => {
                        info!("Couldn't read known brightness for animated adjustment. {e}")
                    }
                }
            });
        } else {
            let refresh = self.refresh_monitors(false, false, false, false, false, None);
            let event = found_event.clone();
            let app = self.rc();
            rt::spawn(async move {
                refresh.await;
                app.apply_adjustment(&event, instant, None);
            });
        }
        Some(found_event)
    }

    /// `applyCurrentAdjustmentEvent`'s `applyAdjustment(readableMonitorIds)`.
    fn apply_adjustment(
        &self,
        event: &Js,
        instant: bool,
        readable_monitor_ids: Option<&HashSet<String>>,
    ) {
        let settings = self.settings();
        let level = event.get("brightness").to_number();
        let event_monitors = event.get("monitors");
        let event_monitors = if event_monitors.truthy() {
            event_monitors
        } else {
            Js::obj()
        };
        if settings.get("adjustmentTimeAnimate").truthy() {
            self.apply_animated_brightness(level, &event_monitors, readable_monitor_ids);
        } else if instant
            || settings
                .get("adjustmentTimeSpeed")
                .strict_eq(&Js::from("instant"))
        {
            self.transitionless_brightness(level, &event_monitors);
        } else {
            self.transition_brightness(level, event_monitors, 1.0);
        }
    }

    /// `restartBackgroundUpdate()`: run the background update 3 s from now
    /// (later calls push it back), then every minute (8 s in dev).
    pub fn restart_background_update(&self) {
        let pending = self
            .st()
            .automation
            .time_of_day
            .restart_background_update_throttle
            .take();
        match pending {
            None => {
                let timer = self.set_timeout(3000.0, |app| {
                    let old = {
                        let mut s = app.st();
                        s.automation.time_of_day.restart_background_update_throttle = None;
                        s.automation.time_of_day.background_interval.take()
                    };
                    if let Some(interval) = old {
                        interval.clear();
                    }
                    let period = if app.opts.is_dev { 8000.0 } else { 60000.0 };
                    let interval =
                        app.set_interval(period, |app| app.handle_background_update(false));
                    app.st().automation.time_of_day.background_interval = Some(interval);
                    app.handle_background_update(false);
                });
                self.st()
                    .automation
                    .time_of_day
                    .restart_background_update_throttle = Some(timer);
            }
            Some(timer) => {
                timer.clear();
                self.restart_background_update();
            }
        }
    }

    /// `handleBackgroundUpdate(force)`: the minute tick: the wallpaper, the
    /// time-of-day adjustment, and (unless forced) the update check.
    pub fn handle_background_update(&self, force: bool) {
        info!("Event: handleBackgroundUpdate");

        // Wallpaper updates
        if let Some(p) = self.automation_platform() {
            p.send_mica_wallpaper();
        }

        // Time of Day Adjustments
        let has_times = self
            .settings()
            .get("adjustmentTimes")
            .get("length")
            .to_number()
            > 0.0;
        if has_times && !self.st().automation.idle.user_idle_dimmed {
            self.apply_current_adjustment_event(force, false);
        }

        // Ignore when forced update, since it should just be about fixing brightness.
        if !force && let Some(p) = self.events_platform() {
            p.check_for_updates(false);
        }
        // Port: the JavaScript ran `global.gc()` a second later; Rust has no
        // collector to nudge.
    }

    /// `getUserCoordinates()`: the location from the app's geolocation
    /// service, at most once every 10 s. `None` where the JavaScript
    /// resolved `undefined`.
    pub async fn get_user_coordinates(&self) -> Option<Js> {
        let cached = self.st().automation.time_of_day.last_coord_check.clone();
        let (value, ts) =
            cached.unwrap_or_else(|| (obj([("lat", 0.into()), ("long", 0.into())]), 0.0));
        if self.now() - 10000.0 < ts {
            return Some(value);
        }
        let response = match self.automation_platform() {
            Some(p) if p.is_appx() => return None,
            Some(p) => {
                info!("Getting geolocation...");
                p.fetch_geolocation()
            }
            None => {
                info!("Getting geolocation...");
                Box::pin(async { Err("Not available".to_owned()) })
            }
        };
        match response.await {
            Ok(response) if response.status == 200 => match (response.lat, response.long) {
                (Some(lat), Some(long)) => {
                    let coordinates = obj([("lat", lat.into()), ("long", long.into())]);
                    info!("Coordinates: {}", coordinates.stringify());
                    self.st().automation.time_of_day.last_coord_check =
                        Some((coordinates.clone(), self.now()));
                    Some(coordinates)
                }
                _ => {
                    error!("Couldn't get coordinates.");
                    None
                }
            },
            Ok(_) => None,
            Err(e) => {
                error!("{e}");
                None
            }
        }
    }

    /// `getAndApplyUserCoordinates()` (the `get-coordinates` message): save
    /// the location for sun-based times.
    pub async fn get_and_apply_user_coordinates(&self) {
        // `coordinates.long` of undefined throws, so nothing is written
        let Some(coordinates) = self.get_user_coordinates().await else {
            error!("Couldn't apply coordinates.");
            return;
        };
        self.write_settings(
            &obj([
                ("adjustmentTimeLongitude", coordinates.get("long")),
                ("adjustmentTimeLatitude", coordinates.get("lat")),
            ]),
            true,
            true,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::day_of_month;

    #[test]
    fn days_become_days_of_the_month() {
        assert_eq!(day_of_month(0), 1); // 1970-01-01
        assert_eq!(day_of_month(19_675), 14); // 2023-11-14
        assert_eq!(day_of_month(19_782), 29); // 2024-02-29
        assert_eq!(day_of_month(-1), 31); // 1969-12-31
    }
}
