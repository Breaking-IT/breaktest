//! Browser support for browser flows: what `bt browser status` says is installed, and
//! `bt browser install` run for the user, its progress sent to the interface line by line.
//! Studio installs for the user only (`~/.bt/browser`): it does not ask for administrator
//! rights, so the machine-wide folder (`--system`) is the installers' and the command line's.

use serde::{Deserialize, Serialize};
use std::io::{BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};

/// How long a status is reused: opening a project and starting its validation right after
/// ask once.
const FRESH: Duration = Duration::from_secs(10);

#[derive(Default)]
pub struct Support {
    status: Mutex<Option<(Instant, Status)>>,
    install: Arc<Mutex<Option<Install>>>,
}

struct Install {
    child: Child,
    cancelled: bool,
}

/// One browser as status reports it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BrowserState {
    pub installed: bool,
    pub browser_version: Option<String>,
    pub revision: Option<String>,
    pub path: Option<String>,
    /// The browser folder it is in: `user`, `system` or `BT_BROWSER_DIR`.
    pub folder: Option<String>,
    /// What it takes on disk once installed.
    pub size_mb: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PackageState {
    pub installed: bool,
    pub version: Option<String>,
    pub path: Option<String>,
    /// `bundled`, `user`, `system` or `BT_BROWSER_DIR`.
    pub source: Option<String>,
    pub ignored: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NodeState {
    pub path: Option<String>,
    pub version: Option<String>,
    /// `BT_NODE`, `bundled` or `PATH`.
    pub source: Option<String>,
    pub required: Option<String>,
    pub error: Option<String>,
}

/// Browser servers elsewhere that runs use (`BT_BROWSER_ENDPOINT` in the environment Studio
/// gives the engine): how many, or why the value is not usable.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EndpointState {
    pub source: Option<String>,
    pub count: Option<u32>,
    pub error: Option<String>,
}

/// What the interface gets of `bt browser status --no-probe --format json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Status {
    pub playwright: String,
    /// A headless run would find everything it needs (no browser was started to check).
    pub ready: bool,
    /// What a headless run lacks, and what a headed one lacks, each naming the fix.
    pub missing: Option<String>,
    pub missing_headed: Option<String>,
    /// Where `bt browser install` installs for the user, and the machine-wide folder.
    pub root: String,
    pub system_root: Option<String>,
    pub package: PackageState,
    pub node: NodeState,
    pub headless: Option<BrowserState>,
    pub chromium: Option<BrowserState>,
    /// Set when runs use browser servers elsewhere: then `ready` holds whatever is installed.
    pub endpoint: Option<EndpointState>,
}

/// Reads the engine's status. It exits with failure when browser support is incomplete,
/// which is an answer too; only output that is not a status is an error.
pub fn parse_status(stdout: &[u8], stderr: &[u8]) -> Result<Status, String> {
    let value: serde_json::Value = serde_json::from_slice(stdout).map_err(|_| {
        let said = String::from_utf8_lossy(stderr);
        let said = said.trim();
        if said.contains("unrecognized subcommand") || said.contains("unexpected argument") {
            "this engine has no browser support: use a newer bt".to_owned()
        } else if said.is_empty() {
            "the engine gave no browser status".to_owned()
        } else {
            said.trim_start_matches("error: ").to_owned()
        }
    })?;
    let browser = |name: &str| {
        serde_json::from_value::<Option<BrowserState>>(value["browsers"][name].clone())
            .ok()
            .flatten()
    };
    Ok(Status {
        playwright: field(&value, "playwright"),
        ready: field(&value, "ready"),
        missing: field(&value, "missing"),
        missing_headed: field(&value, "missingHeaded"),
        root: field(&value, "root"),
        system_root: field(&value, "systemRoot"),
        package: field(&value, "package"),
        node: field(&value, "node"),
        headless: browser("chromium-headless-shell"),
        chromium: browser("chromium"),
        endpoint: field(&value, "endpoint"),
    })
}

/// A field of the status, its default when absent or of another shape.
fn field<T: serde::de::DeserializeOwned + Default>(value: &serde_json::Value, key: &str) -> T {
    serde_json::from_value(value[key].clone()).unwrap_or_default()
}

fn engine_command() -> Command {
    let mut command = Command::new(crate::engine());
    crate::agents::offer_node(&mut command);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Studio has no console of its own: without this, Windows opens one for the engine.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn read_status() -> Result<Status, String> {
    let engine = crate::engine();
    let output = engine_command()
        .args(["browser", "status", "--no-probe", "--format", "json"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot start the engine ({}): {e}", engine.display()))?;
    parse_status(&output.stdout, &output.stderr)
}

/// What is installed for browser flows. `fresh` asks the engine again; otherwise an answer
/// of the last few seconds is reused.
#[tauri::command]
pub async fn browser_status(support: State<'_, Support>, fresh: bool) -> Result<Status, String> {
    if !fresh
        && let Some((at, status)) = support.status.lock().unwrap().as_ref()
        && at.elapsed() < FRESH
    {
        return Ok(status.clone());
    }
    let status = tauri::async_runtime::spawn_blocking(read_status)
        .await
        .map_err(|e| e.to_string())??;
    *support.status.lock().unwrap() = Some((Instant::now(), status.clone()));
    Ok(status)
}

/// The lines of a stream, split at a carriage return too: Playwright's installer redraws its
/// progress bar with one when it writes to a terminal.
fn lines(stream: impl Read, mut each: impl FnMut(String)) {
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        let more = reader.read(&mut byte).is_ok_and(|n| n == 1);
        if !more || byte[0] == b'\n' || byte[0] == b'\r' {
            let text = String::from_utf8_lossy(&line).trim_end().to_owned();
            if !text.is_empty() {
                each(text);
            }
            line.clear();
            if !more {
                return;
            }
        } else {
            line.push(byte[0]);
        }
    }
}

/// bt's own message of a failed install: its `error:` line, else the last thing it said.
pub fn failure(lines: &[String]) -> String {
    lines
        .iter()
        .rev()
        .find_map(|line| line.strip_prefix("error: "))
        .or_else(|| lines.last().map(String::as_str))
        .unwrap_or("the install stopped without saying why")
        .to_owned()
}

/// Runs `bt browser install` for the user, with `--headless-only` when asked. Each line it
/// writes is a `browser-install` event `{type: "line", line}`; the end is one
/// `{type: "done", ok, cancelled, error}`.
#[tauri::command]
pub fn browser_install(
    app: AppHandle,
    support: State<'_, Support>,
    headless_only: bool,
) -> Result<(), String> {
    let mut slot = support.install.lock().unwrap();
    if slot.is_some() {
        return Err("browser support is already being installed".into());
    }
    let engine = crate::engine();
    let mut command = engine_command();
    command.args(["browser", "install"]);
    if headless_only {
        command.arg("--headless-only");
    }
    // Studio's install is the user's own: a BT_BROWSER_DIR of Studio's environment is kept,
    // the machine-wide folder is never written.
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Its own process group: cancelling stops Playwright's download helpers too.
        command.process_group(0);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("cannot start the engine ({}): {e}", engine.display()))?;
    let stdout = child.stdout.take().expect("stdout");
    let stderr = child.stderr.take().expect("stderr");
    *slot = Some(Install {
        child,
        cancelled: false,
    });
    drop(slot);
    *support.status.lock().unwrap() = None;
    let said = Arc::new(Mutex::new(Vec::<String>::new()));
    let reader = |stream: Box<dyn Read + Send>| {
        let (app, said) = (app.clone(), said.clone());
        std::thread::spawn(move || {
            lines(stream, |line| {
                let _ = app.emit(
                    "browser-install",
                    serde_json::json!({"type": "line", "line": line}),
                );
                said.lock().unwrap().push(line);
            })
        })
    };
    let readers = [reader(Box::new(stdout)), reader(Box::new(stderr))];
    let install = support.install.clone();
    std::thread::spawn(move || {
        for reader in readers {
            let _ = reader.join();
        }
        let ended = install.lock().unwrap().take();
        let (ok, cancelled) = match ended {
            Some(mut ended) => (
                ended.child.wait().is_ok_and(|status| status.success()),
                ended.cancelled,
            ),
            None => (false, false),
        };
        let error = (!ok && !cancelled).then(|| failure(&said.lock().unwrap()));
        let _ = app.emit(
            "browser-install",
            serde_json::json!({"type": "done", "ok": ok, "cancelled": cancelled, "error": error}),
        );
    });
    Ok(())
}

/// Stops a running install. What it downloaded so far stays; the next install resumes.
#[tauri::command]
pub fn browser_install_cancel(support: State<'_, Support>) {
    let mut slot = support.install.lock().unwrap();
    let Some(install) = slot.as_mut() else {
        return;
    };
    install.cancelled = true;
    let pid = install.child.id();
    #[cfg(unix)]
    // SAFETY: signals the process group the install was started in, which is its own.
    unsafe {
        libc::kill(-(pid as libc::pid_t), libc::SIGTERM);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // bt, Node and the download helpers below them.
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    let _ = install.child.kill();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_of_the_engine_is_read_whether_or_not_support_is_complete() {
        let missing = br#"{"playwright":"1.58.2","root":"/u/.bt/browser","systemRoot":"/opt/breaktest/browser",
            "package":{"path":"/app/runtime/playwright-core","version":"1.58.2","installed":true,"source":"bundled","ignored":null},
            "browsers":{"chromium-headless-shell":{"revision":"1208","browserVersion":"145.0","path":"/u/.bt/browser/ms-playwright/chromium_headless_shell-1208","installed":false,"folder":null,"sizeMb":190},
                        "chromium":{"revision":"1208","browserVersion":"145.0","path":"/x","installed":false,"folder":null,"sizeMb":330}},
            "node":{"path":"/app/runtime/node/bin/node","version":"v24.11.1","required":">=18","source":"bundled"},
            "installed":null,"missing":"Chromium's headless shell is not installed in /u/.bt/browser/ms-playwright: run `bt browser install`",
            "missingHeaded":"Chromium's headless shell is not installed","probe":null,"ready":false}"#;
        let status = parse_status(missing, b"").unwrap();
        assert!(!status.ready);
        assert!(status.missing.unwrap().contains("bt browser install"));
        assert_eq!(status.package.source.as_deref(), Some("bundled"));
        assert_eq!(status.node.source.as_deref(), Some("bundled"));
        let headless = status.headless.unwrap();
        assert_eq!((headless.installed, headless.size_mb), (false, Some(190)));
        assert_eq!(status.chromium.unwrap().size_mb, Some(330));
        assert_eq!(
            status.system_root.as_deref(),
            Some("/opt/breaktest/browser")
        );
        // Node missing, no package yet: what is known still comes through.
        let bare = br#"{"playwright":"1.58.2","root":"/u","package":{"path":"/u/p","version":null,"installed":false},
            "browsers":{"chromium-headless-shell":null,"chromium":null},
            "node":{"error":"Node.js was not found on PATH: ... set BT_NODE to its executable","required":null},
            "missing":"the browser is not installed","ready":false}"#;
        let status = parse_status(bare, b"").unwrap();
        assert!(status.node.error.unwrap().contains("BT_NODE"));
        assert_eq!(status.headless, None);
        assert!(!status.package.installed);
        assert_eq!(status.endpoint, None);
        // Browser servers elsewhere: ready with nothing installed.
        let external = br#"{"playwright":"1.58.2","root":"/u","package":{"installed":false},"browsers":{"chromium-headless-shell":null,"chromium":null},
            "node":{"error":"no Node"},"missing":"the browser is not installed","missingHeaded":"the browser is not installed",
            "endpoint":{"source":"BT_BROWSER_ENDPOINT","count":2},"ready":true}"#;
        let status = parse_status(external, b"").unwrap();
        assert!(status.ready);
        let endpoint = status.endpoint.unwrap();
        assert_eq!((endpoint.count, endpoint.error), (Some(2), None));
    }

    #[test]
    fn an_engine_without_browser_support_says_so() {
        let refused = parse_status(b"", b"error: unrecognized subcommand 'browser'\n").unwrap_err();
        assert!(refused.contains("newer bt"), "{refused}");
        let other = parse_status(b"", b"error: something broke\n").unwrap_err();
        assert_eq!(other, "something broke");
        assert!(parse_status(b"", b"").is_err());
    }

    #[test]
    fn progress_is_split_at_carriage_returns_and_the_error_line_is_the_failure() {
        let mut got = Vec::new();
        lines(
            &b"Installing into /u:\n|##   | 10% of 110 MiB\r|#### | 20% of 110 MiB\r\n\nerror: cannot download https://x: offline\n"[..],
            |line| got.push(line),
        );
        assert_eq!(
            got,
            [
                "Installing into /u:",
                "|##   | 10% of 110 MiB",
                "|#### | 20% of 110 MiB",
                "error: cannot download https://x: offline"
            ]
        );
        assert_eq!(failure(&got), "cannot download https://x: offline");
        assert_eq!(failure(&["Killed".into()]), "Killed");
        assert!(failure(&[]).contains("without saying why"));
    }
}
