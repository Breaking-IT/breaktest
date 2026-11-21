//! How long a run takes to get going: from the launch of the process to the first byte it
//! puts on the wire (the request itself, or the TLS hello that precedes it).

use std::sync::OnceLock;
use std::time::{Duration, Instant};

static LAUNCH: OnceLock<Instant> = OnceLock::new();
static FIRST_BYTE: OnceLock<Instant> = OnceLock::new();
static PHASES: OnceLock<std::sync::Mutex<Vec<(&'static str, Duration)>>> = OnceLock::new();

/// Call first thing in `main`.
pub fn launched() {
    LAUNCH.get_or_init(Instant::now);
}

/// Notes that a start-up phase just finished.
pub fn phase(name: &'static str) {
    if let Some(launch) = LAUNCH.get() {
        PHASES
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .push((name, launch.elapsed()));
    }
}

/// Call whenever bytes go out; only the first call counts.
#[inline]
pub fn byte_sent() {
    if FIRST_BYTE.get().is_none() {
        FIRST_BYTE.get_or_init(Instant::now);
    }
}

/// Launch to first byte sent, when both are known.
pub fn time_to_first_byte() -> Option<Duration> {
    Some(FIRST_BYTE.get()?.saturating_duration_since(*LAUNCH.get()?))
}

/// The phases noted so far, each with the time since launch at which it finished.
pub fn phases() -> Vec<(&'static str, Duration)> {
    PHASES
        .get()
        .map(|p| p.lock().unwrap().clone())
        .unwrap_or_default()
}
