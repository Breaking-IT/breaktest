//! The project check. Evaluating a configuration needs V8, which the `bt` engine has and
//! Studio does not: Studio keeps one `bt check-server` running and asks it
//! (`bt_plan::check_server`). That process keeps V8 and the parsed modules of the last check,
//! so a check after an edit costs what it did inside Studio; the diagnostics reach the
//! interface as the engine wrote them.

use bt_plan::Buffers;
use bt_plan::check_server::{Reply, Request};
use serde_json::value::RawValue;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// How long a check may take before its server counts as stuck. A check of a 9,000-request
/// project takes about two seconds, and evaluating a configuration stops itself after five.
const DEADLINE: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct Checker {
    server: Arc<Mutex<Option<Server>>>,
    deadline: Duration,
}

impl Default for Checker {
    fn default() -> Self {
        Self {
            server: Arc::default(),
            deadline: DEADLINE,
        }
    }
}

struct Server {
    child: Child,
    /// Requests go to a thread of the server's own that writes them and reads the replies,
    /// so a caller waits for a reply only as long as the deadline, whatever holds the pipes.
    requests: mpsc::Sender<String>,
    replies: mpsc::Receiver<std::io::Result<String>>,
    engine: PathBuf,
    /// When the engine was built: a rebuilt engine replaces a server of the old one.
    built: Option<SystemTime>,
}

/// A check's reply as the interface gets it: the diagnostics as the engine wrote them, and
/// the flows and tests that drive a browser (empty lists without any; absent when the
/// configuration did not resolve, so which flows drive one is not known).
#[derive(serde::Serialize)]
pub struct Checked {
    pub diagnostics: Box<RawValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub browser: Option<bt_plan::check_server::BrowserUse>,
}

/// Why a server gave no reply.
enum Unanswered {
    /// Not within the deadline.
    Late,
    Failed(String),
}

fn built(engine: &Path) -> Option<SystemTime> {
    std::fs::metadata(engine).and_then(|m| m.modified()).ok()
}

fn exchange(
    input: &mut ChildStdin,
    output: &mut BufReader<ChildStdout>,
    request: &str,
) -> std::io::Result<String> {
    input.write_all(request.as_bytes())?;
    input.write_all(b"\n")?;
    input.flush()?;
    let mut reply = String::new();
    if output.read_line(&mut reply)? == 0 {
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    Ok(reply)
}

impl Server {
    fn start(engine: &Path) -> Result<Self, String> {
        let built = built(engine);
        let mut command = Command::new(engine);
        command
            .arg("check-server")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        // Without it Windows opens a console that stays as long as Studio runs.
        crate::engine::without_console(&mut command);
        let mut child = command
            .spawn()
            .map_err(|e| format!("cannot start the engine ({}): {e}", engine.display()))?;
        let mut input = child.stdin.take().expect("stdin");
        let mut output = BufReader::new(child.stdout.take().expect("stdout"));
        let (requests, waiting) = mpsc::channel::<String>();
        let (answers, replies) = mpsc::channel();
        // Ends with the server's pipes, or when the server is dropped. Only a pipe held open
        // by a process the engine left behind keeps it waiting, and then nothing waits on it.
        std::thread::spawn(move || {
            for request in waiting {
                let reply = exchange(&mut input, &mut output, &request);
                let failed = reply.is_err();
                if answers.send(reply).is_err() || failed {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            requests,
            replies,
            engine: engine.to_owned(),
            built,
        })
    }

    fn ask(&mut self, request: &str, deadline: Duration) -> Result<String, Unanswered> {
        let stopped = || Unanswered::Failed("the server stopped".into());
        self.requests
            .send(request.to_owned())
            .map_err(|_| stopped())?;
        match self.replies.recv_timeout(deadline) {
            Ok(reply) => reply.map_err(|e| Unanswered::Failed(e.to_string())),
            Err(RecvTimeoutError::Timeout) => Err(Unanswered::Late),
            Err(RecvTimeoutError::Disconnected) => Err(stopped()),
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // The server also ends by itself when Studio does: its input closes.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Checker {
    /// Starts the server ahead of the first check, so that one does not wait for the engine
    /// to launch.
    pub fn warm(&self, engine: &Path) {
        let mut server = self.server.lock().unwrap_or_else(|e| e.into_inner());
        if server.is_none() {
            *server = Server::start(engine).ok();
        }
    }

    /// One request at a time, as the server answers them. A server that ended, or whose
    /// engine was rebuilt since, is replaced; a request that ends a server is asked once
    /// more of a new one. A server that does not answer within the deadline is ended, and the
    /// request fails without asking another (it would wait as long): the next request starts
    /// a new server.
    fn ask(&self, engine: &Path, request: &Request) -> Result<Reply<Box<RawValue>>, String> {
        let request = serde_json::to_string(request).map_err(|e| e.to_string())?;
        let mut slot = self.server.lock().unwrap_or_else(|e| e.into_inner());
        let mut stopped = String::new();
        for _ in 0..2 {
            if slot
                .as_ref()
                .is_some_and(|server| server.engine != engine || server.built != built(engine))
            {
                *slot = None;
            }
            let server = match slot.as_mut() {
                Some(server) => server,
                None => slot.insert(Server::start(engine)?),
            };
            let reply = server.ask(&request, self.deadline).and_then(|reply| {
                serde_json::from_str(&reply).map_err(|e| Unanswered::Failed(e.to_string()))
            });
            match reply {
                Ok(reply) => return Ok(reply),
                Err(Unanswered::Late) => {
                    *slot = None;
                    return Err(format!(
                        "the engine's project check did not answer within {:?} ({})",
                        self.deadline,
                        engine.display()
                    ));
                }
                Err(Unanswered::Failed(error)) => {
                    *slot = None;
                    stopped = error;
                }
            }
        }
        Err(format!(
            "the engine's project check stopped ({}): {stopped}",
            engine.display()
        ))
    }

    /// Every diagnostic of the project at `plan` with the unsaved `buffers`, static and of
    /// its evaluated configuration: the JSON of `bt_check::diagnostics`.
    #[cfg(all(test, unix))]
    pub fn diagnostics(
        &self,
        engine: &Path,
        plan: &Path,
        buffers: Buffers,
    ) -> Result<Box<RawValue>, String> {
        self.check(engine, plan, buffers)
            .map(|checked| checked.diagnostics)
    }

    /// The diagnostics, and which flows and tests drive a browser.
    pub fn check(&self, engine: &Path, plan: &Path, buffers: Buffers) -> Result<Checked, String> {
        let reply = self.ask(
            engine,
            &Request {
                plan: plan.to_owned(),
                buffers,
                tests: false,
            },
        )?;
        match (reply.diagnostics, reply.error) {
            (Some(diagnostics), _) => Ok(Checked {
                diagnostics,
                browser: reply.browser,
            }),
            (None, Some(error)) => Err(error),
            (None, None) => Err("the engine's project check gave no diagnostics".into()),
        }
    }

    /// The names of the tests the configuration at `plan` resolves to: `bt_check::test_names`.
    pub fn test_names(
        &self,
        engine: &Path,
        plan: &Path,
        buffers: Buffers,
    ) -> Result<Vec<String>, String> {
        let reply = self.ask(
            engine,
            &Request {
                plan: plan.to_owned(),
                buffers,
                tests: true,
            },
        )?;
        match (reply.tests, reply.error) {
            (Some(tests), _) => Ok(tests),
            (None, Some(error)) => Err(error),
            (None, None) => Err("the engine's project check gave no tests".into()),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// An engine that answers each request with a line of `reply`, and ends after `limit`
    /// requests (0: never). It notes each start in `starts`.
    fn engine(dir: &Path, reply: &str, limit: usize) -> PathBuf {
        let path = dir.join("bt");
        bt_test_support::write_script(
            &path,
            &format!(
                "#!/bin/sh\necho started >> '{starts}'\nn=0\nwhile read -r line; do\n  n=$((n+1))\n  if [ {limit} -gt 0 ] && [ $n -gt {limit} ]; then exit 1; fi\n  echo '{reply}'\ndone\n",
                starts = dir.join("starts").display(),
            ),
        );
        path
    }

    /// An engine running `body` as its check server.
    fn script(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join("bt");
        bt_test_support::write_script(&path, &format!("#!/bin/sh\n{body}\n"));
        path
    }

    fn within(deadline: Duration) -> Checker {
        Checker {
            deadline,
            ..Checker::default()
        }
    }

    fn starts(dir: &Path) -> usize {
        std::fs::read_to_string(dir.join("starts"))
            .unwrap_or_default()
            .lines()
            .count()
    }

    #[test]
    fn diagnostics_come_as_the_engine_wrote_them_from_one_server() {
        let dir = tempfile::tempdir().unwrap();
        // Spacing and field order are the engine's: nothing is parsed and written again.
        let written = r#"[{"severity":"error", "code":"ts-config","line":3,"message":"é"}]"#;
        let engine = engine(dir.path(), &format!(r#"{{"diagnostics":{written}}}"#), 0);
        let checker = Checker::default();
        checker.warm(&engine);
        for _ in 0..3 {
            let found = checker
                .diagnostics(&engine, Path::new("/p/breaktest.config.ts"), Buffers::new())
                .unwrap();
            assert_eq!(found.get(), written);
        }
        assert_eq!(starts(dir.path()), 1);
    }

    #[test]
    fn an_ended_server_is_replaced_and_asked_again() {
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(dir.path(), r#"{"tests":["smoke","load"]}"#, 1);
        let checker = Checker::default();
        let plan = Path::new("/p/breaktest.config.ts");
        for _ in 0..3 {
            assert_eq!(
                checker.test_names(&engine, plan, Buffers::new()).unwrap(),
                ["smoke", "load"]
            );
        }
        // The first answered one request; each later request ended a server and started one.
        assert_eq!(starts(dir.path()), 3);
    }

    #[test]
    fn a_rebuilt_engine_replaces_its_server() {
        let dir = tempfile::tempdir().unwrap();
        let path = engine(dir.path(), r#"{"tests":["old"]}"#, 0);
        let checker = Checker::default();
        let plan = Path::new("/p/breaktest.config.ts");
        assert_eq!(
            checker.test_names(&path, plan, Buffers::new()).unwrap(),
            ["old"]
        );
        engine(dir.path(), r#"{"tests":["new"]}"#, 0);
        let later = SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert_eq!(
            checker.test_names(&path, plan, Buffers::new()).unwrap(),
            ["new"]
        );
    }

    #[test]
    fn a_server_that_stops_answering_is_ended_and_the_next_check_starts_another() {
        let dir = tempfile::tempdir().unwrap();
        let starts_file = dir.path().join("starts");
        // Reads every request and answers none.
        let engine = script(
            dir.path(),
            &format!(
                "echo started >> '{}'\nwhile read -r line; do :; done",
                starts_file.display()
            ),
        );
        let checker = within(Duration::from_millis(300));
        let plan = Path::new("/p/breaktest.config.ts");
        for started in 1..=2 {
            let begun = std::time::Instant::now();
            let error = checker
                .diagnostics(&engine, plan, Buffers::new())
                .unwrap_err();
            assert!(error.contains("did not answer within 300ms"), "{error}");
            assert!(begun.elapsed() < Duration::from_secs(5));
            // Not asked again of a new server: that would wait as long once more.
            assert_eq!(starts(dir.path()), started);
        }
    }

    #[test]
    fn a_request_the_server_never_reads_ends_at_the_deadline() {
        let dir = tempfile::tempdir().unwrap();
        // Never reads its input, which fills up before the request is written.
        let engine = script(dir.path(), "exec sleep 60");
        let checker = within(Duration::from_millis(300));
        let plan = PathBuf::from("/p/breaktest.config.ts");
        let buffers = Buffers::from([(plan.clone(), "x".repeat(4 * 1024 * 1024))]);
        let begun = std::time::Instant::now();
        let error = checker.diagnostics(&engine, &plan, buffers).unwrap_err();
        assert!(error.contains("did not answer within 300ms"), "{error}");
        assert!(begun.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_server_whose_leftover_process_holds_the_pipes_still_ends_at_the_deadline() {
        let dir = tempfile::tempdir().unwrap();
        // A wrapper: killing it leaves its child, which keeps the server's output open.
        let engine = script(dir.path(), "sleep 10 &\nwait");
        let checker = within(Duration::from_millis(300));
        let plan = Path::new("/p/breaktest.config.ts");
        let begun = std::time::Instant::now();
        let error = checker
            .diagnostics(&engine, plan, Buffers::new())
            .unwrap_err();
        assert!(error.contains("did not answer within 300ms"), "{error}");
        assert!(begun.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn errors_are_the_engines_or_say_that_it_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let plan = Path::new("/p/breaktest.config.ts");
        let refused = engine(
            dir.path(),
            r#"{"error":"a.ts:1:1: error: no [ts-config]"}"#,
            0,
        );
        let checker = Checker::default();
        assert_eq!(
            checker.test_names(&refused, plan, Buffers::new()),
            Err("a.ts:1:1: error: no [ts-config]".into())
        );
        let other = tempfile::tempdir().unwrap();
        let silent = other.path().join("bt");
        bt_test_support::write_script(&silent, "#!/bin/sh\nexit 0\n");
        let error = checker
            .diagnostics(&silent, plan, Buffers::new())
            .unwrap_err();
        assert!(
            error.starts_with("the engine's project check stopped"),
            "{error}"
        );
        let missing = other.path().join("absent");
        let error = checker
            .diagnostics(&missing, plan, Buffers::new())
            .unwrap_err();
        assert!(error.starts_with("cannot start the engine"), "{error}");
    }
}

#[cfg(test)]
mod dependencies {
    use std::collections::BTreeSet;
    use std::path::Path;

    /// The workspace crates and `v8` among what a manifest's program depends on (not its
    /// tests or its build script).
    fn dependencies(manifest: &str) -> Vec<String> {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../crates");
        let mut section = "";
        let mut found = Vec::new();
        for line in manifest.lines().map(str::trim) {
            if line.starts_with('[') {
                section = line;
                continue;
            }
            let wanted = section == "[dependencies]"
                || (section.starts_with("[target.") && section.ends_with(".dependencies]"));
            let name = line
                .split(['=', '.', ' '])
                .next()
                .unwrap_or_default()
                .to_owned();
            // External crates such as bt-ingest share our prefix. Walk only
            // workspace manifests and always flag the engine and V8.
            let local = name.starts_with("bt-") && crates.join(&name).join("Cargo.toml").is_file();
            if wanted && (local || name == "bt-engine" || name == "v8") {
                found.push(name);
            }
        }
        found
    }

    #[test]
    fn external_codec_does_not_hide_workspace_or_forbidden_dependencies() {
        let manifest = r#"
[dependencies]
bt-ingest = "=0.1.0"
bt-external.workspace = true
bt-other = { git="https://example.test/other" }
bt-plan.workspace = true
bt-engine = { git = "https://example.test/engine" }
[target.'cfg(unix)'.dependencies]
v8 = "1"
"#;
        assert_eq!(dependencies(manifest), ["bt-plan", "bt-engine", "v8"]);
    }

    #[test]
    fn studio_is_built_without_the_engine_and_its_v8() {
        // V8 is most of the engine's size. Studio leaves evaluating configurations to the
        // `bt` process (see this module), so nothing it is built from may bring V8 back.
        let studio = Path::new(env!("CARGO_MANIFEST_DIR"));
        let crates = studio.join("../../../crates");
        let read = |manifest: &Path| {
            std::fs::read_to_string(manifest)
                .unwrap_or_else(|e| panic!("{}: {e}", manifest.display()))
        };
        let mut pending = dependencies(&read(&studio.join("Cargo.toml")));
        assert!(pending.contains(&"bt-plan".to_owned()), "{pending:?}");
        let mut seen = BTreeSet::new();
        while let Some(name) = pending.pop() {
            assert!(
                name != "v8" && name != "bt-engine",
                "Studio depends on {name}, through {seen:?}"
            );
            if seen.insert(name.clone()) {
                pending.extend(dependencies(&read(&crates.join(&name).join("Cargo.toml"))));
            }
        }
        // The walk reads manifests as the engine's own names its V8.
        assert!(dependencies(&read(&crates.join("bt-engine/Cargo.toml"))).contains(&"v8".into()));
    }
}
