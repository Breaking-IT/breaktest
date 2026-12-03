//! How many of the engine's log lines a run hands to the window.
//!
//! Each line is a message to the webview, and a flow that fails at once on every iteration, or
//! logs in a tight loop, can write tens of thousands a second: the window stops responding
//! long before the engine slows down. So at most `PER_SECOND` lines a second go to the window;
//! the rest are counted and said once that second is over. The run's saved log keeps every
//! line.

use std::time::{Duration, Instant};

pub const PER_SECOND: u32 = 500;
const WINDOW: Duration = Duration::from_secs(1);

pub struct LogLimit {
    since: Instant,
    shown: u32,
    skipped: u64,
}

impl LogLimit {
    pub fn new(now: Instant) -> Self {
        Self {
            since: now,
            shown: 0,
            skipped: 0,
        }
    }

    /// A line came at `now`: the note on the lines skipped in the second before, when that
    /// second is over, and whether to show this line.
    pub fn line(&mut self, now: Instant) -> (Option<String>, bool) {
        let mut note = None;
        if now.duration_since(self.since) >= WINDOW {
            note = self.note(now);
            self.since = now;
            self.shown = 0;
        }
        if self.shown < PER_SECOND {
            self.shown += 1;
            (note, true)
        } else {
            self.skipped += 1;
            (note, false)
        }
    }

    /// The engine's output ended: the note on the lines skipped last, if any.
    pub fn end(&mut self) -> Option<String> {
        self.note(Instant::now())
    }

    fn note(&mut self, now: Instant) -> Option<String> {
        let skipped = std::mem::take(&mut self.skipped);
        (skipped > 0).then(|| {
            format!(
                "[warning] Studio left out {skipped} engine log {} from {:.0} s to stay responsive (at most {PER_SECOND} a second); the run's saved log has every line",
                if skipped == 1 { "line" } else { "lines" },
                now.duration_since(self.since).as_secs_f64().max(1.0),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flood_is_cut_to_the_limit_and_counted() {
        let start = Instant::now();
        let mut limit = LogLimit::new(start);
        let mut shown = 0;
        for i in 0..10_000u64 {
            let (note, show) = limit.line(start + Duration::from_micros(i * 50));
            assert!(note.is_none());
            shown += show as u32;
        }
        assert_eq!(shown, PER_SECOND);
        // The next second starts with the note on the one before.
        let (note, show) = limit.line(start + Duration::from_millis(1001));
        let note = note.expect("a note");
        assert!(note.contains("left out 9500 engine log lines"), "{note}");
        assert!(show);
        assert!(limit.end().is_none());
    }

    #[test]
    fn a_quiet_run_shows_every_line_and_says_nothing() {
        let start = Instant::now();
        let mut limit = LogLimit::new(start);
        for i in 0..2_000u64 {
            let (note, show) = limit.line(start + Duration::from_millis(i * 10));
            assert!(note.is_none() && show);
        }
        assert!(limit.end().is_none());
    }

    #[test]
    fn lines_left_out_at_the_end_are_said_at_the_end() {
        let start = Instant::now();
        let mut limit = LogLimit::new(start);
        for _ in 0..PER_SECOND + 3 {
            limit.line(start);
        }
        let note = limit.end().expect("a note");
        assert!(note.contains("left out 3 engine log lines"), "{note}");
    }
}
