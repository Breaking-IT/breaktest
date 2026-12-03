//! What the script engines of one run share across worker threads: the `shared` map, the
//! file appender, the time-limit watchdog and the compiled code. Made only when the plan has
//! a script.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

pub struct Runtime {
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
            handle,
            state: Mutex::new(WatchState {
                deadline: None,
                active: false,
                fired: false,
            }),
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

/// One isolate under the time limit.
pub(super) struct Watch {
    handle: v8::IsolateHandle,
    state: Mutex<WatchState>,
}

struct WatchState {
    deadline: Option<Instant>,
    active: bool,
    fired: bool,
}

impl Watch {
    fn check(&self, now: Instant, cancelled: bool) {
        let mut state = self.state.lock().unwrap();
        if state.active && state.deadline.map_or(cancelled, |deadline| now >= deadline) {
            state.active = false;
            state.deadline = None;
            state.fired = true;
            self.handle.terminate_execution();
        }
    }

    pub(super) fn start(&self, deadline: impl Into<Option<Instant>>) {
        let mut state = self.state.lock().unwrap();
        state.deadline = deadline.into();
        state.active = true;
        state.fired = false;
    }

    /// Ends the watch of a call; true when the time limit stopped it. The caller cancels the
    /// termination either way, so a late watchdog cannot stop the next call.
    pub(super) fn end(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        state.deadline = None;
        state.active = false;
        std::mem::take(&mut state.fired)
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
