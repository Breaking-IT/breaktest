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
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

#[derive(Clone, Default)]
pub struct Checker(Arc<Mutex<Option<Server>>>);

struct Server {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    engine: PathBuf,
    /// When the engine was built: a rebuilt engine replaces a server of the old one.
    built: Option<SystemTime>,
}

fn built(engine: &Path) -> Option<SystemTime> {
    std::fs::metadata(engine).and_then(|m| m.modified()).ok()
}

impl Server {
    fn start(engine: &Path) -> Result<Self, String> {
        let built = built(engine);
        let mut child = Command::new(engine)
            .arg("check-server")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("cannot start the engine ({}): {e}", engine.display()))?;
        Ok(Self {
            input: child.stdin.take().expect("stdin"),
            output: BufReader::new(child.stdout.take().expect("stdout")),
            child,
            engine: engine.to_owned(),
            built,
        })
    }

    fn ask(&mut self, request: &str) -> std::io::Result<String> {
        self.input.write_all(request.as_bytes())?;
        self.input.write_all(b"\n")?;
        self.input.flush()?;
        let mut reply = String::new();
        if self.output.read_line(&mut reply)? == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        Ok(reply)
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
        let mut server = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if server.is_none() {
            *server = Server::start(engine).ok();
        }
    }

    /// One request at a time, as the server answers them. A server that ended, or whose
    /// engine was rebuilt since, is replaced; a request that ends a server is asked once
    /// more of a new one.
    fn ask(&self, engine: &Path, request: &Request) -> Result<Reply<Box<RawValue>>, String> {
        let request = serde_json::to_string(request).map_err(|e| e.to_string())?;
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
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
            let reply = server
                .ask(&request)
                .map_err(|e| e.to_string())
                .and_then(|reply| serde_json::from_str(&reply).map_err(|e| e.to_string()));
            match reply {
                Ok(reply) => return Ok(reply),
                Err(error) => {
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
    pub fn diagnostics(
        &self,
        engine: &Path,
        plan: &Path,
        buffers: Buffers,
    ) -> Result<Box<RawValue>, String> {
        let reply = self.ask(
            engine,
            &Request {
                plan: plan.to_owned(),
                buffers,
                tests: false,
            },
        )?;
        match (reply.diagnostics, reply.error) {
            (Some(diagnostics), _) => Ok(diagnostics),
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
    use std::os::unix::fs::PermissionsExt;

    /// An engine that answers each request with a line of `reply`, and ends after `limit`
    /// requests (0: never). It notes each start in `starts`.
    fn engine(dir: &Path, reply: &str, limit: usize) -> PathBuf {
        let path = dir.join("bt");
        std::fs::write(
            &path,
            format!(
                "#!/bin/sh\necho started >> '{starts}'\nn=0\nwhile read -r line; do\n  n=$((n+1))\n  if [ {limit} -gt 0 ] && [ $n -gt {limit} ]; then exit 1; fi\n  echo '{reply}'\ndone\n",
                starts = dir.join("starts").display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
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
        std::fs::write(&silent, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&silent, std::fs::Permissions::from_mode(0o755)).unwrap();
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
            if wanted && (name.starts_with("bt-") || name == "v8") {
                found.push(name);
            }
        }
        found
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
