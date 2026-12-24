//! What a load run tells while it is under way, and to whom.
//!
//! The engine writes events and log lines to its standard output and error, for the process
//! that started it. That process can end first: a Studio that crashed or was closed. The run
//! goes on, so nothing here fails on an output that nobody reads any more. A load run also
//! keeps what it told so far (`journal`), and hands it to whoever connects later
//! (`bt control follow`), followed by everything it tells from then on.
//!
//! The CLI runs one test per process, so the run here is the process's own.
pub mod journal;

use journal::Journal;
use serde_json::Value;
use std::fmt::Arguments;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Messages a follower can be behind before it misses log lines or is let go.
const BACKLOG: usize = 8192;
/// Followers served at once.
const MAX_FOLLOWERS: usize = 8;

#[derive(Default)]
struct Hub {
    journal: Journal,
    followers: Vec<SyncSender<Arc<str>>>,
}

impl Hub {
    fn tell(&mut self, message: impl std::fmt::Display, may_miss: bool) {
        if self.followers.is_empty() {
            return;
        }
        let line: Arc<str> = message.to_string().into();
        self.followers
            .retain(|follower| match follower.try_send(line.clone()) {
                Ok(()) => true,
                Err(TrySendError::Full(_)) => may_miss,
                Err(TrySendError::Disconnected(_)) => false,
            });
    }
}

static HUB: Mutex<Option<Hub>> = Mutex::new(None);
/// The run prints text for people: its events only go to followers.
static HIDDEN: AtomicBool = AtomicBool::new(false);
/// Followers still being sent something.
static SENDING: AtomicUsize = AtomicUsize::new(0);

fn hub() -> std::sync::MutexGuard<'static, Option<Hub>> {
    HUB.lock().unwrap_or_else(|e| e.into_inner())
}

/// Starts keeping what this process's load run tells. Without `print` its events are not
/// written to standard output.
pub fn begin(path: &str, test: &str, name: &str, description: &str, print: bool) {
    let hub_now = Hub::default();
    hub_now.journal.begin(path, test, name, description);
    HIDDEN.store(!print, Ordering::Relaxed);
    *hub() = Some(hub_now);
}

/// Whether what the run tells is kept for followers.
pub fn active() -> bool {
    hub().is_some()
}

/// Tells followers `event`, without printing it.
pub fn publish(event: &Value) {
    if let Some(hub) = hub().as_mut() {
        hub.journal.keep(event);
        hub.tell(event, event["type"] == "diagnostic");
    }
}

/// An event of the run: a line on standard output, and to followers.
pub fn event(event: &Value) {
    publish(event);
    if !HIDDEN.load(Ordering::Relaxed) {
        print(format_args!("{event}\n"));
    }
}

/// A log line of the run: on standard error, and to followers.
pub fn log(line: Arguments<'_>) {
    if let Some(hub) = hub().as_mut() {
        let line = line.to_string();
        hub.journal.line(line.clone());
        // Written out, as `bt control follow` knows these two by how they start.
        hub.tell(
            format_args!(r#"{{"type":"line","line":{}}}"#, Value::from(line)),
            true,
        );
    }
    eprint(format_args!("{line}\n"));
}

/// Writes to standard output, if anyone still reads it.
pub fn print(text: Arguments<'_>) {
    let _ = io::stdout().lock().write_fmt(text);
}

/// Writes to standard error, if anyone still reads it.
pub fn eprint(text: Arguments<'_>) {
    let _ = io::stderr().lock().write_fmt(text);
}

/// What a follower receives: the run so far as JSON, then one JSON message a line.
pub struct Follower {
    pub run: String,
    messages: Receiver<Arc<str>>,
}

impl Iterator for Follower {
    type Item = Arc<str>;
    /// Waits for the next message; `None` once the run ended or this follower lagged behind.
    fn next(&mut self) -> Option<Arc<str>> {
        self.messages.recv().ok()
    }
}

impl Drop for Follower {
    fn drop(&mut self) {
        SENDING.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Follows this process's run from its start.
pub fn follow() -> Result<Follower, String> {
    let mut hub = hub();
    let hub = hub.as_mut().ok_or("the run has no live data to follow")?;
    if SENDING.load(Ordering::Acquire) >= MAX_FOLLOWERS {
        return Err("too many others follow this run".into());
    }
    // Read under the lock: every later message reaches the channel.
    let run = hub.journal.read()?;
    let (sender, messages) = sync_channel(BACKLOG);
    hub.followers.push(sender);
    SENDING.fetch_add(1, Ordering::AcqRel);
    Ok(Follower { run, messages })
}

/// The run is over: tells followers how the process exits, and gives them a moment to receive
/// the last messages.
pub fn finish(code: u8) {
    if let Some(mut hub) = hub().take() {
        hub.tell(format_args!(r#"{{"type":"exit","code":{code}}}"#), false);
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while SENDING.load(Ordering::Acquire) > 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// `println!`, for output whose reader may be gone.
#[macro_export]
macro_rules! println {
    () => { $crate::print(::std::format_args!("\n")) };
    ($($arg:tt)*) => { $crate::print(::std::format_args!("{}\n", ::std::format_args!($($arg)*))) };
}

/// `eprintln!`, for output whose reader may be gone.
#[macro_export]
macro_rules! eprintln {
    ($($arg:tt)*) => { $crate::eprint(::std::format_args!("{}\n", ::std::format_args!($($arg)*))) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// One test, as the run is the process's own.
    #[test]
    fn a_follower_gets_the_run_so_far_and_then_everything_until_it_ends() {
        assert!(follow().is_err());
        event(&json!({"type":"paused"}));
        begin("/p", "Stress", "Night", "", false);
        event(&json!({"type":"runCreated","id":"bt-1"}));
        let mut follower = follow().unwrap();
        let run: Value = serde_json::from_str(&follower.run).unwrap();
        assert_eq!(run["entries"][0]["event"]["id"], "bt-1");
        event(&json!({"type":"stopping"}));
        log(format_args!("late {}", 1));
        let sent = std::thread::spawn(move || {
            let lines: Vec<Value> = follower
                .by_ref()
                .map(|line| serde_json::from_str(&line).unwrap())
                .collect();
            lines
        });
        finish(1);
        assert_eq!(
            sent.join().unwrap(),
            [
                json!({"type":"stopping"}),
                json!({"type":"line","line":"late 1"}),
                json!({"type":"exit","code":1})
            ]
        );
        assert!(!active());

        // One that does not keep up misses log lines, and is let go rather than given a gap.
        begin("/p", "Stress", "Night", "", false);
        let slow = follow().unwrap();
        for n in 0..BACKLOG + 5 {
            log(format_args!("{n}"));
        }
        assert_eq!(hub().as_ref().unwrap().followers.len(), 1);
        event(&json!({"type":"resumed"}));
        assert!(hub().as_ref().unwrap().followers.is_empty());
        assert_eq!(slow.count(), BACKLOG);
        finish(0);
    }
}
