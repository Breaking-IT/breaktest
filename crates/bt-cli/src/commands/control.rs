//! Discovery and control of live load runs belonging to the current OS user.
//! The discovery file is private. Only the public run description goes to clients.
use super::{Format, failed};
use bt_live::{eprintln, println};
use clap::Subcommand;
use serde_json::{Value, json};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

#[derive(clap::Args)]
pub struct Control {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// List this user's running local load tests and their control IDs.
    List,
    /// Read the current state of a run.
    Status { id: String },
    /// Hold the workload schedule. Active users keep working.
    Pause { id: String },
    /// Continue the workload schedule.
    Resume { id: String },
    /// Request a graceful stop.
    Stop { id: String },
    /// Print a run's events as JSON lines, starting with what it did so far, until it ends.
    /// Takes the same lines on standard input as `bt run --control`.
    Follow {
        /// The control ID, or the ID of the run's stored result.
        id: String,
    },
}

impl Control {
    pub fn run(self, format: Format) -> ExitCode {
        let reply = match self.action {
            Action::List => list().map(Value::Array),
            Action::Status { id } => request(&id, "status"),
            Action::Pause { id } => request(&id, "pause"),
            Action::Resume { id } => request(&id, "resume"),
            Action::Stop { id } => request(&id, "stop"),
            Action::Follow { id } => {
                return follow(&id).unwrap_or_else(failed);
            }
        };
        let value = match reply {
            Ok(value) => value,
            Err(error) => return failed(error),
        };
        if format == Format::Json {
            println!("{value}");
        } else {
            let rows = value
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(std::slice::from_ref(&value));
            if rows.is_empty() {
                println!("No active local runs.");
            }
            for row in rows {
                println!(
                    "{}  {}  {}  {}  (PID {})",
                    row["id"].as_str().unwrap_or_default(),
                    row["state"].as_str().unwrap_or_default(),
                    row["project"].as_str().unwrap_or_default(),
                    row["test"].as_str().unwrap_or_default(),
                    row["pid"]
                );
            }
        }
        ExitCode::SUCCESS
    }
}

pub(super) struct Switch {
    pub pause: Arc<bt_engine::Pause>,
    stop: Arc<AtomicBool>,
    events: bool,
    /// A load run's acknowledgements, queued in order to a thread of their own. Applying a
    /// command then never waits on stdout or stderr, so `status` and `stop` answer even
    /// while whoever reads the run's output has stopped reading. A validation prints its
    /// own at once, as its acknowledgement must precede the first held step.
    printer: Mutex<Option<Printer>>,
}

struct Printer {
    lines: mpsc::Sender<Ack>,
    thread: std::thread::JoinHandle<()>,
}

enum Ack {
    /// An event line on stdout.
    Event(Value),
    /// A note on stderr, for a run without events.
    Note(&'static str),
}

impl Ack {
    fn print(self) {
        match self {
            Ack::Event(event) => println!("{event}"),
            Ack::Note(note) => eprintln!("{note}"),
        }
    }
}

impl Switch {
    pub fn new(stop: Arc<AtomicBool>, events: bool, validate: bool) -> Self {
        Self::with_output(stop, events, validate, Ack::print)
    }

    fn with_output(
        stop: Arc<AtomicBool>,
        events: bool,
        validate: bool,
        output: impl FnMut(Ack) + Send + 'static,
    ) -> Self {
        let printer = (!validate).then(|| {
            let (lines, queue) = mpsc::channel::<Ack>();
            let thread = std::thread::Builder::new()
                .name("bt-run-control-output".into())
                .spawn(move || queue.into_iter().for_each(output))
                .ok()?;
            Some(Printer { lines, thread })
        });
        Self {
            pause: Arc::default(),
            stop,
            events,
            printer: Mutex::new(printer.flatten()),
        }
    }

    pub fn apply(&self, action: &str, external: bool) -> io::Result<&'static str> {
        // The lock orders the changes and their acknowledgements; it is never held while
        // writing to an output that may block, except in a validation.
        let printer = self.printer.lock().unwrap();
        let say = |ack: Ack| match printer.as_ref() {
            Some(printer) => {
                let _ = printer.lines.send(ack);
            }
            None => ack.print(),
        };
        match action {
            "status" => {}
            "stop" => {
                let first = !self.stop.swap(true, Ordering::AcqRel);
                if first {
                    bt_live::publish(&json!({"type":"stopping"}));
                }
                if first && external {
                    say(if self.events {
                        Ack::Event(json!({"type":"stopping"}))
                    } else {
                        Ack::Note("Stop requested by bt control: active iterations drain.")
                    });
                }
            }
            "pause" | "resume" => {
                let paused = action == "pause";
                if !self.stop.load(Ordering::Acquire) && self.pause.is_paused() != paused {
                    bt_live::publish(&json!({"type":if paused {"paused"} else {"resumed"}}));
                    // In validation the acknowledgement precedes the first held step.
                    if self.events {
                        say(Ack::Event(
                            json!({"type":if paused {"paused"} else {"resumed"}}),
                        ));
                    } else if external {
                        say(Ack::Note(if paused {
                            "Paused by bt control: the workload schedule holds; active users continue."
                        } else {
                            "Resumed by bt control."
                        }));
                    }
                    self.pause.set(paused);
                }
            }
            _ => return Err(io::Error::other("unknown run control command")),
        }
        Ok(if self.stop.load(Ordering::Acquire) {
            "stopping"
        } else if self.pause.is_paused() {
            "paused"
        } else {
            "running"
        })
    }

    /// Prints the acknowledgements still queued, before the run's own last output. Later
    /// commands print theirs at once.
    pub fn flush(&self) {
        let printer = self.printer.lock().unwrap().take();
        if let Some(Printer { lines, thread }) = printer {
            drop(lines);
            let _ = thread.join();
        }
    }
}

fn root() -> io::Result<PathBuf> {
    if let Some(path) = std::env::var_os("BT_RUN_CONTROL_DIR") {
        let path = PathBuf::from(path);
        if !path.is_absolute() {
            return Err(io::Error::other("BT_RUN_CONTROL_DIR must be absolute"));
        }
        return Ok(path);
    }
    Ok(std::env::home_dir()
        .ok_or_else(|| io::Error::other("no home directory for run discovery"))?
        .join(".bt/runs"))
}

fn secret() -> io::Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(io::Error::other)?;
    Ok(hex::encode(bytes))
}

const TIMEOUT: Duration = Duration::from_secs(2);
/// Controllers served at once; a connection beyond them is closed unanswered.
const MAX_HANDLERS: usize = 8;

fn read_message(mut stream: &TcpStream, limit: usize) -> io::Result<Value> {
    let deadline = Instant::now() + TIMEOUT;
    let mut line = Vec::new();
    let mut buffer = [0; 1024];
    while line.len() < limit {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "run control timed out",
            ));
        }
        stream.set_read_timeout(Some(left))?;
        let capacity = buffer.len().min(limit - line.len());
        // Only the message is taken: what follows it is a run's events.
        let size = stream.peek(&mut buffer[..capacity])?;
        if size == 0 {
            break;
        }
        if let Some(end) = buffer[..size].iter().position(|&b| b == b'\n') {
            stream.read_exact(&mut buffer[..=end])?;
            line.extend_from_slice(&buffer[..end]);
            return Ok(serde_json::from_slice(&line)?);
        }
        stream.read_exact(&mut buffer[..size])?;
        line.extend_from_slice(&buffer[..size]);
    }
    Err(io::Error::other(
        "incomplete or oversized run control message",
    ))
}

pub(super) struct Registration {
    path: PathBuf,
    _lease: fs::File,
    address: SocketAddrV4,
    done: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Registration {
    /// `run` is the ID of the run's stored result; `queries` takes what a follower asks for
    /// beside pausing and stopping.
    pub fn start(
        plan: &Path,
        test: Option<&str>,
        run: Option<&str>,
        switch: Arc<Switch>,
        queries: Queries,
    ) -> io::Result<Self> {
        let root = root()?;
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.recursive(true).create(&root)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = fs::symlink_metadata(&root)?;
            if !meta.is_dir()
                || meta.uid() != unsafe { libc::geteuid() }
                || meta.mode() & 0o022 != 0
            {
                return Err(io::Error::other(
                    "run control directory must be owned by this user and writable only by them",
                ));
            }
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let token = secret()?;
        let id = secret()?;
        let info = json!({"id":id, "pid":std::process::id(), "project":bt_plan::load::resolve(plan).canonicalize()?.to_string_lossy(), "test":test, "run":run});
        let mut file = tempfile::NamedTempFile::new_in(&root)?;
        writeln!(file, "{}", json!({"token":token, "port":port}))?;
        // A shared lock permits reading the credentials. An exclusive lock can
        // succeed only once the owner exits, even after an unclean shutdown.
        file.as_file().lock_shared()?;
        let path = root.join(format!("bt-run-{id}.json"));
        let lease = file.persist_noclobber(&path).map_err(|e| e.error)?;
        let done = Arc::new(AtomicBool::new(false));
        let closing = done.clone();
        let info = Arc::new(info);
        let credential = Arc::new((id, token));
        let handlers = Arc::new(AtomicUsize::new(0));
        let worker = std::thread::Builder::new()
            .name("bt-run-control".into())
            .spawn(move || {
                for incoming in listener.incoming() {
                    if closing.load(Ordering::Acquire) {
                        break;
                    }
                    let stream = match incoming {
                        Ok(stream) => stream,
                        // A load test can briefly use up its descriptors. Keep the run
                        // controllable once some are free again.
                        Err(_) => {
                            std::thread::sleep(Duration::from_millis(100));
                            continue;
                        }
                    };
                    // Each connection gets its own thread, so a client that sends nothing
                    // cannot hold up the others before it is authenticated.
                    if handlers.fetch_add(1, Ordering::AcqRel) >= MAX_HANDLERS {
                        handlers.fetch_sub(1, Ordering::AcqRel);
                        continue;
                    }
                    let (info, queries, credential, switch, active) = (
                        info.clone(),
                        queries.clone(),
                        credential.clone(),
                        switch.clone(),
                        handlers.clone(),
                    );
                    let spawned = std::thread::Builder::new()
                        .name("bt-run-control-client".into())
                        .spawn(move || {
                            let follower = serve(stream, &info, &credential, &switch);
                            active.fetch_sub(1, Ordering::AcqRel);
                            if let Some((stream, follower)) = follower {
                                let _ = feed(stream, follower, switch, queries);
                            }
                        });
                    if spawned.is_err() {
                        handlers.fetch_sub(1, Ordering::AcqRel);
                    }
                }
            })?;
        Ok(Self {
            path,
            _lease: lease,
            address: SocketAddrV4::new(Ipv4Addr::LOCALHOST, port),
            done,
            worker: Some(worker),
        })
    }
}

type Queries = Arc<dyn Fn(&Value) + Send + Sync>;

/// Answers one controller: its action applied, then the run's description and state. One that
/// follows the run is given back with what to send it.
fn serve(
    mut stream: TcpStream,
    info: &Value,
    credential: &(String, String),
    switch: &Switch,
) -> Option<(TcpStream, bt_live::Follower)> {
    let reply = (|| -> io::Result<_> {
        stream.set_write_timeout(Some(TIMEOUT))?;
        let message = read_message(&stream, 1024)?;
        let (id, token) = credential;
        if message["id"].as_str() != Some(id.as_str())
            || message["token"].as_str() != Some(token.as_str())
        {
            return Err(io::Error::other("invalid run control credential"));
        }
        let action = message["action"].as_str().unwrap_or_default();
        let follower = (action == "follow")
            .then(bt_live::follow)
            .transpose()
            .map_err(io::Error::other)?;
        let action = if follower.is_some() { "status" } else { action };
        let state = switch.apply(action, true)?;
        let mut reply = info.clone();
        reply["state"] = state.into();
        Ok((reply, follower))
    })();
    match reply {
        Ok((reply, follower)) => {
            writeln!(stream, "{reply}").ok()?;
            Some((stream, follower?))
        }
        Err(e) => {
            let _ = writeln!(stream, "{}", json!({"error":e.to_string()}));
            None
        }
    }
}

/// Sends a follower the run so far and then all it tells, and takes its commands meanwhile.
fn feed(
    mut stream: TcpStream,
    follower: bt_live::Follower,
    switch: Arc<Switch>,
    queries: Queries,
) -> io::Result<()> {
    stream.set_read_timeout(None)?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let commands = stream.try_clone()?;
    std::thread::Builder::new()
        .name("bt-run-control-commands".into())
        .spawn(move || {
            for line in BufReader::new(commands).lines().map_while(Result::ok) {
                match line.trim() {
                    command @ ("stop" | "pause" | "resume") => {
                        let _ = switch.apply(command, true);
                    }
                    "kill" => kill_this_process(),
                    _ => {
                        if let Ok(value) = serde_json::from_str(&line) {
                            queries(&value);
                        }
                    }
                }
            }
        })?;
    writeln!(stream, "{{\"type\":\"attached\",\"run\":{}}}", follower.run)?;
    let sent = (|| {
        for line in follower {
            writeln!(stream, "{line}")?;
        }
        Ok(())
    })();
    // Also ends the thread that reads commands.
    let _ = stream.shutdown(std::net::Shutdown::Both);
    sent
}

/// A follower's force stop: ends the run at once, as Studio does with an engine it started.
fn kill_this_process() {
    #[cfg(unix)]
    unsafe {
        libc::kill(libc::getpid(), libc::SIGKILL);
    }
    #[cfg(not(unix))]
    std::process::abort();
}

/// Prints what the run `id` tells until it ends, passing on commands from standard input.
/// Exits as the run does.
fn follow(id: &str) -> io::Result<ExitCode> {
    let (stream, _) = if is_control_id(id) {
        connect(id, "follow")?
    } else {
        let rows = list()?;
        let row = rows.iter().find(|row| row["run"].as_str() == Some(id));
        let id = row.and_then(|row| row["id"].as_str()).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("no running test on this computer writes result {id}"),
            )
        })?;
        connect(id, "follow")?
    };
    stream.set_read_timeout(None)?;
    let mut commands = stream.try_clone()?;
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if writeln!(commands, "{line}").is_err() {
                break;
            }
        }
    });
    for line in BufReader::new(stream).lines() {
        let line = line?;
        // Log lines and the exit are for this process to repeat; the rest is passed on.
        if line.starts_with("{\"type\":\"line\"") || line.starts_with("{\"type\":\"exit\"") {
            let message: Value = serde_json::from_str(&line)?;
            if message["type"] == "exit" {
                return Ok(ExitCode::from(message["code"].as_u64().unwrap_or(1) as u8));
            }
            eprintln!("{}", message["line"].as_str().unwrap_or_default());
        } else {
            // Without a reader there is no reason to go on.
            writeln!(io::stdout().lock(), "{line}")?;
        }
    }
    Err(io::Error::other("the connection to the run was lost"))
}

impl Drop for Registration {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        self.done.store(true, Ordering::Release);
        // Wake the accept loop. If that fails (no descriptors left), leave the thread
        // waiting rather than hang the run's exit on it.
        let woken = TcpStream::connect_timeout(&self.address.into(), Duration::from_secs(1));
        if let Some(worker) = self.worker.take()
            && woken.is_ok()
        {
            let _ = worker.join();
        }
    }
}

fn is_control_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn request(id: &str, action: &str) -> io::Result<Value> {
    connect(id, action).map(|(_, reply)| reply)
}

/// Sends `action` to a run: the connection, and the run's description and state.
fn connect(id: &str, action: &str) -> io::Result<(TcpStream, Value)> {
    if !is_control_id(id) {
        return Err(io::Error::other("invalid run ID (see bt control list)"));
    }
    let file = root()?.join(format!("bt-run-{id}.json"));
    let mut lease = fs::File::open(&file)
        .map_err(|e| io::Error::new(e.kind(), format!("cannot find run {id}: {e}")))?;
    match lease.try_lock() {
        Ok(()) => {
            let _ = fs::remove_file(&file);
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("run {id} has ended"),
            ));
        }
        Err(fs::TryLockError::WouldBlock) => {}
        Err(fs::TryLockError::Error(e)) => return Err(e),
    }
    let mut bytes = Vec::new();
    (&mut lease).take(1024).read_to_end(&mut bytes)?;
    let record: Value = serde_json::from_slice(&bytes)?;
    let port = record["port"]
        .as_u64()
        .and_then(|n| u16::try_from(n).ok())
        .ok_or_else(|| io::Error::other("invalid run control port"))?;
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
    let mut stream = TcpStream::connect_timeout(&address.into(), TIMEOUT)?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    writeln!(
        stream,
        "{}",
        json!({"id":id,"token":record["token"],"action":action})
    )?;
    let reply = read_message(&stream, 131072)?;
    if reply["id"].as_str() != Some(id) {
        return Err(io::Error::other(match reply["error"].as_str() {
            Some(error) => format!("the run refused: {error}"),
            None => "run is unavailable or its control credential was rejected".into(),
        }));
    }
    Ok((stream, reply))
}

fn list() -> io::Result<Vec<Value>> {
    let entries = match fs::read_dir(root()?) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        other => other?,
    };
    let mut rows = Vec::new();
    for entry in entries {
        let name = entry?.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|s| s.strip_prefix("bt-run-")?.strip_suffix(".json"))
        else {
            continue;
        };
        match request(id, "status") {
            Ok(row) => rows.push(row),
            // It ended since the directory was read, or before.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            // Still running, but it did not answer: say so rather than leave it out unseen.
            Err(e) => eprintln!("warning: run {id} did not answer: {e}"),
        }
    }
    rows.sort_by_key(|row| row["pid"].as_u64());
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With its output stalled, a load run still takes and answers every command.
    #[test]
    fn commands_do_not_wait_on_stalled_output() {
        let (release, stalled) = mpsc::channel::<()>();
        let stalled = Mutex::new(stalled);
        let (printed, seen) = mpsc::channel();
        let switch = Switch::with_output(Arc::default(), true, false, move |ack| {
            let _ = stalled.lock().unwrap().recv();
            if let Ack::Event(event) = ack {
                let _ = printed.send(event["type"].as_str().unwrap_or_default().to_owned());
            }
        });
        let started = Instant::now();
        for (action, state) in [
            ("pause", "paused"),
            ("resume", "running"),
            ("pause", "paused"),
            ("status", "paused"),
            ("stop", "stopping"),
        ] {
            assert_eq!(switch.apply(action, true).unwrap(), state);
        }
        assert!(started.elapsed() < Duration::from_millis(500));
        drop(release);
        switch.flush();
        assert_eq!(
            seen.try_iter().collect::<Vec<_>>(),
            ["paused", "resumed", "paused", "stopping"]
        );
    }
}
