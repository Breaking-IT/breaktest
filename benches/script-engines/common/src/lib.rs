//! Shared harness for the script-engine benchmark.
//!
//! Every engine binary implements [`Worker`] and calls [`run`]. A worker owns everything one
//! OS thread needs: the VM(s), the compiled script and one slot per virtual user. Variables
//! live on the host side ([`Host`]), as they will in the engine, so `vars.put` and `log.info`
//! are real calls from the script into Rust.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Script {
    /// The IBAN generator, check digits by folding the digits modulo 97.
    Iban,
    /// The same, check digits with the language's big integers (JS, Groovy).
    IbanBigint,
    /// Parse a ~20 KB JSON response, pick values, build a string, set a variable.
    Glue,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Isolation {
    /// A: one VM per virtual user.
    VmPerUser,
    /// B: one VM per worker thread, one context/sandbox per virtual user.
    ContextPerUser,
    /// C: one VM and one context per worker thread; only host-side state per user.
    Shared,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Check,
    Startup,
    Memory,
    Throughput,
    Fixed,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub mode: Mode,
    pub script: Script,
    pub isolation: Isolation,
    pub users: usize,
    pub threads: usize,
    pub duration: f64,
    pub warmup: f64,
    /// Engine-specific switch, e.g. `jit` / `nojit`.
    pub variant: String,
}

impl Config {
    fn from_args() -> Config {
        let mut cfg = Config {
            mode: Mode::Check,
            script: Script::Iban,
            isolation: Isolation::ContextPerUser,
            users: 1000,
            threads: 4,
            duration: 15.0,
            warmup: 5.0,
            variant: String::new(),
        };
        let args: Vec<String> = std::env::args().skip(1).collect();
        let mut i = 0;
        while i < args.len() {
            let value = args.get(i + 1).unwrap_or_else(|| die(&format!("{} needs a value", args[i])));
            match args[i].as_str() {
                "--mode" => {
                    cfg.mode = match value.as_str() {
                        "check" => Mode::Check,
                        "startup" => Mode::Startup,
                        "memory" => Mode::Memory,
                        "throughput" => Mode::Throughput,
                        "fixed" => Mode::Fixed,
                        other => die(&format!("unknown mode {other}")),
                    }
                }
                "--script" => {
                    cfg.script = match value.as_str() {
                        "iban" => Script::Iban,
                        "iban-bigint" => Script::IbanBigint,
                        "glue" => Script::Glue,
                        other => die(&format!("unknown script {other}")),
                    }
                }
                "--isolation" => {
                    cfg.isolation = match value.as_str() {
                        "a" => Isolation::VmPerUser,
                        "b" => Isolation::ContextPerUser,
                        "c" => Isolation::Shared,
                        other => die(&format!("unknown isolation {other}")),
                    }
                }
                "--users" => cfg.users = value.parse().unwrap_or_else(|_| die("bad --users")),
                "--threads" => cfg.threads = value.parse().unwrap_or_else(|_| die("bad --threads")),
                "--duration" => cfg.duration = value.parse().unwrap_or_else(|_| die("bad --duration")),
                "--warmup" => cfg.warmup = value.parse().unwrap_or_else(|_| die("bad --warmup")),
                "--variant" => cfg.variant = value.clone(),
                other => die(&format!("unknown argument {other}")),
            }
            i += 2;
        }
        cfg.threads = cfg.threads.max(1);
        cfg.users = cfg.users.max(1);
        cfg
    }

    pub fn script_name(&self) -> &'static str {
        match self.script {
            Script::Iban => "iban",
            Script::IbanBigint => "iban-bigint",
            Script::Glue => "glue",
        }
    }

    pub fn isolation_name(&self) -> &'static str {
        match self.isolation {
            Isolation::VmPerUser => "a",
            Isolation::ContextPerUser => "b",
            Isolation::Shared => "c",
        }
    }
}

fn die(message: &str) -> ! {
    eprintln!("{message}");
    std::process::exit(2);
}

/// Host-side state of one worker thread: the variables of its users, the log sink and the
/// response body the glue script reads.
pub struct Host {
    pub current: usize,
    vars: Vec<Vec<(String, String)>>,
    pub log_lines: u64,
    pub log_bytes: u64,
    body: Arc<str>,
}

pub type SharedHost = Rc<RefCell<Host>>;

impl Host {
    pub fn new(users: usize, body: Arc<str>) -> SharedHost {
        Rc::new(RefCell::new(Host {
            current: 0,
            vars: (0..users).map(|_| Vec::new()).collect(),
            log_lines: 0,
            log_bytes: 0,
            body,
        }))
    }

    /// `vars.put(key, value)` for the current user.
    pub fn put(&mut self, key: &str, value: &str) {
        let vars = &mut self.vars[self.current];
        if let Some((_, slot)) = vars.iter_mut().find(|(k, _)| k == key) {
            slot.clear();
            slot.push_str(value);
        } else {
            vars.push((key.to_owned(), value.to_owned()));
        }
    }

    pub fn get(&self, user: usize, key: &str) -> Option<&str> {
        self.vars[user].iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// `log.info(message)`. The level is "off": the message is built and handed over, not printed.
    pub fn log(&mut self, message: &str) {
        self.log_lines += 1;
        self.log_bytes += message.len() as u64;
    }

    pub fn body(&self) -> &str {
        &self.body
    }

    pub fn body_arc(&self) -> Arc<str> {
        self.body.clone()
    }
}

/// One OS thread's script machinery.
pub trait Worker: Sized {
    const ENGINE: &'static str;
    /// Once per process, before any worker exists (V8 platform set-up).
    fn process_init(_cfg: &Config) {}
    /// Start the VM(s), compile the script and prepare `users` user slots.
    fn new(cfg: &Config, users: usize, host: SharedHost) -> Self;
    /// Run the script once for `user`. `Host::current` is already set.
    fn exec(&mut self, user: usize);
    /// Bytes the engine itself reports as allocated, if it can.
    fn heap_bytes(&mut self) -> Option<u64> {
        None
    }
    /// Force a full collection.
    fn gc(&mut self) {}
}

#[inline]
fn exec_user<W: Worker>(worker: &mut W, host: &SharedHost, user: usize) {
    host.borrow_mut().current = user;
    worker.exec(user);
}

/// The response body the glue script parses: about 20 KB of JSON.
pub fn glue_body() -> Arc<str> {
    let mut s = String::with_capacity(21_000);
    s.push_str("{\"token\":\"9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08\",\"page\":1,\"items\":[");
    for i in 0..112 {
        if i > 0 {
            s.push(',');
        }
        write!(
            s,
            "{{\"id\":{},\"sku\":\"SKU-{:06}\",\"name\":\"Product number {} in the catalogue\",\"price\":{}.{:02},\"stock\":{},\"tags\":[\"new\",\"sale\",\"cat-{}\"],\"description\":\"A reasonably long description for product {}\"}}",
            100_000 + i,
            i,
            i,
            5 + (i * 7) % 90,
            (i * 37) % 100,
            (i * 3) % 11,
            i % 9,
            i
        )
        .unwrap();
    }
    s.push_str("]}");
    Arc::from(s)
}

/// Checks the formatted fixture: `ZZkk　FAKA　0123　456789`.
pub fn validate_iban(formatted: &str) -> Result<(), String> {
    let compact: String = formatted.chars().filter(|c| *c != '\u{3000}').collect();
    if formatted.chars().filter(|c| *c == '\u{3000}').count() != 3 {
        return Err(format!("expected three ideographic spaces: {formatted:?}"));
    }
    if compact.len() != 18 || !compact.starts_with("ZZ")
        || compact.as_bytes().get(4..7) != Some(b"FAK")
        || !matches!(compact.as_bytes()[7], b'A'..=b'I')
        || !compact.is_ascii()
    {
        return Err(format!("unexpected shape: {compact:?}"));
    }
    let account = &compact[8..];
    if !account.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("account is not numeric: {compact:?}"));
    }
    let eleven: u32 = account.bytes().enumerate().map(|(i, b)| (b - b'0') as u32 * (10 - i as u32)).sum();
    if eleven % 11 != 0 {
        return Err(format!("account fails the eleven test: {compact:?}"));
    }
    let rearranged = format!("{}{}", &compact[4..], &compact[..4]);
    let mut rem = 0u32;
    for b in rearranged.bytes() {
        let n = match b {
            b'0'..=b'9' => (b - b'0') as u32,
            b'A'..=b'Z' => (b - b'A') as u32 + 10,
            _ => return Err(format!("unexpected character: {compact:?}")),
        };
        rem = if n < 10 { (rem * 10 + n) % 97 } else { (rem * 100 + n) % 97 };
    }
    if rem != 1 {
        return Err(format!("check digits are wrong: {compact:?}"));
    }
    Ok(())
}

pub fn validate_glue(reference: &str) -> Result<(), String> {
    let mut parts = reference.split('-');
    let ok = parts.next() == Some("order")
        && parts.next().is_some_and(|id| id.len() == 6 && id.starts_with("100"))
        && parts.next() == Some("9f86d081")
        && parts.next().is_some_and(|total| total.contains('.'))
        && parts.next().is_none();
    if ok { Ok(()) } else { Err(format!("unexpected order reference: {reference:?}")) }
}

fn validate<W: Worker>(cfg: &Config, host: &SharedHost, user: usize) -> Result<String, String> {
    let host = host.borrow();
    match cfg.script {
        Script::Glue => {
            let value = host.get(user, "orderRef").ok_or("orderRef was not set")?;
            validate_glue(value).map(|_| value.to_owned())
        }
        _ => {
            let value = host.get(user, "iban").ok_or("iban was not set")?;
            validate_iban(value).map(|_| value.to_owned())
        }
    }
    .map_err(|e| format!("{}: {e}", W::ENGINE))
}

// ---------------------------------------------------------------------------------------------
// Process measurements

/// User + system CPU time of this process, in microseconds.
pub fn cpu_time_us() -> u64 {
    // SAFETY: getrusage only writes the struct we pass.
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut usage);
        usage
    };
    let tv = |t: libc::timeval| t.tv_sec as u64 * 1_000_000 + t.tv_usec as u64;
    tv(usage.ru_utime) + tv(usage.ru_stime)
}

/// Highest resident set size so far, in bytes.
pub fn peak_rss_bytes() -> u64 {
    // SAFETY: as above.
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut usage);
        usage
    };
    let raw = usage.ru_maxrss as u64;
    if cfg!(target_os = "macos") { raw } else { raw * 1024 }
}

/// Current resident set size, in bytes.
pub fn rss_bytes() -> u64 {
    memory_stats::memory_stats().map(|m| m.physical_mem as u64).unwrap_or(0)
}

struct Report {
    fields: Vec<(String, String)>,
}

impl Report {
    fn new<W: Worker>(cfg: &Config) -> Report {
        let mut r = Report { fields: Vec::new() };
        r.text("engine", W::ENGINE);
        r.text("variant", &cfg.variant);
        r.text(
            "mode",
            match cfg.mode {
                Mode::Check => "check",
                Mode::Startup => "startup",
                Mode::Memory => "memory",
                Mode::Throughput => "throughput",
                Mode::Fixed => "fixed",
            },
        );
        r.text("script", cfg.script_name());
        r.text("isolation", cfg.isolation_name());
        r.num("users", cfg.users as f64);
        r.num("threads", cfg.threads as f64);
        r
    }

    fn text(&mut self, key: &str, value: &str) {
        let escaped: String = value
            .chars()
            .flat_map(|c| match c {
                '"' => vec!['\\', '"'],
                '\\' => vec!['\\', '\\'],
                c => vec![c],
            })
            .collect();
        self.fields.push((key.to_owned(), format!("\"{escaped}\"")));
    }

    fn num(&mut self, key: &str, value: f64) {
        let text = if value.fract() == 0.0 && value.abs() < 1e15 { format!("{value:.0}") } else { format!("{value:.3}") };
        self.fields.push((key.to_owned(), text));
    }

    fn print(&self) {
        let body: Vec<String> = self.fields.iter().map(|(k, v)| format!("\"{k}\":{v}")).collect();
        println!("{{{}}}", body.join(","));
    }
}

fn split_users(users: usize, threads: usize) -> Vec<usize> {
    (0..threads).map(|t| users / threads + usize::from(t < users % threads)).collect()
}

// ---------------------------------------------------------------------------------------------
// Modes

pub fn run<W: Worker>() {
    let process_start = Instant::now();
    let cfg = Config::from_args();
    match cfg.mode {
        Mode::Check => check::<W>(&cfg),
        Mode::Startup => startup::<W>(&cfg, process_start),
        Mode::Memory => memory::<W>(&cfg),
        Mode::Throughput => throughput::<W>(&cfg),
        Mode::Fixed => fixed::<W>(&cfg),
    }
}

/// Correctness gate: every user's result must validate, and users must not share variables.
fn check<W: Worker>(cfg: &Config) {
    W::process_init(cfg);
    let users = 3;
    let host = Host::new(users, glue_body());
    let mut worker = W::new(cfg, users, host.clone());
    let mut sample = String::new();
    let mut distinct = std::collections::HashSet::new();
    for round in 0..200 {
        for user in 0..users {
            exec_user(&mut worker, &host, user);
            match validate::<W>(cfg, &host, user) {
                Ok(value) => {
                    distinct.insert(value.clone());
                    if round == 0 && user == 0 {
                        sample = value;
                    }
                }
                Err(e) => die(&e),
            }
        }
    }
    if cfg.script != Script::Glue && host.borrow().log_lines != 600 {
        die(&format!("{}: expected 600 log lines, got {}", W::ENGINE, host.borrow().log_lines));
    }
    if distinct.len() < 50 {
        die(&format!("{}: only {} distinct results in 600 runs", W::ENGINE, distinct.len()));
    }
    let mut r = Report::new::<W>(cfg);
    r.text("sample", &sample);
    r.num("distinct", distinct.len() as f64);
    r.print();
}

/// Cold start: one VM, one user, two executions.
fn startup<W: Worker>(cfg: &Config, process_start: Instant) {
    let t = Instant::now();
    W::process_init(cfg);
    let host = Host::new(1, glue_body());
    let mut worker = W::new(cfg, 1, host.clone());
    let init = t.elapsed();
    let t = Instant::now();
    exec_user(&mut worker, &host, 0);
    let first = t.elapsed();
    let since_main = process_start.elapsed();
    let now_epoch_ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos() as f64;
    let t = Instant::now();
    exec_user(&mut worker, &host, 0);
    let second = t.elapsed();
    if let Err(e) = validate::<W>(cfg, &host, 0) {
        die(&e);
    }
    let mut r = Report::new::<W>(cfg);
    r.num("init_us", init.as_secs_f64() * 1e6);
    r.num("first_exec_us", first.as_secs_f64() * 1e6);
    r.num("second_exec_us", second.as_secs_f64() * 1e6);
    r.num("main_to_first_result_us", since_main.as_secs_f64() * 1e6);
    // The runner passes the wall clock it read just before spawning this process.
    if let Some(t0) = std::env::var("BENCH_T0_NS").ok().and_then(|v| v.parse::<f64>().ok()) {
        r.num("spawn_to_first_result_us", (now_epoch_ns - t0) / 1e3);
    }
    r.num("rss_bytes", rss_bytes() as f64);
    r.print();
}

/// Memory: create all users, run each once, then run each 20 more times.
fn memory<W: Worker>(cfg: &Config) {
    W::process_init(cfg);
    let body = glue_body();
    let rss_before = rss_bytes();
    let parties = cfg.threads + 1;
    let created = Arc::new(Barrier::new(parties));
    let go = Arc::new(Barrier::new(parties));
    let steady = Arc::new(Barrier::new(parties));
    let collect = Arc::new(Barrier::new(parties));
    let collected = Arc::new(Barrier::new(parties));
    let exit = Arc::new(Barrier::new(parties));
    let stats = Arc::new(Mutex::new((0u64, 0u64, 0u64, 0u64))); // create_ns, heap1, heap2, heap_gc
    let mut handles = Vec::new();
    for users in split_users(cfg.users, cfg.threads) {
        let (cfg, body) = (cfg.clone(), body.clone());
        let (created, go, steady, collect, collected, exit, stats) =
            (created.clone(), go.clone(), steady.clone(), collect.clone(), collected.clone(), exit.clone(), stats.clone());
        handles.push(std::thread::spawn(move || {
            let host = Host::new(users.max(1), body);
            let t = Instant::now();
            let mut worker = W::new(&cfg, users, host.clone());
            for user in 0..users {
                exec_user(&mut worker, &host, user);
            }
            let create_ns = t.elapsed().as_nanos() as u64;
            let heap1 = worker.heap_bytes().unwrap_or(0);
            {
                let mut s = stats.lock().unwrap();
                s.0 += create_ns;
                s.1 += heap1;
            }
            created.wait();
            go.wait();
            for _ in 0..20 {
                for user in 0..users {
                    exec_user(&mut worker, &host, user);
                }
            }
            stats.lock().unwrap().2 += worker.heap_bytes().unwrap_or(0);
            steady.wait();
            collect.wait();
            worker.gc();
            stats.lock().unwrap().3 += worker.heap_bytes().unwrap_or(0);
            if users > 0 {
                if let Err(e) = validate::<W>(&cfg, &host, users - 1) {
                    die(&e);
                }
            }
            collected.wait();
            exit.wait();
            drop(worker);
        }));
    }
    created.wait();
    let rss_created = rss_bytes();
    go.wait();
    steady.wait();
    let rss_steady = rss_bytes();
    collect.wait();
    collected.wait();
    let rss_gc = rss_bytes();
    let peak = peak_rss_bytes();
    let (create_ns, heap1, heap2, heap_gc) = *stats.lock().unwrap();
    let per_user = |after: u64| after.saturating_sub(rss_before) as f64 / cfg.users as f64;
    let mut r = Report::new::<W>(cfg);
    r.num("rss_before_bytes", rss_before as f64);
    r.num("rss_created_bytes", rss_created as f64);
    r.num("rss_steady_bytes", rss_steady as f64);
    r.num("rss_after_gc_bytes", rss_gc as f64);
    r.num("peak_rss_bytes", peak as f64);
    r.num("rss_per_user_created_bytes", per_user(rss_created));
    r.num("rss_per_user_steady_bytes", per_user(rss_steady));
    r.num("heap_created_bytes", heap1 as f64);
    r.num("heap_steady_bytes", heap2 as f64);
    r.num("heap_after_gc_bytes", heap_gc as f64);
    // Wall time summed over threads, so this is per user regardless of the thread count.
    r.num("create_us_per_user", create_ns as f64 / 1e3 / cfg.users as f64);
    r.print();
    exit.wait();
    for h in handles {
        h.join().unwrap();
    }
}

/// Throughput: every thread runs its users back to back.
fn throughput<W: Worker>(cfg: &Config) {
    W::process_init(cfg);
    let body = glue_body();
    let stop = Arc::new(AtomicBool::new(false));
    let counters: Vec<Arc<AtomicU64>> = (0..cfg.threads).map(|_| Arc::new(AtomicU64::new(0))).collect();
    let ready = Arc::new(Barrier::new(cfg.threads + 1));
    let latencies = Arc::new(Mutex::new(Vec::<u32>::new()));
    let mut handles = Vec::new();
    for (index, users) in split_users(cfg.users, cfg.threads).into_iter().enumerate() {
        let users = users.max(1);
        let (cfg, body, stop, counter, ready, latencies) =
            (cfg.clone(), body.clone(), stop.clone(), counters[index].clone(), ready.clone(), latencies.clone());
        handles.push(std::thread::spawn(move || {
            let host = Host::new(users, body);
            let mut worker = W::new(&cfg, users, host.clone());
            ready.wait();
            let mut user = 0;
            while !stop.load(Ordering::Relaxed) {
                for _ in 0..32 {
                    exec_user(&mut worker, &host, user);
                    user = if user + 1 == users { 0 } else { user + 1 };
                }
                counter.fetch_add(32, Ordering::Relaxed);
            }
            if index == 0 {
                // Per-call times, measured after the throughput window so the clock reads
                // do not distort it.
                let mut samples = Vec::with_capacity(20_000);
                for _ in 0..20_000 {
                    let t = Instant::now();
                    exec_user(&mut worker, &host, user);
                    samples.push(t.elapsed().as_nanos().min(u32::MAX as u128) as u32);
                    user = if user + 1 == users { 0 } else { user + 1 };
                }
                *latencies.lock().unwrap() = samples;
            }
            if let Err(e) = validate::<W>(&cfg, &host, 0) {
                die(&e);
            }
        }));
    }
    ready.wait();
    std::thread::sleep(Duration::from_secs_f64(cfg.warmup));
    let total = |c: &[Arc<AtomicU64>]| c.iter().map(|c| c.load(Ordering::Relaxed)).sum::<u64>();
    let (n0, cpu0, t0) = (total(&counters), cpu_time_us(), Instant::now());
    std::thread::sleep(Duration::from_secs_f64(cfg.duration));
    let (n1, cpu1, wall) = (total(&counters), cpu_time_us(), t0.elapsed().as_secs_f64());
    let rss = rss_bytes();
    stop.store(true, Ordering::Relaxed);
    for h in handles {
        h.join().unwrap();
    }
    let execs = (n1 - n0) as f64;
    let mut samples = std::mem::take(&mut *latencies.lock().unwrap());
    samples.sort_unstable();
    let pct = |p: f64| samples.get(((samples.len() as f64 * p) as usize).min(samples.len().saturating_sub(1))).copied().unwrap_or(0) as f64;
    let mut r = Report::new::<W>(cfg);
    r.num("execs", execs);
    r.num("execs_per_s", execs / wall);
    r.num("ns_per_exec", wall * 1e9 * cfg.threads as f64 / execs);
    r.num("cpu_us_per_exec", (cpu1 - cpu0) as f64 / execs);
    r.num("p50_ns", pct(0.50));
    r.num("p99_ns", pct(0.99));
    r.num("rss_bytes", rss as f64);
    r.print();
}

/// Fixed load: every user runs the script once per second, spread over 10 ms ticks.
fn fixed<W: Worker>(cfg: &Config) {
    const TICKS: usize = 100;
    let tick = Duration::from_millis(10);
    W::process_init(cfg);
    let body = glue_body();
    let stop = Arc::new(AtomicBool::new(false));
    let counter = Arc::new(AtomicU64::new(0));
    let late_ticks = Arc::new(AtomicU64::new(0));
    let ready = Arc::new(Barrier::new(cfg.threads + 1));
    let mut handles = Vec::new();
    for (index, users) in split_users(cfg.users, cfg.threads).into_iter().enumerate() {
        let (cfg, body, stop, counter, late_ticks, ready) =
            (cfg.clone(), body.clone(), stop.clone(), counter.clone(), late_ticks.clone(), ready.clone());
        handles.push(std::thread::spawn(move || {
            let host = Host::new(users.max(1), body);
            let mut worker = W::new(&cfg, users, host.clone());
            // Slot s holds the users that run on tick s of every second.
            let slots: Vec<Vec<usize>> = (0..TICKS).map(|s| (0..users).filter(|u| u * TICKS / users.max(1) == s).collect()).collect();
            ready.wait();
            // Threads are offset within the tick so they do not all wake at the same instant.
            let start = Instant::now() + tick.mul_f64(index as f64 / cfg.threads as f64);
            let mut k: u32 = 0;
            while !stop.load(Ordering::Relaxed) {
                let due = start + tick * k;
                let now = Instant::now();
                if due > now {
                    std::thread::sleep(due - now);
                } else if now - due > tick {
                    late_ticks.fetch_add(1, Ordering::Relaxed);
                }
                let slot = &slots[k as usize % TICKS];
                for &user in slot {
                    exec_user(&mut worker, &host, user);
                }
                counter.fetch_add(slot.len() as u64, Ordering::Relaxed);
                k += 1;
            }
            if users > 0 {
                if let Err(e) = validate::<W>(&cfg, &host, 0) {
                    die(&e);
                }
            }
        }));
    }
    ready.wait();
    std::thread::sleep(Duration::from_secs_f64(cfg.warmup));
    let (n0, cpu0, late0, t0) = (counter.load(Ordering::Relaxed), cpu_time_us(), late_ticks.load(Ordering::Relaxed), Instant::now());
    std::thread::sleep(Duration::from_secs_f64(cfg.duration));
    let (n1, cpu1, late1, wall) = (counter.load(Ordering::Relaxed), cpu_time_us(), late_ticks.load(Ordering::Relaxed), t0.elapsed().as_secs_f64());
    let rss = rss_bytes();
    let peak = peak_rss_bytes();
    stop.store(true, Ordering::Relaxed);
    for h in handles {
        h.join().unwrap();
    }
    let execs = (n1 - n0) as f64;
    let mut r = Report::new::<W>(cfg);
    r.num("execs", execs);
    r.num("execs_per_s", execs / wall);
    r.num("cpu_us_per_exec", (cpu1 - cpu0) as f64 / execs);
    r.num("cpu_cores", (cpu1 - cpu0) as f64 / 1e6 / wall);
    r.num("late_ticks", (late1 - late0) as f64);
    r.num("rss_bytes", rss as f64);
    r.num("peak_rss_bytes", peak as f64);
    r.print();
}
