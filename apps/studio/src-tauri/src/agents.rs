use serde::Deserialize;
use std::{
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

impl Agent {
    pub fn executable(&self) -> Option<PathBuf> {
        let path = std::env::var_os("PATH")?;
        for name in &self.commands {
            for dir in std::env::split_paths(&path).filter(|p| p.is_absolute()) {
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
                if Command::new(&candidate)
                    .arg("--help")
                    .output()
                    .is_ok_and(|out| {
                        out.status.success()
                            && String::from_utf8_lossy(&out.stdout).contains(marker)
                    })
                {
                    return Some(candidate);
                }
            }
        }
        None
    }
}
