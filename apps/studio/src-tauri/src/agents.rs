use serde::Deserialize;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Command,
    sync::LazyLock,
};

#[derive(Deserialize)]
pub struct Agent {
    pub id: String,
    pub label: String,
    commands: Vec<String>,
    #[serde(default)]
    pub translation: bool,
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

pub fn command(executable: &Path) -> Command {
    let mut command = Command::new(executable);
    command.env("PATH", &*AGENT_PATH);
    command
}

impl Agent {
    pub fn executable(&self) -> Option<PathBuf> {
        for name in &self.commands {
            for dir in std::env::split_paths(&*AGENT_PATH).filter(|p| p.is_absolute()) {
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
                    out.status.success() && String::from_utf8_lossy(&out.stdout).contains(marker)
                }) {
                    return Some(candidate);
                }
            }
        }
        None
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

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
            std::fs::write(&file, script).unwrap();
            std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).unwrap();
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
