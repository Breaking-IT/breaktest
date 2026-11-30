//! Pausing a validation by hand (`bt validate --control`: a `pause` and a `resume` line).
//!
//! While paused, a flow holds at its next step boundary: the start of a `vu.transaction`, a
//! `vu.sleep`, or the next message its Playwright client sends to the browser. Nothing is
//! cancelled: what was sent before completes, and its results are recorded. The time a flow
//! held is no part of the transactions open around it, and the browser glue's clock stands
//! still meanwhile, so the client's own timers do not run out during a pause.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// A run's pause switch, shared by the thread that reads the control lines and the workers.
pub struct Pause {
    state: tokio::sync::watch::Sender<bool>,
    /// Since when it is paused, and how long earlier pauses took together.
    clock: Mutex<(Option<Instant>, Duration)>,
}

impl Default for Pause {
    fn default() -> Self {
        Pause {
            state: tokio::sync::watch::Sender::new(false),
            clock: Mutex::new((None, Duration::ZERO)),
        }
    }
}

impl Pause {
    pub fn new() -> Pause {
        Pause::default()
    }

    /// Pauses or resumes; true when that changed anything.
    pub fn set(&self, paused: bool) -> bool {
        let mut clock = self.clock.lock().unwrap();
        let changed = self.state.send_if_modified(|state| {
            let changed = *state != paused;
            *state = paused;
            changed
        });
        if changed {
            match (paused, clock.0.take()) {
                (true, _) => clock.0 = Some(Instant::now()),
                (false, Some(since)) => clock.1 += since.elapsed(),
                (false, None) => {}
            }
        }
        changed
    }

    pub fn is_paused(&self) -> bool {
        *self.state.borrow()
    }

    /// Resolves once the run is not paused.
    pub(crate) async fn resumed(&self) {
        let mut state = self.state.subscribe();
        let _ = state.wait_for(|paused| !*paused).await;
    }

    /// How long the run has been paused so far, the current pause included.
    pub(crate) fn paused_for(&self) -> Duration {
        let clock = self.clock.lock().unwrap();
        clock.1 + clock.0.map_or(Duration::ZERO, |since| since.elapsed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pauses_add_up_and_only_changes_count() {
        let pause = Pause::new();
        assert!(!pause.is_paused());
        assert!(!pause.set(false));
        assert!(pause.set(true));
        assert!(!pause.set(true));
        std::thread::sleep(Duration::from_millis(20));
        assert!(pause.paused_for() >= Duration::from_millis(20));
        assert!(pause.set(false));
        let first = pause.paused_for();
        std::thread::sleep(Duration::from_millis(10));
        assert_eq!(
            pause.paused_for(),
            first,
            "the clock stands still only while paused"
        );
    }

    #[test]
    fn resumed_waits_for_the_resume() {
        let pause = std::sync::Arc::new(Pause::new());
        pause.set(true);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let other = pause.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            other.set(false);
        });
        let started = Instant::now();
        runtime.block_on(pause.resumed());
        assert!(started.elapsed() >= Duration::from_millis(25));
    }
}
