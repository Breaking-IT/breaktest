use serde::Deserialize;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Command,
    sync::{LazyLock, OnceLock},
};

#[derive(Deserialize)]
pub struct Agent {
    pub id: String,
    pub label: String,
    commands: Vec<String>,
    #[serde(default)]
    pub translation: bool,
    /// The CLI reads further user messages while a turn runs (Claude Code's stream-json input),
    /// so the chat can send into the running turn instead of queueing the next one.
    #[serde(default, rename = "followUp")]
    pub follow_up: bool,
}

pub static AGENTS: LazyLock<Vec<Agent>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../src/lib/agents.json")).expect("valid agent catalog")
});

pub fn find(id: &str) -> Option<&'static Agent> {
    AGENTS.iter().find(|agent| agent.id == id)
}

fn runnable(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    meta.is_file()
}

// Finder launches GUI apps without the PATH set by the user's shell.
#[cfg(target_os = "macos")]
fn shell_path() -> Option<OsString> {
    use std::{
        os::unix::ffi::OsStringExt,
        process::Stdio,
        time::{Duration, Instant},
    };

    let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/zsh".into());
    let output = tempfile::NamedTempFile::new().ok()?;
    // Keep startup banners out of PATH. printenv also works with non-POSIX shells.
    let mut child = Command::new(shell)
        .args(["-ilc", r#"/usr/bin/printenv PATH > "$BT_STUDIO_PATH_FILE""#])
        .env("BT_STUDIO_PATH_FILE", output.path())
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let Some(status) = child.try_wait().ok()? {
            if !status.success() {
                return None;
            }
            let mut bytes = std::fs::read(output.path()).ok()?;
            if bytes.last() == Some(&b'\n') {
                bytes.pop();
            }
            return Some(OsString::from_vec(bytes));
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

static AGENT_PATH: LazyLock<OsString> = LazyLock::new(|| {
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    #[cfg(target_os = "macos")]
    {
        let mut dirs: Vec<_> = std::env::split_paths(&inherited)
            .filter(|p| p.is_absolute())
            .collect();
        let shell = shell_path().unwrap_or_default();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        for dir in std::env::split_paths(&shell)
            .chain(home.iter().map(|h| h.join(".local/bin")))
            .chain(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from))
        {
            if dir.is_absolute() && !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        std::env::join_paths(dirs).unwrap_or(inherited)
    }
    #[cfg(not(target_os = "macos"))]
    inherited
});

/// The first runnable `name` in the directories of `path`.
fn find_in(path: &std::ffi::OsStr, name: &str) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|candidate| runnable(candidate))
}

pub fn tool_path(name: &str) -> Option<PathBuf> {
    find_in(
        &AGENT_PATH,
        &format!("{name}{}", std::env::consts::EXE_SUFFIX),
    )
}

/// Node for the engine's browser flows, found on the PATH of the user's login shell: Studio
/// opened from Finder has only the system's PATH, and the `bt` it starts would not find it.
static NODE: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Looks for Node on a thread of its own: the login shell can take seconds.
pub fn find_node_soon() {
    std::thread::spawn(|| {
        NODE.get_or_init(|| find_in(&AGENT_PATH, if cfg!(windows) { "node.exe" } else { "node" }));
    });
}

/// What Node the engine is offered: none when the user's environment sets `BT_NODE` (`set`),
/// and none until the lookup has finished, so a start never waits for it (bt then looks on its
/// PATH).
pub fn node_for_engine(set: Option<&std::ffi::OsStr>) -> Option<&'static Path> {
    if set.is_some_and(|value| !value.is_empty()) {
        return None;
    }
    NODE.get()?.as_deref()
}

/// Offers the engine the Node found for browser flows: its folder goes first on the engine's
/// PATH. Not as `BT_NODE`, which bt prefers to everything: a packaged bt uses the Node it ships
/// with before any on PATH, and the user's own `BT_NODE` still wins.
pub fn offer_node(command: &mut Command) {
    let Some(dir) = node_for_engine(std::env::var_os("BT_NODE").as_deref()).and_then(Path::parent)
    else {
        return;
    };
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let dirs = std::iter::once(dir.to_owned()).chain(std::env::split_paths(&inherited));
    if let Ok(path) = std::env::join_paths(dirs) {
        command.env("PATH", path);
    }
}

pub fn command(executable: &Path) -> Command {
    let mut command = Command::new(executable);
    command.env("PATH", &*AGENT_PATH);
    crate::engine::without_console(&mut command);
    command
}

impl Agent {
    pub fn executable(&self) -> Option<PathBuf> {
        self.executable_in(&AGENT_PATH)
    }

    fn executable_in(&self, path: &std::ffi::OsStr) -> Option<PathBuf> {
        for name in &self.commands {
            for dir in std::env::split_paths(path).filter(|p| p.is_absolute()) {
                let candidate = dir.join(name);
                if !runnable(&candidate) {
                    continue;
                }
                // Both the Antigravity editor and CLI install an agy launcher.
                // "agent" alone is also ambiguous unless its help identifies Cursor.
                let marker = match name.as_str() {
                    "agy" => "--output-format",
                    "agent" => "Cursor Agent",
                    _ => return Some(candidate),
                };
                if command(&candidate).arg("--help").output().is_ok_and(|out| {
                    out.status.success()
                        && (String::from_utf8_lossy(&out.stdout).contains(marker)
                            || String::from_utf8_lossy(&out.stderr).contains(marker))
                }) {
                    return Some(candidate);
                }
            }
        }
        None
    }
}

#[cfg(all(test, unix))]
mod node_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn node_is_the_first_runnable_one_on_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let (first, second) = (dir.path().join("first"), dir.path().join("second"));
        for folder in [&first, &second] {
            std::fs::create_dir(folder).unwrap();
            std::fs::write(folder.join("node"), "#!/bin/sh\n").unwrap();
        }
        // Not executable: passed over.
        std::fs::set_permissions(first.join("node"), std::fs::Permissions::from_mode(0o644))
            .unwrap();
        std::fs::set_permissions(second.join("node"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        let path = std::env::join_paths([
            "relative".into(),
            dir.path().join("none"),
            first.clone(),
            second.clone(),
        ])
        .unwrap();
        assert_eq!(find_in(&path, "node"), Some(second.join("node")));
        assert_eq!(
            find_in(&std::env::join_paths([first]).unwrap(), "node"),
            None
        );
        assert_eq!(find_in(std::ffi::OsStr::new(""), "node"), None);
    }

    #[test]
    fn the_users_own_bt_node_wins() {
        // Whatever the lookup found, a BT_NODE of the user's environment is left as it is.
        assert_eq!(
            node_for_engine(Some(std::ffi::OsStr::new("/opt/node/bin/node"))),
            None
        );
        // An empty one counts as unset: then what the lookup found, which is the same as
        // without one.
        assert_eq!(
            node_for_engine(Some(std::ffi::OsStr::new(""))),
            node_for_engine(None)
        );
    }

    #[test]
    fn agy_help_on_stderr_is_discovered() {
        let dir = tempfile::tempdir().unwrap();
        let editor = dir.path().join("editor");
        let failing = dir.path().join("failing");
        let cli = dir.path().join("cli");
        for folder in [&editor, &failing, &cli] {
            std::fs::create_dir(folder).unwrap();
        }
        bt_test_support::write_script(
            &editor.join("agy"),
            "#!/bin/sh\necho 'Antigravity Editor'\n",
        );
        bt_test_support::write_script(
            &failing.join("agy"),
            "#!/bin/sh\necho '--output-format' >&2\nexit 1\n",
        );
        bt_test_support::write_script(
            &cli.join("agy"),
            "#!/bin/sh\necho 'Usage of agy:\n  --output-format' >&2\n",
        );

        let antigravity = find("antigravity").unwrap();
        let path = std::env::join_paths([&editor, &failing, &cli]).unwrap();
        assert_eq!(antigravity.executable_in(&path), Some(cli.join("agy")));

        let no_cli = std::env::join_paths([&editor, &failing]).unwrap();
        assert_eq!(antigravity.executable_in(&no_cli), None);
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn finder_launch_discovers_and_runs_shell_installed_agent() {
        // Use a fresh process so the cached PATH and shell environment are isolated.
        if let Some(bin) = std::env::var_os("BT_TEST_AGENT_BIN") {
            let cli = find("antigravity").unwrap().executable().unwrap();
            assert_eq!(cli, Path::new(&bin).join("agy"));
            let output = command(&cli).output().unwrap();
            assert!(output.status.success());
            assert_eq!(output.stdout, b"ready\n");
            return;
        }
        let home = tempfile::tempdir().unwrap();
        let bin = home.path().join("custom bin");
        std::fs::create_dir(&bin).unwrap();
        std::fs::write(
            home.path().join(".zshrc"),
            "echo 'startup banner'\nexport PATH=\"$BT_TEST_AGENT_BIN:$PATH\"\n",
        )
        .unwrap();
        for (name, script) in [
            ("agy", "#!/usr/bin/env mock-runtime\n"),
            (
                "mock-runtime",
                "#!/bin/sh\nif [ \"$2\" = --help ]; then echo --output-format; else echo ready; fi\n",
            ),
        ] {
            let file = bin.join(name);
            bt_test_support::write_script(&file, script);
        }
        let status = Command::new(std::env::current_exe().unwrap())
            .arg("finder_launch_discovers_and_runs_shell_installed_agent")
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("SHELL", "/bin/zsh")
            .env("HOME", home.path())
            .env("ZDOTDIR", home.path())
            .env("BT_TEST_AGENT_BIN", bin)
            .status()
            .unwrap();
        assert!(status.success());
    }
}
