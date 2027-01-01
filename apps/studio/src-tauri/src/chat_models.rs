//! The model a chat CLI is asked to use, and the models it offers. The list is read without a
//! model turn: from the CLI's own config and cache files and, where it has one, its list
//! command (at most 8 s and 2 MiB of output, error output dropped: it can name the account).
//! A failure gives a status, never the CLI's text.
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

const MAX_OUTPUT: usize = 2 * 1024 * 1024;
const TIME_LIMIT: Duration = Duration::from_secs(8);
/// The aliases `claude --help` documents for `--model` (Claude Code has no list command).
const CLAUDE_ALIASES: [&str; 3] = ["fable", "opus", "sonnet"];
/// Codex's efforts when its model cache does not name them.
const CODEX_EFFORTS: [&str; 3] = ["low", "medium", "high"];
/// The effort Studio gives Codex when none is chosen.
pub const CODEX_DEFAULT_EFFORT: &str = "low";

/// Whether `id` may be passed as a model: 1 to 200 ASCII letters, digits and `._-/:@+[]=,~#`
/// (provider prefixes, `:tag`, OpenCode's `#variant`, Cursor's `[effort=high]`, Pi's `~`), not
/// starting with `-`. It becomes one process argument, or a TOML string for Codex.
pub fn valid_model(id: &str) -> bool {
    (1..=200).contains(&id.len())
        && !id.starts_with('-')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-/:@+[]=,~#".contains(c))
}

/// Whether `effort` may be passed as Codex's reasoning effort: 1 to 16 lowercase letters.
pub fn valid_effort(effort: &str) -> bool {
    (1..=16).contains(&effort.len()) && effort.chars().all(|c| c.is_ascii_lowercase())
}

/// The model (and for Codex the reasoning effort) chosen for a turn; `None` leaves it to the CLI
/// (and Codex's effort at `low`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Choice {
    pub model: Option<String>,
    pub effort: Option<String>,
}
impl Choice {
    /// A validated choice; an empty value is no choice. Only Codex takes an effort, and
    /// Antigravity no model (its CLI documents no option for it).
    pub fn new(agent: &str, model: Option<String>, effort: Option<String>) -> Result<Self, String> {
        let model = model.filter(|m| !m.is_empty());
        let effort = effort.filter(|e| !e.is_empty());
        if model.as_deref().is_some_and(|m| !valid_model(m)) {
            return Err("The model name may only have letters, digits and ._-/:@+[]=,~#".into());
        }
        if model.is_some() && agent == "antigravity" {
            return Err("Antigravity CLI takes no model choice".into());
        }
        if let Some(effort) = &effort
            && (agent != "codex" || !valid_effort(effort))
        {
            return Err("Unknown reasoning effort".into());
        }
        Ok(Self { model, effort })
    }
    /// The arguments that choose the model: Codex takes it as config (`-c model="…"`, which
    /// `exec resume` honours like the other overrides), the others as `--model`.
    pub fn arguments(&self, agent: &str) -> Vec<String> {
        match (&self.model, agent) {
            (None, _) | (_, "antigravity") => Vec::new(),
            (Some(model), "codex") => vec!["-c".into(), format!("model={}", json!(model))],
            (Some(model), _) => vec!["--model".into(), model.clone()],
        }
    }
    pub fn codex_effort(&self, default: &str) -> String {
        self.effort.as_deref().unwrap_or(default).to_owned()
    }
}

// Probe once per Studio process without starting a model turn. Older CLIs
// and failed probes retain the previously supported config override.
pub(crate) fn supports_codex_effort(executable: &Path) -> bool {
    static SUPPORTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SUPPORTED.get_or_init(|| {
        run_list(executable, &["exec", "--help"])
            .is_some_and(|help| help.split_whitespace().any(|word| word == "--effort"))
    })
}

pub(crate) fn use_legacy_effort(args: &mut [String]) {
    if let Some(i) = args.windows(2).position(|pair| pair[0] == "--effort") {
        args[i] = "-c".into();
        args[i + 1] = format!("model_reasoning_effort={}", json!(args[i + 1]));
    }
}

/// Where each CLI keeps the files the list is read from.
struct Dirs {
    codex: PathBuf,
    claude: PathBuf,
    pi: PathBuf,
    copilot: PathBuf,
    opencode: PathBuf,
    cursor: PathBuf,
}
impl Dirs {
    fn from_env() -> Option<Self> {
        let var = |name: &str| {
            std::env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let home = std::env::home_dir()?;
        Some(Self {
            codex: var("CODEX_HOME").unwrap_or_else(|| home.join(".codex")),
            claude: var("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.join(".claude")),
            pi: var("PI_CODING_AGENT_DIR").unwrap_or_else(|| home.join(".pi/agent")),
            copilot: var("COPILOT_HOME").unwrap_or_else(|| home.join(".copilot")),
            opencode: var("XDG_CONFIG_HOME")
                .unwrap_or_else(|| home.join(".config"))
                .join("opencode"),
            cursor: home.join(".cursor"),
        })
    }
}

/// The models of one CLI in a stable order without duplicates, the configured one first.
#[derive(Default)]
struct Catalog {
    models: Vec<(String, Option<String>)>,
    default: Option<String>,
    efforts: Vec<String>,
}
impl Catalog {
    fn add(&mut self, id: &str, label: Option<&str>) {
        let id = id.trim();
        if !valid_model(id) {
            return;
        }
        let label = label
            .map(|l| {
                l.chars()
                    .filter(|c| !c.is_control())
                    .take(120)
                    .collect::<String>()
            })
            .map(|l| l.trim().to_owned())
            .filter(|l| !l.is_empty() && l != id);
        match self.models.iter_mut().find(|(m, _)| m == id) {
            Some((_, old)) => {
                if old.is_none() {
                    *old = label;
                }
            }
            None => self.models.push((id.to_owned(), label)),
        }
    }
    fn configured(&mut self, id: Option<String>) {
        if let Some(id) = id.map(|s| s.trim().to_owned()).filter(|s| valid_model(s)) {
            self.add(&id, None);
            self.default = Some(id);
        }
    }
    fn json(&self, status: &str) -> Value {
        let models: Vec<Value> = self
            .models
            .iter()
            .map(|(id, label)| match label {
                Some(label) => json!({"id": id, "label": label}),
                None => json!({"id": id}),
            })
            .collect();
        let mut value = json!({"models": models, "status": status});
        if let Some(default) = &self.default {
            value["default"] = json!(default);
        }
        if !self.efforts.is_empty() {
            value["efforts"] = json!(self.efforts);
        }
        value
    }
}

/// A config file of at most 2 MiB as JSON.
fn json_file(path: &Path) -> Option<Value> {
    let mut text = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_OUTPUT as u64 + 1)
        .read_to_end(&mut text)
        .ok()?;
    (text.len() <= MAX_OUTPUT)
        .then(|| serde_json::from_slice(&text).ok())
        .flatten()
}
fn text_file(path: &Path) -> Option<String> {
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_OUTPUT as u64 + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() <= MAX_OUTPUT).then_some(text)
}

/// A top-level string of a TOML file (`key = "value"` before the first table).
fn toml_string(text: &str, key: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| {
            let (name, value) = line.split_once('=')?;
            if name.trim().trim_matches('"') != key {
                return None;
            }
            let value = value.trim();
            let quote = value.chars().next().filter(|c| *c == '"' || *c == '\'')?;
            let rest = &value[1..];
            Some(rest[..rest.find(quote)?].to_owned())
        })
}

/// Codex's `models_cache.json`: the slugs shown in its picker (`visibility: "list"`) with their
/// names, and every effort they support.
fn codex_cache(text: &str) -> Option<Catalog> {
    let cache: Value = serde_json::from_str(text).ok()?;
    let mut catalog = Catalog::default();
    for model in cache["models"].as_array()? {
        if model["visibility"].as_str().unwrap_or("list") != "list" {
            continue;
        }
        let Some(slug) = model["slug"].as_str() else {
            continue;
        };
        catalog.add(slug, model["display_name"].as_str());
        for level in model["supported_reasoning_levels"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(effort) = level["effort"].as_str().filter(|e| valid_effort(e))
                && !catalog.efforts.iter().any(|e| e == effort)
            {
                catalog.efforts.push(effort.into());
            }
        }
    }
    Some(catalog)
}

/// Pi's default (`defaultProvider` and `defaultModel`) and its `enabledModels` without patterns.
fn pi_settings(settings: &Value) -> (Option<String>, Vec<String>) {
    let provider = settings["defaultProvider"].as_str().unwrap_or("").trim();
    let default = settings["defaultModel"]
        .as_str()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(|model| {
            if provider.is_empty() || model.starts_with(&format!("{provider}/")) {
                model.to_owned()
            } else {
                format!("{provider}/{model}")
            }
        });
    let enabled = settings["enabledModels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|id| !id.contains(['*', '?']))
        .map(str::to_owned)
        .collect();
    (default, enabled)
}

/// Drops terminal colour codes (`ESC [ … letter`).
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.next() == Some('[') {
                for c in chars.by_ref() {
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// The models of a list command's output. Pi: a table `provider model context max-out …`
/// (a data row has a number as its third cell); OpenCode: one `provider/model` per line;
/// Cursor: `id - description` lines. Returns how many lines named a model.
fn parse_list(agent: &str, output: &str, catalog: &mut Catalog) -> usize {
    let mut found = 0;
    let word = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
    };
    for line in output.lines() {
        let line = plain(line);
        let line = line.trim();
        let cells: Vec<&str> = line.split_whitespace().collect();
        match agent {
            "pi" if cells.len() >= 6
                && cells[2].starts_with(|c: char| c.is_ascii_digit())
                && word(cells[0]) =>
            {
                catalog.add(&format!("{}/{}", cells[0], cells[1]), None);
                found += 1;
            }
            "opencode"
                if cells.len() == 1
                    && line
                        .split_once('/')
                        .is_some_and(|(provider, model)| word(provider) && !model.is_empty()) =>
            {
                catalog.add(line, None);
                found += 1;
            }
            "cursor" => {
                if let Some((id, description)) = line.split_once(" - ")
                    && !id.contains(char::is_whitespace)
                {
                    catalog.add(id, Some(description));
                    found += 1;
                }
            }
            _ => {}
        }
    }
    found
}

/// Runs a list command in an empty folder: its output when it exits successfully within the
/// time limit with at most 2 MiB; nothing otherwise (its error output is never read).
fn run_list(executable: &Path, args: &[&str]) -> Option<String> {
    run_list_with_env(executable, args, &[])
}

fn run_list_with_env(executable: &Path, args: &[&str], env: &[(&str, &str)]) -> Option<String> {
    let folder = tempfile::tempdir().ok()?;
    let mut command = crate::agents::command(executable);
    command
        .args(args)
        .current_dir(folder.path())
        .env("PWD", folder.path())
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = (&mut stdout)
            .take(MAX_OUTPUT as u64 + 1)
            .read_to_end(&mut bytes);
        let _ = std::io::copy(&mut stdout, &mut std::io::sink());
        bytes
    });
    let deadline = Instant::now() + TIME_LIMIT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            _ => break None,
        }
    };
    #[cfg(unix)]
    unsafe {
        // Whatever it started (a private OpenCode server) goes with it.
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    if status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let bytes = reader.join().ok()?;
    (status?.success() && bytes.len() <= MAX_OUTPUT)
        .then(|| String::from_utf8_lossy(&bytes).into_owned())
}

/// Override only visible primary profiles in this chat process so custom profiles and
/// resumed sessions get the chosen budget while maintenance agents keep their own.
pub(crate) fn opencode_step_overrides(
    executable: &Path,
    legacy: bool,
    steps: std::num::NonZeroU32,
) -> Result<Value, String> {
    let args: &[&str] = if legacy {
        &["agent", "list"]
    } else {
        &["debug", "agents", "--standalone"]
    };
    let output = run_list_with_env(
        executable,
        args,
        &[("OPENCODE_DISABLE_PROJECT_CONFIG", "1")],
    )
    .ok_or("Could not list OpenCode profiles for the selected step limit")?;
    let profiles = opencode_primary_profiles(&output, legacy);
    if profiles.is_empty() {
        return Err("OpenCode did not list a primary profile for the selected step limit".into());
    }
    Ok(Value::Object(
        profiles
            .into_iter()
            .map(|name| (name, json!({"steps":steps})))
            .collect(),
    ))
}

fn opencode_primary_profiles(output: &str, legacy: bool) -> Vec<String> {
    if legacy {
        return output
            .lines()
            .filter_map(|line| {
                let (id, mode) = line.trim().rsplit_once(" (")?;
                (matches!(mode, "primary)" | "all)")
                    && !matches!(id, "compaction" | "summary" | "title"))
                .then(|| id.to_owned())
            })
            .collect();
    }
    serde_json::from_str::<Vec<Value>>(output)
        .unwrap_or_default()
        .iter()
        .filter(|agent| {
            agent["hidden"] != true && matches!(agent["mode"].as_str(), Some("primary" | "all"))
        })
        .filter_map(|agent| agent["id"].as_str().map(str::to_owned))
        .collect()
}

/// The catalog of `agent` as `chat_models` returns it. `list` runs a list command and gives its
/// output (none on failure).
fn load(
    agent: &str,
    dirs: &Dirs,
    refresh: bool,
    list: impl FnOnce(&[&str]) -> Option<String>,
) -> Value {
    let mut catalog = Catalog::default();
    let setting = |path: PathBuf, key: &str| json_file(&path)?[key].as_str().map(str::to_owned);
    match agent {
        "codex" => {
            catalog.configured(
                text_file(&dirs.codex.join("config.toml")).and_then(|t| toml_string(&t, "model")),
            );
            let live = refresh
                .then(|| list(&["debug", "models"]))
                .flatten()
                .as_deref()
                .and_then(codex_cache);
            let source = if live.is_some() { "loaded" } else { "cache" };
            let cache = live.or_else(|| {
                text_file(&dirs.codex.join("models_cache.json"))
                    .as_deref()
                    .and_then(codex_cache)
            });
            let status = match cache {
                Some(cache) => {
                    for (id, label) in &cache.models {
                        catalog.add(id, label.as_deref());
                    }
                    catalog.efforts = cache.efforts;
                    source
                }
                None if catalog.models.is_empty() => "none",
                None => "configured",
            };
            if catalog.efforts.is_empty() {
                catalog.efforts = CODEX_EFFORTS.map(String::from).to_vec();
            }
            catalog.json(status)
        }
        "claude" => {
            catalog.configured(setting(dirs.claude.join("settings.json"), "model"));
            for alias in CLAUDE_ALIASES {
                catalog.add(alias, None);
            }
            catalog.json("configured")
        }
        "copilot" => {
            catalog.configured(setting(dirs.copilot.join("config.json"), "model"));
            catalog.json(if catalog.models.is_empty() {
                "none"
            } else {
                "configured"
            })
        }
        "pi" | "opencode" | "cursor" => {
            let args: &[&str] = match agent {
                "pi" if refresh => &["--list-models"],
                "pi" => &["--offline", "--list-models"],
                "opencode" => &["models"],
                _ => &["--list-models"],
            };
            match agent {
                "pi" => {
                    let (default, enabled) = json_file(&dirs.pi.join("settings.json"))
                        .map(|s| pi_settings(&s))
                        .unwrap_or_default();
                    catalog.configured(default);
                    for id in enabled {
                        catalog.add(&id, None);
                    }
                }
                "opencode" => {
                    catalog.configured(setting(dirs.opencode.join("opencode.json"), "model"))
                }
                _ => catalog.configured(
                    json_file(&dirs.cursor.join("cli-config.json"))
                        .and_then(|c| c["model"]["modelId"].as_str().map(str::to_owned)),
                ),
            }
            let status = match list(args) {
                Some(output) if parse_list(agent, &output, &mut catalog) > 0 => "loaded",
                _ => "failed",
            };
            catalog.json(status)
        }
        _ => catalog.json("none"),
    }
}

static CACHE: LazyLock<Mutex<HashMap<String, Value>>> = LazyLock::new(Default::default);

/// The models `agent` offers: `{models: [{id, label?}], default?, status, efforts?}`, with
/// `status` `loaded` (its list command), `cache` (Codex's model cache), `configured` (its
/// config files only), `failed` (the list command failed) or `none`. Kept for the session;
/// `refresh` reads it again.
#[tauri::command]
pub async fn chat_models(agent: String, refresh: bool) -> Result<Value, String> {
    let found = crate::agents::find(&agent).ok_or("Unknown chat provider")?;
    if !refresh && let Some(value) = CACHE.lock().unwrap().get(&agent) {
        return Ok(value.clone());
    }
    let value = tauri::async_runtime::spawn_blocking(move || {
        let Some(dirs) = Dirs::from_env() else {
            return json!({"models": [], "status": "failed"});
        };
        load(&found.id, &dirs, refresh, |args| {
            let executable = found.executable()?;
            // OpenCode 2 lists through a private server, as the chat runs it; 1.x has no flag.
            let standalone =
                found.id == "opencode" && !crate::bridge::chat::opencode_legacy(&executable);
            let args: Vec<&str> = args
                .iter()
                .copied()
                .chain((found.id == "opencode" && !standalone && refresh).then_some("--refresh"))
                .chain(standalone.then_some("--standalone"))
                .collect();
            run_list(&executable, &args)
        })
    })
    .await
    .map_err(|e| e.to_string())?;
    CACHE.lock().unwrap().insert(agent, value.clone());
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn step_budget_uses_the_same_config_boundary_as_chat() {
        let project = tempfile::tempdir().unwrap();
        let executable = project.path().join("opencode");
        std::fs::write(project.path().join("opencode.json"), "{}").unwrap();
        bt_test_support::write_script(
            &executable,
            r#"#!/bin/sh
test "$OPENCODE_DISABLE_PROJECT_CONFIG" = 1 && test ! -e opencode.json || exit 1
echo '[{"id":"custom","mode":"primary"}]'
"#,
        );
        let overrides =
            opencode_step_overrides(&executable, false, std::num::NonZeroU32::new(500).unwrap())
                .unwrap();
        assert_eq!(overrides, json!({"custom":{"steps":500}}));
    }

    #[test]
    fn step_budget_covers_custom_primary_profiles_and_skips_internal_agents() {
        let v2 = r#"[{"id":"breaktest","mode":"primary","steps":40},{"id":"build","mode":"all"},{"id":"compaction","mode":"primary","hidden":true},{"id":"explore","mode":"subagent"}]"#;
        assert_eq!(opencode_primary_profiles(v2, false), ["breaktest", "build"]);
        let v1 = "breaktest (primary)\n  [permissions]\nbuild (all)\ncompaction (primary)\nexplore (subagent)";
        assert_eq!(opencode_primary_profiles(v1, true), ["breaktest", "build"]);
    }

    fn dirs(root: &Path) -> Dirs {
        Dirs {
            codex: root.join("codex"),
            claude: root.join("claude"),
            pi: root.join("pi"),
            copilot: root.join("copilot"),
            opencode: root.join("opencode"),
            cursor: root.join("cursor"),
        }
    }
    fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    fn ids(value: &Value) -> Vec<&str> {
        value["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect()
    }
    const NO_LIST: fn(&[&str]) -> Option<String> = |_| panic!("no list command");

    #[test]
    fn hostile_models_and_efforts_are_refused() {
        for model in [
            "",
            "a\"b",
            "a'b",
            "a\nb",
            "a b",
            "--flag",
            "-m",
            "$(touch x)",
            "`id`",
            "a;b",
            "a\\b",
            "a\u{0}b",
            "モデル",
            &"x".repeat(201),
        ] {
            assert!(!valid_model(model), "{model:?}");
        }
        for model in [
            "gpt-6.2-astra",
            "openrouter/deepseek/deepseek-v4.1-flash",
            "openrouter/~anthropic/claude-opus-latest",
            "ollama/qwen3:8b",
            "anthropic/claude-sonnet#high",
            "claude-opus-4-8[context=1m,effort=high]",
            "opus",
        ] {
            assert!(valid_model(model), "{model:?}");
        }
        for effort in ["", "High", "low\"", "a b", "x\ny", "--x", &"a".repeat(17)] {
            assert!(!valid_effort(effort), "{effort:?}");
        }
        assert!(Choice::new("codex", Some("a\"b".into()), None).is_err());
        assert!(
            Choice::new(
                "claude",
                Some("--dangerously-skip-permissions".into()),
                None
            )
            .is_err()
        );
        assert!(Choice::new("codex", None, Some("low\" sandbox_mode=\"danger".into())).is_err());
        assert!(Choice::new("claude", None, Some("high".into())).is_err());
        assert!(Choice::new("antigravity", Some("x".into()), None).is_err());
        assert_eq!(
            Choice::new("pi", Some(String::new()), Some(String::new())).unwrap(),
            Choice::default()
        );
    }

    #[test]
    fn each_cli_gets_its_model_flag() {
        let choice =
            Choice::new("codex", Some("gpt-6.2-astra".into()), Some("high".into())).unwrap();
        assert_eq!(choice.arguments("codex"), ["-c", "model=\"gpt-6.2-astra\""]);
        assert_eq!(choice.codex_effort("low"), "high");
        assert_eq!(Choice::default().codex_effort(CODEX_DEFAULT_EFFORT), "low");
        let mut args = ["exec", "--effort", "high", "resume", "id"].map(String::from);
        use_legacy_effort(&mut args);
        assert_eq!(
            args,
            [
                "exec",
                "-c",
                r#"model_reasoning_effort="high""#,
                "resume",
                "id"
            ]
        );
        for agent in ["claude", "pi", "opencode", "cursor", "copilot"] {
            assert_eq!(
                Choice::new(agent, Some("p/m".into()), None)
                    .unwrap()
                    .arguments(agent),
                ["--model", "p/m"],
                "{agent}"
            );
            assert!(Choice::default().arguments(agent).is_empty());
        }
    }

    #[test]
    fn codex_lists_its_cache_after_the_configured_model() {
        let root = tempfile::tempdir().unwrap();
        let dirs = dirs(root.path());
        assert_eq!(load("codex", &dirs, false, NO_LIST)["status"], "none");
        write(
            dirs.codex.join("config.toml"),
            "# Codex\nmodel = \"gpt-b\" # mine\nmodel_reasoning_effort = \"medium\"\n[profiles.x]\nmodel = \"other\"\n",
        );
        let configured = load("codex", &dirs, false, NO_LIST);
        assert_eq!(configured["status"], "configured");
        assert_eq!(configured["default"], "gpt-b");
        assert_eq!(configured["efforts"], json!(["low", "medium", "high"]));
        write(
            dirs.codex.join("models_cache.json"),
            r#"{"fetched_at":"2026-11-29T00:00:00Z","models":[
                {"slug":"gpt-a","display_name":"GPT-A","visibility":"list","supported_reasoning_levels":[{"effort":"low"},{"effort":"medium"},{"effort":"xhigh"}]},
                {"slug":"gpt-hidden","visibility":"hide","supported_reasoning_levels":[{"effort":"secret"}]},
                {"slug":"gpt-b","display_name":"GPT-B","visibility":"list","supported_reasoning_levels":[{"effort":"low"},{"effort":"max"}]},
                {"slug":"bad\"slug","visibility":"list"}
            ]}"#,
        );
        let cached = load("codex", &dirs, false, NO_LIST);
        assert_eq!(cached["status"], "cache");
        assert_eq!(ids(&cached), ["gpt-b", "gpt-a"]);
        assert_eq!(cached["models"][0], json!({"id":"gpt-b","label":"GPT-B"}));
        assert_eq!(cached["efforts"], json!(["low", "medium", "xhigh", "max"]));
        let live = load("codex", &dirs, true, |args| {
            assert_eq!(args, ["debug", "models"]);
            Some(r#"{"models":[{"slug":"gpt-new"}]}"#.into())
        });
        assert_eq!(live["status"], "loaded");
        assert_eq!(ids(&live), ["gpt-b", "gpt-new"]);
        assert_eq!(load("codex", &dirs, true, |_| None), cached);
        assert_eq!(toml_string("model='x'", "model").as_deref(), Some("x"));
        assert_eq!(toml_string("[a]\nmodel=\"x\"", "model"), None);
    }

    #[test]
    fn claude_and_copilot_have_their_configured_model() {
        let root = tempfile::tempdir().unwrap();
        let dirs = dirs(root.path());
        let claude = load("claude", &dirs, false, NO_LIST);
        assert_eq!(ids(&claude), CLAUDE_ALIASES);
        assert!(claude.get("default").is_none());
        write(dirs.claude.join("settings.json"), r#"{"model":"opus"}"#);
        let claude = load("claude", &dirs, false, NO_LIST);
        assert_eq!(ids(&claude), ["opus", "fable", "sonnet"]);
        assert_eq!(
            (&claude["default"], &claude["status"]),
            (&json!("opus"), &json!("configured"))
        );
        assert_eq!(
            load("copilot", &dirs, false, NO_LIST),
            json!({"models":[],"status":"none"})
        );
        write(dirs.copilot.join("config.json"), r#"{"model":"gpt-x"}"#);
        assert_eq!(load("copilot", &dirs, false, NO_LIST)["default"], "gpt-x");
        assert_eq!(
            load("antigravity", &dirs, false, NO_LIST),
            json!({"models":[],"status":"none"})
        );
    }

    #[test]
    fn pi_lists_its_table_after_its_settings() {
        let root = tempfile::tempdir().unwrap();
        let dirs = dirs(root.path());
        write(
            dirs.pi.join("settings.json"),
            r#"{"defaultProvider":"openrouter","defaultModel":"vendor/model-a","enabledModels":["local/model-b","openrouter/*"]}"#,
        );
        let output = "provider    model                         context  max-out  thinking  images\n\
            local       model-b                       32.8K    8.2K     yes       no    \n\
            openrouter  ~vendor/model-latest          1M       128K     yes       yes   \n\
            openrouter  vendor/model-a                200K     64K      no        yes   \n";
        let mut asked: Vec<String> = Vec::new();
        let pi = load("pi", &dirs, false, |args| {
            asked = args.iter().map(|a| a.to_string()).collect();
            Some(output.into())
        });
        assert_eq!(asked, ["--offline", "--list-models"]);
        assert_eq!(pi["status"], "loaded");
        assert_eq!(pi["default"], "openrouter/vendor/model-a");
        assert_eq!(
            ids(&pi),
            [
                "openrouter/vendor/model-a",
                "local/model-b",
                "openrouter/~vendor/model-latest"
            ]
        );
        let failed = load("pi", &dirs, false, |_| None);
        assert_eq!(failed["status"], "failed");
        assert_eq!(ids(&failed), ["openrouter/vendor/model-a", "local/model-b"]);
    }

    #[test]
    fn opencode_and_cursor_list_lines() {
        let root = tempfile::tempdir().unwrap();
        let dirs = dirs(root.path());
        let opencode = load("opencode", &dirs, false, |args| {
            assert_eq!(args, ["models"]);
            Some("\u{1b}[32mlmstudio/qwen/qwen3-coder-30b\u{1b}[0m\nollama/qwen3:8b\nnot a model line\nnoslash\n".into())
        });
        assert_eq!(opencode["status"], "loaded");
        assert_eq!(
            ids(&opencode),
            ["lmstudio/qwen/qwen3-coder-30b", "ollama/qwen3:8b"]
        );
        assert_eq!(
            load("opencode", &dirs, false, |_| Some("Error\n".into()))["status"],
            "failed"
        );
        write(
            dirs.cursor.join("cli-config.json"),
            r#"{"model":{"modelId":"auto"}}"#,
        );
        let cursor = load("cursor", &dirs, false, |args| {
            assert_eq!(args, ["--list-models"]);
            Some("Available models\n\nauto - Auto\ngpt-5 - GPT-5 (current)\nsonnet-4-thinking - Claude 4 Sonnet Thinking\nTip: use --model <id> - to switch\n".into())
        });
        assert_eq!(ids(&cursor), ["auto", "gpt-5", "sonnet-4-thinking"]);
        assert_eq!(
            cursor["models"][1],
            json!({"id":"gpt-5","label":"GPT-5 (current)"})
        );
        assert_eq!(cursor["default"], "auto");
    }

    /// Reads the catalog of every installed CLI as the command does (list commands only, no
    /// model turn) and prints the status and count of each:
    /// `cargo test -p bt-studio real_catalogs -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_catalogs() {
        for agent in crate::agents::AGENTS.iter() {
            let value =
                tauri::async_runtime::block_on(chat_models(agent.id.clone(), true)).unwrap();
            println!(
                "{}: {} models, status {}, default {}, efforts {}",
                agent.id,
                value["models"].as_array().unwrap().len(),
                value["status"],
                value.get("default").is_some(),
                value["efforts"]
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_list_command_is_cut_off_and_its_errors_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let ok = dir.path().join("ok");
        bt_test_support::write_script(&ok, "#!/bin/sh\necho a/b\necho account@example.com >&2\n");
        assert_eq!(run_list(&ok, &[]).as_deref(), Some("a/b\n"));
        let fails = dir.path().join("fails");
        bt_test_support::write_script(&fails, "#!/bin/sh\necho a/b\nexit 1\n");
        assert_eq!(run_list(&fails, &[]), None);
        let big = dir.path().join("big");
        bt_test_support::write_script(&big, "#!/bin/sh\nhead -c 3000000 /dev/zero\n");
        assert_eq!(run_list(&big, &[]), None);
    }
}
