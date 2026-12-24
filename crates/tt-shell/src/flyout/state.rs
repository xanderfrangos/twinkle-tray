//! The flyout's show and hide rules (plan section 7.3, "Show" and "Hide"),
//! with no windows: [`Machine`] says what to do and the flyout does it.
//!
//! Every slide gets a generation number. A slide that another one replaced
//! still reports its end, and its number tells it apart.

/// Where the flyout is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Phase {
    /// Cloaked and hidden.
    Hidden,
    /// Sliding in (or waiting for GPUI's first frame before it does).
    Showing,
    Shown,
    /// Sliding out.
    Hiding,
}

/// How long after a hide ends a toggle may not open the flyout again, so the
/// tray click that dismissed it does not bring it back.
pub const REOPEN_GUARD_MS: u64 = 300;

/// What the flyout must do next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Place the window, wait for a frame, uncloak and slide in from beyond
    /// the window's edge. The slide's number.
    Open(u64),
    /// Slide in from wherever the card is now (a show during the hide).
    Reverse(u64),
    /// Slide out from wherever the card is now.
    Close(u64),
}

/// What a slide's end means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// The card is in place.
    Shown,
    /// The card is out: cloak and hide the window.
    Hidden,
}

#[derive(Clone, Debug)]
pub struct Machine {
    phase: Phase,
    generation: u64,
    /// When the last hide ended, in the caller's milliseconds.
    hidden_at: Option<u64>,
}

impl Default for Machine {
    fn default() -> Self {
        Machine {
            phase: Phase::Hidden,
            generation: 0,
            hidden_at: None,
        }
    }
}

impl Machine {
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// The current slide's number.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn next(&mut self, phase: Phase) -> u64 {
        self.phase = phase;
        self.generation += 1;
        self.generation
    }

    /// An explicit show: opens when hidden, turns a hide around, and does
    /// nothing when showing or shown. Not held back by the reopen guard.
    pub fn show(&mut self) -> Option<Step> {
        match self.phase {
            Phase::Hidden => Some(Step::Open(self.next(Phase::Showing))),
            Phase::Hiding => Some(Step::Reverse(self.next(Phase::Showing))),
            Phase::Showing | Phase::Shown => None,
        }
    }

    /// Starts the slide out, also in the middle of the slide in.
    pub fn hide(&mut self) -> Option<Step> {
        match self.phase {
            Phase::Showing | Phase::Shown => Some(Step::Close(self.next(Phase::Hiding))),
            Phase::Hidden | Phase::Hiding => None,
        }
    }

    /// A tray click or hotkey: open when hidden (unless a hide ended under
    /// 300 ms ago), close when showing or shown, nothing while hiding.
    pub fn toggle(&mut self, now_ms: u64) -> Option<Step> {
        match self.phase {
            Phase::Hidden => {
                let guarded = self
                    .hidden_at
                    .is_some_and(|at| now_ms.saturating_sub(at) < REOPEN_GUARD_MS);
                if guarded { None } else { self.show() }
            }
            Phase::Showing | Phase::Shown => self.hide(),
            Phase::Hiding => None,
        }
    }

    /// Slide `generation` ended. `None` for a slide that was replaced.
    pub fn slide_ended(&mut self, generation: u64, now_ms: u64) -> Option<Ended> {
        if generation != self.generation {
            return None;
        }
        match self.phase {
            Phase::Showing => {
                self.phase = Phase::Shown;
                Some(Ended::Shown)
            }
            Phase::Hiding => {
                self.phase = Phase::Hidden;
                self.hidden_at = Some(now_ms);
                Some(Ended::Hidden)
            }
            Phase::Hidden | Phase::Shown => None,
        }
    }

    /// Back to hidden at once, with no slide (the window was taken away).
    pub fn reset(&mut self) {
        self.phase = Phase::Hidden;
        self.generation += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_and_close() {
        let mut m = Machine::default();
        assert_eq!(m.show(), Some(Step::Open(1)));
        assert_eq!(m.phase(), Phase::Showing);
        assert_eq!(m.show(), None);
        assert_eq!(m.slide_ended(1, 0), Some(Ended::Shown));
        assert_eq!(m.phase(), Phase::Shown);
        assert_eq!(m.hide(), Some(Step::Close(2)));
        assert_eq!(m.hide(), None);
        assert_eq!(m.slide_ended(2, 100), Some(Ended::Hidden));
        assert_eq!(m.phase(), Phase::Hidden);
        assert_eq!(m.hide(), None);
    }

    #[test]
    fn hide_interrupts_the_slide_in() {
        let mut m = Machine::default();
        m.show();
        assert_eq!(m.hide(), Some(Step::Close(2)));
        // The interrupted slide's end is ignored
        assert_eq!(m.slide_ended(1, 10), None);
        assert_eq!(m.phase(), Phase::Hiding);
        assert_eq!(m.slide_ended(2, 20), Some(Ended::Hidden));
    }

    #[test]
    fn show_turns_a_hide_around() {
        let mut m = Machine::default();
        m.show();
        m.slide_ended(1, 0);
        m.hide();
        assert_eq!(m.show(), Some(Step::Reverse(3)));
        assert_eq!(m.slide_ended(2, 5), None);
        assert_eq!(m.slide_ended(3, 9), Some(Ended::Shown));
    }

    #[test]
    fn toggles() {
        let mut m = Machine::default();
        assert_eq!(m.toggle(0), Some(Step::Open(1)));
        // While showing: close
        assert_eq!(m.toggle(50), Some(Step::Close(2)));
        // While hiding: nothing
        assert_eq!(m.toggle(60), None);
        assert_eq!(m.slide_ended(2, 250), Some(Ended::Hidden));
        // The reopen guard, measured from the end of the hide
        assert_eq!(m.toggle(260), None);
        assert_eq!(m.toggle(549), None);
        assert_eq!(m.toggle(550), Some(Step::Open(3)));
        m.slide_ended(3, 800);
        assert_eq!(m.toggle(900), Some(Step::Close(4)));
    }

    #[test]
    fn explicit_show_ignores_the_guard() {
        let mut m = Machine::default();
        m.show();
        m.hide();
        m.slide_ended(2, 1000);
        assert_eq!(m.toggle(1010), None);
        assert_eq!(m.show(), Some(Step::Open(3)));
    }

    #[test]
    fn late_and_stale_ends() {
        let mut m = Machine::default();
        assert_eq!(m.slide_ended(0, 0), None);
        m.show();
        m.slide_ended(1, 0);
        // A second report of the same slide changes nothing
        assert_eq!(m.slide_ended(1, 0), None);
        m.reset();
        assert_eq!(m.phase(), Phase::Hidden);
        assert_eq!(m.slide_ended(1, 0), None);
        assert_eq!(m.show(), Some(Step::Open(3)));
    }
}
