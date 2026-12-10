//! What the script engines of one run share across worker threads: the `shared` map, the
//! file appender, the time-limit watchdog and the compiled code. Made only when the plan has
//! a script.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

pub struct Runtime {
    /// Monotonic origin used to encode lock-free watchdog deadlines as nanoseconds.
    origin: Instant,
    /// Where `files.*` paths start: the plan's folder.
    pub dir: PathBuf,
    /// Longest one script call may run.
    pub timeout: Duration,
    pub(super) stop: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// `shared.get` / `shared.set`: one map for every user of the run.
    pub(super) shared: Mutex<HashMap<String, String>>,
    pub(super) flow_csv: Mutex<HashMap<String, super::flow::CsvData>>,
    /// CSV warnings already printed, so a file reports each problem once per run.
    pub(super) csv_warned: Mutex<std::collections::HashSet<String>>,
    appender: OnceLock<Mutex<mpsc::Sender<Append>>>,
    watched: Arc<Mutex<Vec<Weak<Watch>>>>,
    watchdog: OnceLock<()>,
    /// V8's code cache per script (the built-in objects first), made by the first engine and
    /// used by the others, so each script is parsed and compiled once per run.
    pub(super) code: OnceLock<Vec<Option<Box<[u8]>>>>,
    /// Where browser flows connect, when the run has one: only then do the engines load the
    /// browser glue, the Playwright client and their natives.
    pub browser: Option<Arc<crate::browser::Config>>,
    /// `vu.testStartedAt`: when the run started (before its setup flows), in epoch
    /// milliseconds; one value for every user, read once per engine. 0 until the run sets it.
    pub test_started_ms: std::sync::atomic::AtomicU64,
}

impl Runtime {
    pub fn new(dir: impl Into<PathBuf>, timeout: Duration) -> Arc<Runtime> {
        Self::create(dir, timeout, None, None)
    }

    pub fn for_run(
        dir: impl Into<PathBuf>,
        stop: Arc<std::sync::atomic::AtomicBool>,
        browser: Option<Arc<crate::browser::Config>>,
    ) -> Arc<Runtime> {
        Self::create(dir, Duration::from_secs(5), Some(stop), browser)
    }

    fn create(
        dir: impl Into<PathBuf>,
        timeout: Duration,
        stop: Option<Arc<std::sync::atomic::AtomicBool>>,
        browser: Option<Arc<crate::browser::Config>>,
    ) -> Arc<Runtime> {
        Arc::new(Runtime {
            origin: Instant::now(),
            dir: dir.into(),
            timeout,
            stop,
            shared: Mutex::default(),
            flow_csv: Mutex::default(),
            csv_warned: Mutex::default(),
            appender: OnceLock::new(),
            watched: Arc::default(),
            watchdog: OnceLock::new(),
            code: OnceLock::new(),
            browser,
            test_started_ms: Default::default(),
        })
    }

    pub(super) fn path(&self, relative: &str) -> PathBuf {
        let path = Path::new(relative);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.dir.join(path)
        }
    }

    /// Queues `text` to be added to the end of `path`, on the appender thread.
    pub(super) fn append(&self, path: PathBuf, text: String) {
        let sender = self.appender.get_or_init(|| Mutex::new(spawn_appender()));
        let _ = sender.lock().unwrap().send(Append::Text(path, text));
    }

    /// Waits until every append queued so far is written.
    pub(super) fn flush(&self) {
        if let Some(sender) = self.appender.get() {
            let (done, wait) = mpsc::sync_channel(1);
            if sender.lock().unwrap().send(Append::Flush(done)).is_ok() {
                let _ = wait.recv();
            }
        }
    }

    /// Puts an isolate under the time limit; one thread for the run checks every watch.
    pub(super) fn watch(&self, handle: v8::IsolateHandle) -> Arc<Watch> {
        let watch = Arc::new(Watch {
            origin: self.origin,
            handle,
            deadline_ns: AtomicU64::new(0),
            fired: AtomicBool::new(false),
        });
        self.watched.lock().unwrap().push(Arc::downgrade(&watch));
        self.watchdog.get_or_init(|| {
            let cancel = self.stop.clone();
            let watched = Arc::downgrade(&self.watched);
            let tick =
                (self.timeout / 20).clamp(Duration::from_millis(1), Duration::from_millis(50));
            std::thread::Builder::new()
                .name("bt-script-watchdog".into())
                .spawn(move || {
                    while let Some(watched) = watched.upgrade() {
                        let now = Instant::now();
                        watched
                            .lock()
                            .unwrap()
                            .retain(|watch| match watch.upgrade() {
                                Some(watch) => {
                                    watch.check(
                                        now,
                                        cancel.as_ref().is_some_and(|stop| {
                                            stop.load(std::sync::atomic::Ordering::Relaxed)
                                        }),
                                    );
                                    true
                                }
                                None => false,
                            });
                        drop(watched);
                        std::thread::sleep(tick);
                    }
                })
                .expect("watchdog thread");
        });
        watch
    }
}

/// One isolate under the time limit, updated lock-free on every V8 entry/exit.
///
/// `deadline_ns` state machine:
/// - `0`: inactive
/// - `1`: watchdog won the race and is calling `terminate_execution()`
/// - `2..u64::MAX`: active with deadline at `origin + deadline_ns`
/// - `u64::MAX`: active, triggered only by run cancellation
pub(super) struct Watch {
    origin: Instant,
    handle: v8::IsolateHandle,
    deadline_ns: AtomicU64,
    fired: AtomicBool,
}

impl Watch {
    const INACTIVE: u64 = 0;
    const FIRING: u64 = 1;
    const CANCEL_ONLY: u64 = u64::MAX;

    fn check(&self, now: Instant, cancelled: bool) {
        let val = self.deadline_ns.load(Ordering::Acquire);
        if val <= Self::FIRING {
            return;
        }
        let expired = if val == Self::CANCEL_ONLY {
            cancelled
        } else {
            let now_ns = now
                .saturating_duration_since(self.origin)
                .as_nanos()
                .min((Self::CANCEL_ONLY - 1) as u128) as u64;
            now_ns >= val
        };
        if expired
            && self
                .deadline_ns
                .compare_exchange(val, Self::FIRING, Ordering::AcqRel, Ordering::Relaxed)
                .is_ok()
        {
            self.handle.terminate_execution();
            self.fired.store(true, Ordering::Release);
            self.deadline_ns.store(Self::INACTIVE, Ordering::Release);
        }
    }

    pub(super) fn start(&self, deadline: impl Into<Option<Instant>>) {
        self.fired.store(false, Ordering::Relaxed);
        let val = match deadline.into() {
            None => Self::CANCEL_ONLY,
            Some(deadline) => deadline
                .saturating_duration_since(self.origin)
                .as_nanos()
                .clamp(2, (Self::CANCEL_ONLY - 1) as u128) as u64,
        };
        self.deadline_ns.store(val, Ordering::Release);
    }

    /// Ends the watch of a call; true when the time limit stopped it. The caller cancels the
    /// termination either way, so a late watchdog cannot stop the next call.
    pub(super) fn end(&self) -> bool {
        let prev = self.deadline_ns.swap(Self::INACTIVE, Ordering::AcqRel);
        if prev >= 2 {
            // Fast path: watchdog had not started firing before we deactivated.
            return false;
        }
        if prev == Self::FIRING {
            // Watchdog is currently invoking `terminate_execution()`; wait for it to finish
            // so `cancel_terminate_execution()` in the caller cannot run before it.
            while !self.fired.load(Ordering::Acquire) {
                std::hint::spin_loop();
            }
        }
        self.fired.swap(false, Ordering::AcqRel)
    }
}

enum Append {
    Text(PathBuf, String),
    Flush(mpsc::SyncSender<()>),
}

/// Appends happen on their own thread, so a slow disk does not hold up a worker. Files stay
/// open until the run ends.
fn spawn_appender() -> mpsc::Sender<Append> {
    let (sender, receiver) = mpsc::channel::<Append>();
    std::thread::Builder::new()
        .name("bt-script-files".into())
        .spawn(move || {
            use std::io::Write;
            let mut open: HashMap<PathBuf, std::fs::File> = HashMap::new();
            let mut reported = std::collections::HashSet::new();
            for message in receiver {
                match message {
                    Append::Text(path, text) => {
                        let file = match open.get_mut(&path) {
                            Some(file) => Ok(file),
                            None => std::fs::OpenOptions::new()
                                .create(true)
                                .append(true)
                                .open(&path)
                                .map(|file| open.entry(path.clone()).or_insert(file)),
                        };
                        let written = file.and_then(|file| file.write_all(text.as_bytes()));
                        if let Err(error) = written
                            && reported.insert(path.clone())
                        {
                            crate::run_log::stderr(format_args!(
                                "       [error] files.append cannot write {}: {error}",
                                path.display()
                            ));
                        }
                    }
                    Append::Flush(done) => {
                        let _ = done.send(());
                    }
                }
            }
        })
        .expect("appender thread");
    sender
}
