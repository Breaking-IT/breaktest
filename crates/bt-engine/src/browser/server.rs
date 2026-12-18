//! The browser servers bt starts itself: one Node process per browser, running the embedded
//! launcher (`launcher.js`) on an installed `playwright-core`, which starts the browser with
//! `chromium.launchServer` and prints its endpoint.
//!
//! None outlives bt. Each launcher closes its browser and exits when its stdin closes, which
//! happens when bt exits in any way, also when it is killed; it also exits when bt's pid is
//! gone. It runs in its own process group (a console group on Windows), so a terminal's Ctrl+C
//! reaches only bt, which stops the run in order and then the launchers. On Linux the kernel
//! sends it SIGTERM when the thread that started it ends (`PR_SET_PDEATHSIG`); on Windows it
//! runs in a job object that is killed when bt's handle to it closes. The browser itself is
//! Playwright's to stop: it closes it, and Chromium exits when its pipe to Node closes.
//!
//! A launcher that exits while it is not being stopped is reported once to the callback given
//! to [`Servers::start`]; the run takes that as a run error and stops.
//!
//! On Unix a launcher that has closed its browser ends itself with SIGKILL, to skip Node's own
//! exit, which on a busy machine took seconds. It first prints the exit code that kill stands
//! for (`{"exiting": 0}`), and bt takes a SIGKILL after that line as an exit with that code: a
//! normal stop ends successfully. A SIGKILL without that line, a crash or a kill by anyone
//! else, stays a failure.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// The launcher, run with `node -e`.
const LAUNCHER: &str = include_str!("launcher.js");
/// How long a browser may take to start.
pub const READY_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a launcher may take to close its browser before it is killed.
const STOP_TIMEOUT: Duration = Duration::from_secs(10);
/// The lines of a launcher's standard error kept for a message.
const STDERR_LINES: usize = 20;

/// How bt starts the browsers of a run, `bt browser status` and `bt browser serve`.
#[derive(Clone, Debug)]
pub struct Launch {
    /// The Node executable.
    pub node: PathBuf,
    /// The `playwright-core` package folder, of version [`super::PLAYWRIGHT`].
    pub package: PathBuf,
    /// Where its browsers are installed (`PLAYWRIGHT_BROWSERS_PATH`); Playwright's default
    /// when absent.
    pub browsers: Option<PathBuf>,
    /// Full Chromium with a window, instead of the headless shell.
    pub headed: bool,
    /// Favor lower renderer memory on managed headless runs.
    pub low_memory: bool,
    /// Let V8 look for idle cleanup sooner in a run of short-lived users.
    pub early_idle_gc: bool,
    /// Users sharing one browser; a run starts `ceil(browser users / this)` browsers.
    pub users_per_browser: u32,
    /// The address the servers listen on: loopback for a run.
    pub host: String,
    /// The port of the first server, the next one up for each further one; 0 for any.
    pub port: u16,
    /// Command-line switches of the browser: what a run's settings need of it (see
    /// [`host_rules`]).
    pub args: Vec<String>,
}

impl Launch {
    pub fn new(node: impl Into<PathBuf>, package: impl Into<PathBuf>) -> Launch {
        Launch {
            node: node.into(),
            package: package.into(),
            browsers: None,
            headed: false,
            low_memory: false,
            early_idle_gc: false,
            users_per_browser: 50,
            host: "127.0.0.1".into(),
            port: 0,
            args: Vec::new(),
        }
    }
}

/// Running browser servers. Dropping them stops them.
pub struct Servers {
    servers: Vec<Server>,
}

struct Server {
    /// "browser server 2 of 3", for messages.
    name: String,
    child: Arc<Mutex<Child>>,
    stdin: Option<ChildStdin>,
    endpoint: Option<url::Url>,
    stopping: Arc<AtomicBool>,
    /// Disconnects when the launcher has exited, once [`Server::ended`] is set.
    exited: mpsc::Receiver<()>,
    /// How the launcher ended: `Err` with why, unless it exited successfully.
    ended: Arc<Mutex<Option<Result<(), String>>>>,
    #[cfg(windows)]
    _job: Option<job::Job>,
}

/// What a launcher's supervisor thread hands to [`Servers::start`].
enum Started {
    Ready(url::Url),
    Failed(String),
}

impl Servers {
    /// Starts `count` browser servers and waits until each prints its endpoint, at most
    /// [`READY_TIMEOUT`]. `on_exit` is called, from another thread, with what happened when a
    /// server exits before [`Servers::stop`].
    pub fn start(
        launch: &Launch,
        count: usize,
        on_exit: Arc<dyn Fn(String) + Send + Sync>,
    ) -> Result<Servers, String> {
        let mut servers = Servers {
            servers: Vec::new(),
        };
        let mut pending = Vec::new();
        for index in 0..count {
            let port = match launch.port {
                0 => 0,
                port => u16::try_from(usize::from(port) + index)
                    .map_err(|_| format!("port {port}: too high for {count} servers"))?,
            };
            let (server, ready) = spawn(launch, port, index, count, on_exit.clone())?;
            // Kept from here on, so that stopping covers it.
            servers.servers.push(server);
            pending.push(ready);
        }
        // Started side by side; the timeout counts for all of them together.
        let deadline = Instant::now() + READY_TIMEOUT;
        for (index, ready) in pending.into_iter().enumerate() {
            match ready.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(Started::Ready(endpoint)) => servers.servers[index].endpoint = Some(endpoint),
                Ok(Started::Failed(message)) => return Err(message),
                Err(_) => {
                    return Err(format!(
                        "{} did not start within {}s",
                        name(index, count),
                        READY_TIMEOUT.as_secs()
                    ));
                }
            }
        }
        Ok(servers)
    }

    /// The servers' WebSocket endpoints, in order.
    pub fn endpoints(&self) -> Vec<url::Url> {
        self.servers
            .iter()
            .filter_map(|s| s.endpoint.clone())
            .collect()
    }

    /// The launchers' process ids: the browsers and their helper processes run below them.
    pub fn pids(&self) -> Vec<u32> {
        self.servers
            .iter()
            .map(|s| s.child.lock().unwrap().id())
            .collect()
    }

    /// Connects to every server once, as a user would, and closes the connection.
    pub fn probe(&self) -> Result<(), String> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("cannot start a runtime: {e}"))?;
        let endpoints = self.endpoints();
        runtime.block_on(futures_util::future::try_join_all(
            endpoints.iter().map(super::probe),
        ))?;
        Ok(())
    }

    /// Stops every server: closes its stdin, so it closes its browser and exits, and kills
    /// one that has not exited after [`STOP_TIMEOUT`]. Nothing is reported to `on_exit`.
    /// `Err` says which launchers did not exit successfully, one line each: one that was
    /// killed, crashed or had already ended.
    pub fn stop(&mut self) -> Result<(), String> {
        for server in &mut self.servers {
            server.stopping.store(true, Ordering::Release);
            drop(server.stdin.take());
        }
        let deadline = Instant::now() + STOP_TIMEOUT;
        let mut failed = Vec::new();
        for server in self.servers.drain(..) {
            let left = deadline.saturating_duration_since(Instant::now());
            if let Err(mpsc::RecvTimeoutError::Timeout) = server.exited.recv_timeout(left) {
                let mut child = server.child.lock().unwrap();
                let _ = child.kill();
                let _ = child.wait();
                failed.push(format!(
                    "{} did not stop within {}s and was killed",
                    server.name,
                    STOP_TIMEOUT.as_secs()
                ));
            } else if let Some(Err(reason)) = server.ended.lock().unwrap().take() {
                failed.push(format!("{} did not stop cleanly: {reason}", server.name));
            }
        }
        match failed.is_empty() {
            true => Ok(()),
            false => Err(failed.join("\n")),
        }
    }
}

impl Drop for Servers {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

/// The status a launcher ended with, `exiting` being the exit code it printed last. On Unix a
/// SIGKILL after that line is the launcher ending itself (see the module's documentation):
/// an exit with that code. Anything else is what it is.
fn ended(status: ExitStatus, exiting: Option<i64>) -> ExitStatus {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let (Some(libc::SIGKILL), Some(code)) = (status.signal(), exiting) {
            // A wait status: the exit code in the second byte.
            return ExitStatus::from_raw(((code & 0xff) as i32) << 8);
        }
    }
    #[cfg(not(unix))]
    let _ = exiting;
    status
}

/// "browser server 2 of 3", or "the browser server" for the only one.
fn name(index: usize, count: usize) -> String {
    if count > 1 {
        format!("browser server {} of {count}", index + 1)
    } else {
        "the browser server".into()
    }
}

/// Starts one launcher, with a thread that reads its standard output and waits for it, and
/// one that keeps the end of its standard error.
fn spawn(
    launch: &Launch,
    port: u16,
    index: usize,
    count: usize,
    on_exit: Arc<dyn Fn(String) + Send + Sync>,
) -> Result<(Server, mpsc::Receiver<Started>), String> {
    let mut args = launch.args.clone();
    if launch.low_memory && !launch.headed {
        // Keep young heaps small, but give allocation-heavy sites more room between
        // collections than V8's optimize-for-size setting. Users already run in parallel.
        // Return freed V8 pages to the OS instead of pooling them in each renderer.
        let mut flags = String::from(
            "--js-flags=--max-semi-space-size=4,--single-threaded-gc,--no-memory-pool",
        );
        // Fresh users normally discard their context. Let V8 reclaim discarded
        // documents during idle time, with at most one GC per reducer cycle.
        if launch.early_idle_gc {
            flags.push_str(",--gc-memory-reducer-start-delay-ms=1500,--memory-reducer-gc-count=1");
        }
        args.push(flags);
    }
    let config = serde_json::json!({
        "package": launch.package,
        "headed": launch.headed,
        "host": launch.host,
        "port": port,
        "parent": std::process::id(),
        "args": args,
    });
    let mut command = Command::new(&launch.node);
    command
        .env_remove("BT_CLOUD_TOKEN")
        .arg("-e")
        .arg(LAUNCHER)
        .arg(config.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(browsers) = &launch.browsers {
        command.env("PLAYWRIGHT_BROWSERS_PATH", browsers);
    }
    detach(&mut command);
    let mut child = command
        .spawn()
        .map_err(|e| format!("cannot start Node ({}): {e}", launch.node.display()))?;
    #[cfg(windows)]
    let job = job::Job::kill_on_close(&child);
    let stdin = child.stdin.take().expect("piped");
    let stdout = child.stdout.take().expect("piped");
    let stderr = child.stderr.take().expect("piped");
    let child = Arc::new(Mutex::new(child));
    let tail = Arc::new(Mutex::new(VecDeque::new()));
    let stderr_read = {
        let tail = tail.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let mut tail = tail.lock().unwrap();
                if tail.len() == STDERR_LINES {
                    tail.pop_front();
                }
                tail.push_back(line);
            }
        })
    };
    let (ready_to, ready) = mpsc::channel();
    let (exited_to, exited) = mpsc::channel::<()>();
    let stopping = Arc::new(AtomicBool::new(false));
    let (supervised, stopped) = (child.clone(), stopping.clone());
    let prefix = name(index, count);
    let ended_in = Arc::new(Mutex::new(None));
    let ended_to = ended_in.clone();
    std::thread::spawn(move || {
        let mut started = false;
        let mut reason = None;
        let mut exiting = None;
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let Ok(message) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            if let Some(endpoint) = message["endpoint"].as_str()
                && !started
            {
                started = true;
                let _ = ready_to.send(match url::Url::parse(endpoint) {
                    Ok(url) => Started::Ready(url),
                    Err(e) => {
                        Started::Failed(format!("{prefix} printed a bad endpoint {endpoint}: {e}"))
                    }
                });
            } else if let Some(error) = message["error"].as_str() {
                reason = Some(error.to_owned());
            } else if let Some(closed) = message["closed"].as_str() {
                reason = Some(closed.to_owned());
            } else if let Some(code) = message["exiting"].as_i64() {
                exiting = Some(code);
            }
        }
        // Standard output is closed: the launcher is exiting.
        let status = loop {
            match supervised.lock().unwrap().try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) => {}
                Err(_) => break None,
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        .map(|status| ended(status, exiting));
        let success = status.is_some_and(|s| s.success());
        // Standard error closes with the launcher too.
        let _ = stderr_read.join();
        let reason = reason.unwrap_or_else(|| {
            let tail = tail.lock().unwrap();
            let status = status.map_or("".into(), |s| format!(" ({s})"));
            match tail.is_empty() {
                true => format!("the launcher exited{status}"),
                false => format!(
                    "the launcher exited{status}:\n{}",
                    tail.iter().cloned().collect::<Vec<_>>().join("\n")
                ),
            }
        });
        if !started {
            let _ = ready_to.send(Started::Failed(format!(
                "{prefix} could not start: {reason}"
            )));
        } else if !stopped.load(Ordering::Acquire) {
            on_exit(format!("{prefix} stopped during the run: {reason}"));
        }
        *ended_to.lock().unwrap() = Some(if success { Ok(()) } else { Err(reason) });
        drop(exited_to);
    });
    let server = Server {
        name: name(index, count),
        child,
        stdin: Some(stdin),
        endpoint: None,
        stopping,
        exited,
        ended: ended_in,
        #[cfg(windows)]
        _job: job,
    };
    Ok((server, ready))
}

/// Keeps terminal signals away from the launcher and ties it to bt's lifetime where the
/// system can.
#[cfg(unix)]
fn detach(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
    #[cfg(target_os = "linux")]
    {
        let parent = std::process::id() as libc::pid_t;
        // Runs in the child between fork and exec: only async-signal-safe calls.
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                // bt exited before the call took effect.
                if libc::getppid() != parent {
                    libc::_exit(0);
                }
                Ok(())
            });
        }
    }
}

#[cfg(windows)]
fn detach(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    command.creation_flags(CREATE_NEW_PROCESS_GROUP);
}

#[cfg(not(any(unix, windows)))]
fn detach(_: &mut Command) {}

/// A job object that kills its processes, the launcher and the browser it starts, when bt's
/// handle to it closes: when [`Servers`] drops it, or when bt exits in any way.
#[cfg(windows)]
mod job {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };

    pub(super) struct Job(HANDLE);

    // The handle is only closed, from whichever thread drops it.
    unsafe impl Send for Job {}

    impl Job {
        /// None when the system refuses; stdin closing then still stops the launcher.
        pub(super) fn kill_on_close(child: &std::process::Child) -> Option<Job> {
            unsafe {
                let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if handle.is_null() {
                    return None;
                }
                let job = Job(handle);
                let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let set = SetInformationJobObject(
                    job.0,
                    JobObjectExtendedLimitInformation,
                    &limits as *const _ as *const core::ffi::c_void,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if set == 0 || AssignProcessToJobObject(job.0, child.as_raw_handle() as HANDLE) == 0
                {
                    return None;
                }
                Some(job)
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

/// How many browsers a run starts, and a warning for each open workload whose users have no
/// bound. A validation uses one. Otherwise the browser users are the peak users of the
/// workloads whose flow is a browser flow (summed, or the largest in a sequence, and at most
/// the test's `maxUsers`), at least one for a browser flow in setup or teardown.
pub(crate) fn browsers_for(
    program: &crate::program::Program,
    test: &crate::program::LoadTest,
    validate: bool,
    users_per_browser: u32,
) -> (usize, Vec<String>) {
    use crate::program::Shape;
    if validate {
        return (1, Vec::new());
    }
    let per_browser = u64::from(users_per_browser.max(1));
    let browser = |flow: &String| program.flows.get(flow).is_some_and(|f| f.browser);
    let mut warnings = Vec::new();
    let peaks = test.workloads.iter().filter(|w| browser(&w.flow)).map(|w| {
        let bound = w.max_users.or(test.max_users).map(u64::from);
        match &w.shape {
            Shape::Closed { users, .. } => {
                let peak = u64::from(crate::program::peak(users));
                bound.map_or(peak, |bound| peak.min(bound))
            }
            Shape::Open { .. } => bound.unwrap_or_else(|| {
                warnings.push(format!(
                    "workload `{}` is open and has no maxUsers: it gets one browser for up to {per_browser} users at once; set maxUsers to size the browsers",
                    w.name
                ));
                per_browser
            }),
        }
    });
    let mut users = if test.sequence {
        peaks.max().unwrap_or(0)
    } else {
        peaks.sum()
    };
    if let Some(max) = test.max_users {
        users = users.min(u64::from(max));
    }
    let lifecycle = test.setup.iter().chain(&test.teardown).any(browser);
    let users = users.max(u64::from(lifecycle)).max(1);
    (users.div_ceil(per_browser) as usize, warnings)
}

/// The `hosts` of the run's browser flows (`http.hosts` of their profiles and overrides) as
/// Chromium's `--host-resolver-rules`: `MAP name target`, for every request of the browser
/// (pages, subresources, `fetch`), with the TLS name and `Host` header left as they are.
/// The browser is shared by the run's browser flows: a name that flows map to different
/// targets gets the first, with a warning. None when no browser flow maps a name.
pub(crate) fn host_rules(
    program: &crate::program::Program,
    test: &crate::program::LoadTest,
) -> (Option<String>, Vec<String>) {
    let mut seen = std::collections::BTreeSet::new();
    let mut mapped: Vec<(&str, &str, &str)> = Vec::new();
    let mut warnings = Vec::new();
    let flows = test
        .workloads
        .iter()
        .map(|w| &w.flow)
        .chain(&test.setup)
        .chain(&test.teardown);
    for id in flows {
        let Some(flow) = program.flows.get(id).filter(|f| f.browser) else {
            continue;
        };
        if !seen.insert(id) {
            continue;
        }
        let mut names: Vec<_> = flow.route.hosts.iter().collect();
        names.sort();
        for (name, target) in names {
            match mapped.iter().find(|(known, _, _)| known.eq_ignore_ascii_case(name)) {
                Some((_, first, by)) if !first.eq_ignore_ascii_case(target) => warnings.push(format!(
                    "browser flows share one browser: flow `{}` maps `{name}` to `{target}`, flow `{by}` to `{first}`; the browser uses `{first}`",
                    flow.name
                )),
                Some(_) => {}
                None => mapped.push((name, target, &flow.name)),
            }
        }
    }
    if mapped.is_empty() {
        return (None, warnings);
    }
    let rules = mapped
        .iter()
        .map(|(name, target, _)| {
            // An IPv6 address in brackets, as in a URL.
            let target = match target.parse::<std::net::Ipv6Addr>() {
                Ok(v6) => format!("[{v6}]"),
                Err(_) => (*target).to_owned(),
            };
            format!("MAP {name} {target}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    (Some(rules), warnings)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    /// Browsers for test `t` of a plan with browser flow `web` and protocol flow `api`.
    fn browsers(test: Value, per_browser: u32) -> (usize, Vec<String>) {
        let dir = bt_test_support::TestDir::new("browser-count");
        let flow = |browser: bool| {
            let mut flow =
                bt_plan::json::script_flow(&bt_plan::json::flow_script("await vu.sleep('1ms');"));
            flow["browser"] = browser.into();
            flow
        };
        let plan = json!({
            "version": 3,
            "name": "count",
            "flows": {"web": flow(true), "api": flow(false)},
            "tests": {"t": test},
        });
        let loaded = bt_plan::from_json(&dir.join("plan.json"), &plan);
        let program =
            crate::compile(&loaded).unwrap_or_else(|e| panic!("{e:?}: {:?}", loaded.diagnostics));
        super::browsers_for(&program, &program.tests["t"], false, per_browser)
    }

    #[test]
    fn the_browser_flows_hosts_are_host_resolver_rules() {
        let dir = bt_test_support::TestDir::new("browser-hosts");
        let flow = |browser: bool, hosts: Value| {
            let mut flow =
                bt_plan::json::script_flow(&bt_plan::json::flow_script("await vu.sleep('1ms');"));
            flow["browser"] = browser.into();
            flow["overrides"] = json!({"http": {"hosts": hosts}});
            flow
        };
        let plan = json!({
            "version": 3,
            "name": "hosts",
            "profiles": {"p": {"default": true, "http": {"hosts": {"shop.test": "127.0.0.1"}}}},
            "flows": {
                "web": flow(true, json!({"cdn.test": "::1"})),
                "other": flow(true, json!({"shop.test": "10.0.0.1"})),
                "api": flow(false, json!({"api.test": "10.0.0.2"})),
            },
            "tests": {"t": {"duration": "1m", "flows": [
                {"flow": "web", "stages": [{"users": 1}]},
                {"flow": "other", "stages": [{"users": 1}]},
                {"flow": "api", "stages": [{"users": 1}]},
            ]}},
        });
        let loaded = bt_plan::from_json(&dir.join("plan.json"), &plan);
        let program =
            crate::compile(&loaded).unwrap_or_else(|e| panic!("{e:?}: {:?}", loaded.diagnostics));
        let (rules, warnings) = super::host_rules(&program, &program.tests["t"]);
        // Protocol flows' names are not the browser's; an IPv6 address goes in brackets.
        assert_eq!(
            rules.as_deref(),
            Some("MAP cdn.test [::1], MAP shop.test 127.0.0.1")
        );
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(
            warnings[0].contains("maps `shop.test` to `10.0.0.1`"),
            "{warnings:?}"
        );
    }

    #[test]
    fn browsers_cover_the_peak_browser_users() {
        let closed = |flow: &str, users: u32| json!({"flow": flow, "stages": [{"users": users}]});
        let test = |flows: Value| json!({"duration": "1m", "flows": flows});
        assert_eq!(browsers(test(json!([closed("web", 1)])), 50).0, 1);
        assert_eq!(browsers(test(json!([closed("web", 50)])), 50).0, 1);
        assert_eq!(browsers(test(json!([closed("web", 51)])), 50).0, 2);
        // Protocol users need no browser; two browser workloads add up.
        assert_eq!(
            browsers(
                test(json!([
                    closed("web", 30),
                    closed("api", 500),
                    closed("web", 30)
                ])),
                50
            )
            .0,
            2
        );
        assert_eq!(browsers(test(json!([closed("web", 7)])), 2).0, 4);
        // The peak, not every user ever started: ramping down and up again.
        let wave = json!({"flow": "web", "stages": [{"users": 40}, {"users": 0}, {"users": 40}]});
        assert_eq!(browsers(test(json!([wave])), 50).0, 1);
        // Bounded by maxUsers, of the workload or the test.
        assert_eq!(
            browsers(
                test(json!([{"flow": "web", "stages": [{"users": 200}], "maxUsers": 60}])),
                50
            )
            .0,
            2
        );
        let mut bounded = test(json!([closed("web", 100), closed("web", 100)]));
        bounded["maxUsers"] = 75.into();
        assert_eq!(browsers(bounded, 50).0, 2);
        // A sequence runs one workload at a time.
        let mut sequence = test(json!([closed("web", 50), closed("web", 50)]));
        sequence["order"] = "sequence".into();
        assert_eq!(browsers(sequence, 50).0, 1);
        // Only setup drives a browser.
        let mut setup = test(json!([closed("api", 10)]));
        setup["setup"] = json!(["web"]);
        assert_eq!(browsers(setup, 50).0, 1);
    }

    #[test]
    fn an_open_workload_without_a_bound_gets_one_browser_and_a_warning() {
        let open = |extra: Value| {
            let mut workload = json!({"flow": "web", "model": "open", "stages": [{"rate": "5/s"}]});
            for (key, value) in extra.as_object().unwrap() {
                workload[key] = value.clone();
            }
            json!({"duration": "1m", "flows": [workload]})
        };
        let (count, warnings) = browsers(open(json!({})), 50);
        assert_eq!(count, 1);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("maxUsers"), "{warnings:?}");
        let (count, warnings) = browsers(open(json!({"maxUsers": 120})), 50);
        assert_eq!((count, warnings.len()), (3, 0));
    }
}
