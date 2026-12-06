//! Manual control of load schedules and validation steps.
//!
//! In a paused validation, a flow holds at its next step boundary: the start of a `vu.transaction`, a
//! `vu.sleep`, or the next message its Playwright client sends to the browser. Nothing is
//! cancelled: what was sent before completes, and its results are recorded. The time a flow
//! held is no part of the transactions open around it, and the browser glue's clock stands
//! still meanwhile, so the client's own timers do not run out during a pause.

use std::time::{Duration, Instant};
use tokio::sync::watch;

/// A run's pause switch, shared by the thread that reads the control lines and the workers.
pub struct Pause {
    state: watch::Sender<Clock>,
}

#[derive(Clone, Copy, Default)]
struct Clock {
    since: Option<Instant>,
    total: Duration,
}

impl Default for Pause {
    fn default() -> Self {
        Self {
            state: watch::Sender::new(Clock::default()),
        }
    }
}

impl Pause {
    pub fn new() -> Pause {
        Pause::default()
    }

    /// Pauses or resumes; true when that changed anything.
    pub fn set(&self, paused: bool) -> bool {
        self.state.send_if_modified(|clock| {
            match (paused, clock.since) {
                (true, None) => clock.since = Some(Instant::now()),
                (false, Some(since)) => {
                    clock.total += since.elapsed();
                    clock.since = None;
                }
                _ => return false,
            }
            true
        })
    }

    pub fn is_paused(&self) -> bool {
        self.state.borrow().since.is_some()
    }

    /// Resolves once the run is not paused.
    pub(crate) async fn resumed(&self) {
        let mut state = self.state.subscribe();
        let _ = state.wait_for(|clock| clock.since.is_none()).await;
    }

    /// How long the run has been paused so far, the current pause included.
    pub(crate) fn paused_for(&self) -> Duration {
        let clock = self.state.borrow();
        clock.total + clock.since.map_or(Duration::ZERO, |since| since.elapsed())
    }

    /// An instant on the workload timeline, which stands still throughout a pause.
    pub(crate) fn schedule_now(&self) -> Instant {
        let clock = self.state.borrow();
        clock.since.unwrap_or_else(Instant::now) - clock.total
    }

    pub(crate) async fn wait_until(&self, deadline: tokio::time::Instant) {
        loop {
            let clock = *self.state.borrow();
            if clock.since.is_some() {
                self.resumed().await;
            } else {
                // A pause can only move the wall deadline later. Recheck on waking
                // so running timers need no subscription to pause notifications.
                let wall_deadline = deadline + clock.total;
                if wall_deadline <= tokio::time::Instant::now() {
                    return;
                }
                tokio::time::sleep_until(wall_deadline).await;
            }
        }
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
