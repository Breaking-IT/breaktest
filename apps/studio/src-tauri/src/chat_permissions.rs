//! What a Claude Code chat may do without asking, what it may never do, and Studio's answers to
//! the permission requests the CLI sends over stdio (`--permission-prompt-tool stdio`).
//!
//! Claude Code applies the rules on its command line itself (`--allowedTools`,
//! `--disallowedTools`, deny first) and, in `acceptEdits` mode, file edits and file commands
//! (`mkdir`, `rm`, `cp`, …) inside the project. Whatever is left comes to [`Guard::decide`]:
//! Studio refuses paths outside the project, allows the scripts and `sed -i` substitutions it can
//! confine to the project, and asks the user about the rest in the chat.
//!
//! The project's own rules are kept per project in `~/.bt/agent-permissions.json`, outside every
//! project, so the agent (which may edit the project) cannot grant itself more.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Component, Path, PathBuf},
};

/// Where the agent keeps helper scripts; Studio empties it when a turn ends.
pub(super) const SCRATCH: &str = ".bt/scratch";

/// Resolve the two scratch directory components without traversing a project link.
/// Recheck them at cleanup, since the project may have changed during the turn.
pub(super) fn scratch(root: &Path, create: bool) -> io::Result<PathBuf> {
    let mut path = root.canonicalize()?;
    for component in Path::new(SCRATCH).components() {
        path.push(component);
        if create {
            match fs::create_dir(&path) {
                Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
                _ => {}
            }
        }
        if !fs::symlink_metadata(&path)?.is_dir() || path.canonicalize()? != path {
            return Err(io::Error::other(format!(
                "Expected a project directory at {}",
                path.display()
            )));
        }
    }
    Ok(path)
}
/// Tools that send data to other hosts: refused unless the user removes the rule.
const NETWORK: [&str; 10] = [
    "curl", "wget", "nc", "ncat", "scp", "sftp", "rsync", "ssh", "ftp", "telnet",
];
const INTERPRETERS: [&str; 3] = ["node", "python3", "python"];
/// The tools Studio gives a Claude Code chat, which a rule may name.
const TOOLS: [&str; 6] = ["Bash", "Read", "Edit", "Write", "Glob", "Grep"];
const MAX_RULES: usize = 200;
const LOAD_TESTS: &str = "load tests are started with the studio_run tool and run in Studio, never with `bt run` in a shell";
const SETTINGS: &str =
    "Claude Code settings in the project would change what the agent may do on the next turn";

/// The rules a user keeps for one project.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Rules {
    pub allow: Vec<String>,
    pub deny: Vec<String>,
}
impl Default for Rules {
    fn default() -> Self {
        Self {
            allow: Vec::new(),
            deny: default_deny(),
        }
    }
}
pub(crate) fn default_deny() -> Vec<String> {
    NETWORK.iter().map(|c| format!("Bash({c} *)")).collect()
}

#[derive(Default, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    projects: BTreeMap<String, Rules>,
}

/// `~/.bt/agent-permissions.json`, next to Studio's other per-user settings.
pub(crate) fn store_path() -> Result<PathBuf, String> {
    std::env::home_dir()
        .map(|home| home.join(".bt").join("agent-permissions.json"))
        .ok_or_else(|| "Cannot locate the user home directory".into())
}
fn project_key(root: &Path) -> String {
    root.canonicalize()
        .unwrap_or_else(|_| root.to_owned())
        .to_string_lossy()
        .into_owned()
}
fn read(store: &Path) -> Result<Store, String> {
    match fs::read(store) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| format!("Cannot read {}: {e}", store.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Store::default()),
        Err(e) => Err(format!("Cannot read {}: {e}", store.display())),
    }
}
/// The project's rules, or the defaults when it has none saved.
pub(crate) fn load(store: &Path, root: &Path) -> Result<Rules, String> {
    Ok(read(store)?
        .projects
        .remove(&project_key(root))
        .unwrap_or_default())
}
pub(crate) fn save(store: &Path, root: &Path, rules: &Rules) -> Result<(), String> {
    for (list, name) in [(&rules.allow, "allow"), (&rules.deny, "deny")] {
        if list.len() > MAX_RULES {
            return Err(format!("Keep at most {MAX_RULES} {name} rules"));
        }
        for rule in list {
            check_rule(rule)?;
        }
    }
    let mut saved = read(store)?;
    saved.projects.insert(project_key(root), rules.clone());
    let dir = store.parent().ok_or("Invalid settings path")?;
    let write = || -> io::Result<()> {
        fs::create_dir_all(dir)?;
        // A new temporary file is private (0600), and replaces the old one in one step.
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(temp.as_file_mut(), &saved)?;
        temp.as_file().sync_all()?;
        temp.persist(store)?;
        Ok(())
    };
    write().map_err(|e| format!("Cannot save {}: {e}", store.display()))
}
/// Adds an allow rule to the project's rules ("Always allow for this project").
pub(crate) fn add_allow(store: &Path, root: &Path, rule: &str) -> Result<(), String> {
    let mut rules = load(store, root)?;
    if !rules.allow.iter().any(|r| r == rule) {
        rules.allow.push(rule.into());
        save(store, root, &rules)?;
    }
    Ok(())
}

/// `Tool` or `Tool(pattern)`, as Claude Code writes its permission rules.
fn parse(rule: &str) -> Option<(&str, Option<&str>)> {
    match rule.split_once('(') {
        Some((name, rest)) => {
            let content = rest.strip_suffix(')')?;
            (!content.trim().is_empty()).then_some((name, Some(content)))
        }
        None => Some((rule, None)),
    }
}
pub(crate) fn check_rule(rule: &str) -> Result<(), String> {
    let syntax = || {
        format!(
            "`{rule}` is not a rule: write Tool or Tool(pattern), such as Bash(npm test *) or Edit(./data/**)"
        )
    };
    if rule.is_empty() || rule.len() > 500 || rule.chars().any(char::is_control) {
        return Err(syntax());
    }
    let (name, _) = parse(rule).ok_or_else(syntax)?;
    let mcp = name.strip_prefix("mcp__").is_some_and(|rest| {
        !rest.is_empty()
            && rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_-*".contains(c))
    });
    if !TOOLS.contains(&name) && !mcp {
        return Err(format!(
            "`{rule}` names no tool of this chat ({} or mcp__server__tool)",
            TOOLS.join(", ")
        ));
    }
    Ok(())
}
/// A rule as the CLI takes it in `updatedPermissions`.
pub(super) fn rule_value(rule: &str) -> Value {
    match parse(rule) {
        Some((name, Some(content))) => json!({"toolName": name, "ruleContent": content}),
        _ => json!({"toolName": rule}),
    }
}

/// How Studio answers one permission request.
#[derive(Debug, PartialEq)]
pub(crate) enum Decision {
    Allow,
    Deny(String),
    Ask,
}

/// The permissions of one turn: Studio's fixed rules and the project's own.
pub(crate) struct Guard {
    root: PathBuf,
    rules: Rules,
    fixed_allow: Vec<String>,
    fixed_deny: Vec<(String, &'static str)>,
}
impl Guard {
    pub(crate) fn new(root: &Path, engine: &Path, rules: Rules) -> Self {
        // A rule edited into the settings file by hand is checked as one saved from Studio.
        let mut rules = rules;
        rules.allow.retain(|r| check_rule(r).is_ok());
        rules.deny.retain(|r| check_rule(r).is_ok());
        let mut fixed_allow: Vec<String> = [
            "mcp__breaktest__*",
            "Read",
            "Glob",
            "Grep",
            "Edit(./**)",
            "Write(./**)",
        ]
        .map(String::from)
        .to_vec();
        fixed_allow.extend(super::engine_commands(engine));
        let mut fixed_deny = Vec::new();
        let mut engines = super::engine_words(engine);
        engines.push("bt".into());
        for bt in engines {
            fixed_deny.push((format!("Bash({bt} run *)"), LOAD_TESTS));
            fixed_deny.push((format!("Bash({bt} run)"), LOAD_TESTS));
        }
        for tool in ["Edit", "Write"] {
            fixed_deny.push((format!("{tool}(./.claude/**)"), SETTINGS));
        }
        Self {
            root: root.canonicalize().unwrap_or_else(|_| root.to_owned()),
            rules,
            fixed_allow,
            fixed_deny,
        }
    }
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }
    /// `--allowedTools`: Studio's fixed rules, then the project's.
    pub(crate) fn allowed(&self) -> Vec<String> {
        let mut rules = self.fixed_allow.clone();
        rules.extend(self.rules.allow.iter().cloned());
        rules
    }
    /// `--disallowedTools`: Studio's fixed rules, then the project's.
    pub(crate) fn denied(&self) -> Vec<String> {
        let mut rules: Vec<String> = self.fixed_deny.iter().map(|(r, _)| r.clone()).collect();
        rules.extend(self.rules.deny.iter().cloned());
        rules
    }

    /// Studio's answer to a `can_use_tool` request, before asking the user.
    pub(crate) fn decide(&self, request: &Value) -> Decision {
        let input = &request["input"];
        if let Some(blocked) = request["blocked_path"].as_str()
            && !self.inside(Path::new(blocked))
        {
            return Decision::Deny(self.outside(blocked));
        }
        match request["tool_name"].as_str().unwrap_or_default() {
            "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
                match input["file_path"].as_str().or(input["notebook_path"].as_str()) {
                    Some(file) if !self.inside(Path::new(file)) => {
                        Decision::Deny(self.outside(file))
                    }
                    _ => Decision::Ask,
                }
            }
            "Bash" if input["run_in_background"] == true => Decision::Deny(
                "Studio's fixed rule: background commands are off in this chat, as they would stop when the reply ends. Run the command in the foreground.".into(),
            ),
            "Bash" => {
                let command = input["command"].as_str().unwrap_or_default();
                if self.script(command) || self.substitution(command) {
                    Decision::Allow
                } else {
                    Decision::Ask
                }
            }
            _ => Decision::Ask,
        }
    }
    fn outside(&self, path: &str) -> String {
        format!(
            "Studio's fixed rule: no changes outside the project folder {} ({path}). Work inside the project, or ask the user to do this step.",
            self.root.display()
        )
    }

    /// Why Claude Code refused a tool call on a deny rule, and how the user can change that.
    pub(crate) fn refusal(&self, tool: &str, input: &Value) -> String {
        let commands = if tool == "Bash" {
            split_commands(input["command"].as_str().unwrap_or_default())
        } else {
            Vec::new()
        };
        for (rule, why) in &self.fixed_deny {
            if self.matches(rule, tool, input, &commands) {
                return format!("Refused by Studio's fixed rule {rule}: {why}.");
            }
        }
        for rule in &self.rules.deny {
            if self.matches(rule, tool, input, &commands) {
                return format!(
                    "Refused by this project's deny rule {rule}. To allow it, remove the rule under Permissions in the chat header."
                );
            }
        }
        "Refused by a deny rule in your Claude Code settings (~/.claude/settings.json or the project's .claude/settings*.json), not by Studio's rules.".into()
    }
    fn matches(&self, rule: &str, tool: &str, input: &Value, commands: &[&str]) -> bool {
        let Some((name, content)) = parse(rule) else {
            return false;
        };
        if name != tool {
            return false;
        }
        let Some(pattern) = content else {
            return true;
        };
        match tool {
            "Bash" => commands.iter().any(|c| command_matches(pattern, c)),
            "Edit" | "Write" => input["file_path"].as_str().is_some_and(|file| {
                let file = self.resolve(Path::new(file));
                match pattern.strip_suffix("**") {
                    Some(folder) => file.starts_with(self.resolve(Path::new(folder))),
                    None => file == self.resolve(Path::new(pattern)),
                }
            }),
            _ => false,
        }
    }

    /// `path` as it is on disk (symbolic links followed as far as it exists), relative to the
    /// project folder.
    fn resolve(&self, path: &Path) -> PathBuf {
        let mut real = if path.is_absolute() {
            PathBuf::new()
        } else {
            self.root.clone()
        };
        for part in path.components() {
            match part {
                Component::ParentDir => {
                    real.pop();
                }
                Component::CurDir => {}
                other => {
                    real.push(other);
                    if let Ok(target) = real.canonicalize() {
                        real = target;
                    }
                }
            }
        }
        real
    }
    fn inside(&self, path: &Path) -> bool {
        self.resolve(path).starts_with(&self.root)
    }
    /// A project file the agent may change with a command: not Claude Code's or git's own.
    fn project_file(&self, word: &str) -> bool {
        let file = self.resolve(Path::new(word));
        !word.starts_with('-')
            && file.is_file()
            && file.starts_with(&self.root)
            && ![".claude", ".git"]
                .iter()
                .any(|own| file.starts_with(self.root.join(own)))
    }
    /// `node <script> [args]` or `python3 <script> [args]` for a script inside the project, as
    /// one simple command.
    fn script(&self, command: &str) -> bool {
        let Some(words) = words(command) else {
            return false;
        };
        match words.as_slice() {
            [interpreter, script, ..] => {
                INTERPRETERS.contains(&interpreter.as_str()) && self.project_file(script)
            }
            _ => false,
        }
    }
    /// `sed -i` with only `s/…/…/[gI0-9]` expressions, on files inside the project.
    fn substitution(&self, command: &str) -> bool {
        let Some(words) = words(command) else {
            return false;
        };
        let Some(("sed", rest)) = words.split_first().map(|(a, b)| (a.as_str(), b)) else {
            return false;
        };
        let (mut in_place, mut explicit) = (false, false);
        let (mut expressions, mut operands) = (Vec::new(), Vec::new());
        let mut rest = rest.iter().map(String::as_str);
        while let Some(word) = rest.next() {
            match word {
                // BSD sed (macOS) takes the backup suffix as the next word: '' or .bak.
                "-i" if cfg!(target_os = "macos") => match rest.next() {
                    Some(suffix) if suffix.is_empty() || suffix.starts_with('.') => in_place = true,
                    _ => return false,
                },
                "-i" => in_place = true,
                w if w.starts_with("-i.") => in_place = true,
                "-E" | "-r" => {}
                "-e" => match rest.next() {
                    Some(expression) => {
                        explicit = true;
                        expressions.push(expression);
                    }
                    None => return false,
                },
                w if w.starts_with('-') => return false,
                w => operands.push(w),
            }
        }
        if !explicit && !operands.is_empty() {
            expressions.push(operands.remove(0));
        }
        in_place
            && !expressions.is_empty()
            && expressions.iter().all(|e| substitution_only(e))
            && !operands.is_empty()
            && operands.iter().all(|file| self.project_file(file))
    }

    /// What the agent is told it may do, so it does not try what will be refused.
    pub(crate) fn instructions(&self) -> String {
        let list = |rules: &[String]| {
            if rules.is_empty() {
                "none".into()
            } else {
                rules.join(", ")
            }
        };
        format!(
            "Permissions in this chat: you may read and search any file, edit and create files inside the project, and run file commands (mkdir, rm, cp, mv, touch) on paths inside it. For mechanical changes to many lines or files, use a helper script: create it with your Write tool in {SCRATCH}/ (the folder exists; never write a script with a shell heredoc, echo or cat), then run it as its own plain command from the project folder, `node {SCRATCH}/<name>.js [args]` or `python3 {SCRATCH}/<name>.py [args]` (no `cd`, `&&`, `;`, pipes, redirects or `$`): that runs without asking, as does any script in the project run that way. Delete your scripts with `rm` when you are done; Studio also empties {SCRATCH}/ when your reply ends, so keep nothing there you need later. `sed -i '' -e 's/…/…/g' <project files>` with only s substitutions also runs without asking. The user's rules for this project (they can change them under Permissions in the chat header): allowed without asking: {allow}; refused: {deny}. Studio always refuses, whatever the user's rules: {fixed}, any change outside the project folder, and background commands (run_in_background). A load test is not a shell command: start it with the studio_run tool (it runs in Studio), never `bt run`. Any other command makes Studio ask the user in the chat, so run it once as a single plain command. If a command is refused, the result says which rule refused it: do not retry it or work around it (no other tool, script or path for the same effect); tell the user what you need, and for a project rule, that they can change it under Permissions.",
            allow = list(&self.rules.allow),
            deny = list(&self.rules.deny),
            fixed = self
                .fixed_deny
                .iter()
                .map(|(r, _)| r.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        )
    }
}

/// Studio's fixed rules, for the Permissions panel.
pub(crate) fn built_in(engine: &Path) -> Value {
    let bt = super::shell_word(&engine.to_string_lossy());
    json!([
        {"rule": "Read, Glob, Grep", "effect": "allow", "note": "Read and search files"},
        {"rule": "Edit(./**), Write(./**)", "effect": "allow", "note": "Edit and create files inside the project"},
        {"rule": "mkdir, rm, cp, mv, touch inside the project", "effect": "allow", "note": "Claude Code's accept-edits mode; paths outside the project are refused"},
        {"rule": "mcp__breaktest__*", "effect": "allow", "note": "BreakTest tools: guide, check, validate, results, Studio actions (studio_run starts a load test in Studio, studio_stop stops it; the server's own run_start is disabled)"},
        {"rule": format!("Bash({bt} check|validate|import-k6|import-playwright *)"), "effect": "allow", "note": "The engine's checks, validations and importers"},
        {"rule": "node / python3 <script in the project> [args]", "effect": "allow", "note": format!("One simple command run from the project folder; helper scripts go in {SCRATCH}/, which Studio empties after each reply")},
        {"rule": "sed -i 's/…/…/g' <project files>", "effect": "allow", "note": "Only s substitutions, only on files inside the project"},
        {"rule": format!("Bash({bt} run *)"), "effect": "deny", "note": LOAD_TESTS},
        {"rule": "Edit or Write outside the project", "effect": "deny", "note": "Changes stay inside the project folder"},
        {"rule": "Edit(./.claude/**), Write(./.claude/**)", "effect": "deny", "note": SETTINGS},
        {"rule": "Bash with run_in_background", "effect": "deny", "note": "Background commands would stop when the reply ends"},
    ])
}

/// A command split at `&&`, `||`, `;`, `|` and newlines, roughly as the shell would; only used
/// to name the rule that refused it.
fn split_commands(command: &str) -> Vec<&str> {
    command
        .split(['\n', ';', '|', '&'])
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .collect()
}
/// Claude Code's Bash rule patterns: `prefix:*`, `*` wildcards, or the exact command.
fn command_matches(pattern: &str, command: &str) -> bool {
    if let Some(prefix) = pattern.strip_suffix(":*").or(pattern.strip_suffix(" *")) {
        return command == prefix || command.starts_with(&format!("{prefix} "));
    }
    wildcard(pattern, command)
}
fn wildcard(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return rest.is_empty();
    };
    for part in middle {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}
/// `s` + delimiter + pattern + delimiter + replacement + delimiter + flags among g, i, I and
/// digits: no `w` (writes a file) or `e` (runs a command), no other sed commands.
fn substitution_only(expression: &str) -> bool {
    let mut chars = expression.chars();
    if chars.next() != Some('s') {
        return false;
    }
    let Some(delimiter) = chars.next() else {
        return false;
    };
    if delimiter.is_alphanumeric() || delimiter.is_whitespace() || delimiter == '\\' {
        return false;
    }
    let (mut parts, mut escaped) = (0, false);
    for c in chars {
        if parts == 2 {
            if !(matches!(c, 'g' | 'i' | 'I') || c.is_ascii_digit()) {
                return false;
            }
        } else if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == delimiter {
            parts += 1;
        }
    }
    parts == 2
}
/// A shell command as its words, or `None` when it is more than one simple command or expands
/// anything: operators, redirects, substitutions, variables, globs and the like.
fn words(command: &str) -> Option<Vec<String>> {
    let (mut words, mut word, mut started) = (Vec::new(), String::new(), false);
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                started = true;
                loop {
                    match chars.next()? {
                        '\'' => break,
                        c => word.push(c),
                    }
                }
            }
            '"' => {
                started = true;
                loop {
                    match chars.next()? {
                        '"' => break,
                        '$' | '`' | '\\' | '!' => return None,
                        c => word.push(c),
                    }
                }
            }
            ' ' | '\t' => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            c if "\\;&|<>$`(){}*?[]~!#\n\r".contains(c) => return None,
            c => {
                started = true;
                word.push(c);
            }
        }
    }
    if started {
        words.push(word);
    }
    Some(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> (tempfile::TempDir, Guard) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shop");
        fs::create_dir_all(root.join(".bt/scratch")).unwrap();
        fs::create_dir_all(root.join("flows")).unwrap();
        fs::create_dir_all(root.join(".claude")).unwrap();
        fs::write(root.join(".bt/scratch/convert.js"), "").unwrap();
        fs::write(root.join("flows/x.ts"), "").unwrap();
        fs::write(root.join(".claude/settings.local.json"), "{}").unwrap();
        fs::write(dir.path().join("outside.js"), "").unwrap();
        let guard = Guard::new(&root, Path::new("/opt/bt"), Rules::default());
        (dir, guard)
    }
    fn bash(command: &str) -> Value {
        json!({"tool_name": "Bash", "input": {"command": command}})
    }

    #[cfg(unix)]
    #[test]
    fn scratch_rejects_a_linked_parent_before_creation_or_cleanup() {
        let project = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(other.path(), project.path().join(".bt")).unwrap();
        assert!(scratch(project.path(), true).is_err());
        assert!(!other.path().join("scratch").exists());
        fs::create_dir(other.path().join("scratch")).unwrap();
        assert!(scratch(project.path(), false).is_err());
    }

    #[test]
    fn scripts_in_the_project_run_and_others_are_asked() {
        let (dir, guard) = project();
        // Bash accepts forward slashes on Windows. Raw backslashes in an unquoted
        // command are shell escapes, and correctly require confirmation.
        let root = dir
            .path()
            .join("shop")
            .display()
            .to_string()
            .replace('\\', "/");
        for allowed in [
            "node .bt/scratch/convert.js flows/x.ts",
            "node ./.bt/scratch/convert.js",
            "python3 .bt/scratch/convert.js --out data/bodies.json",
            &format!("node '{root}/.bt/scratch/convert.js' \"flows/x.ts\""),
        ] {
            assert_eq!(guard.decide(&bash(allowed)), Decision::Allow, "{allowed}");
        }
        let outside = dir.path().canonicalize().unwrap().join("outside.js");
        for asked in [
            "node .bt/scratch/../../outside.js",
            &format!("node {}", outside.display()),
            "node -e 'require(\"fs\")'",
            "node .bt/scratch/missing.js",
            "node .bt/scratch/convert.js && curl x",
            "node .bt/scratch/convert.js > out.txt",
            "node .bt/scratch/convert.js $HOME",
            "cd flows; node ../.bt/scratch/convert.js",
            "FOO=1 node .bt/scratch/convert.js",
            "bash .bt/scratch/convert.js",
        ] {
            assert_eq!(guard.decide(&bash(asked)), Decision::Ask, "{asked}");
        }
    }

    #[test]
    fn sed_substitutions_on_project_files_run() {
        let (_dir, guard) = project();
        let suffix = if cfg!(target_os = "macos") { " ''" } else { "" };
        for allowed in [
            format!("sed -i{suffix} -e 's/\"a\"/body(\"a\")/g' flows/x.ts"),
            format!("sed -i{suffix} 's|x|y|' flows/x.ts"),
            format!("sed -E -i{suffix} -e 's/a/b/' -e 's/c\\/d/e/2' flows/x.ts"),
            "sed -i.bak 's/a/b/' flows/x.ts".into(),
        ] {
            assert_eq!(guard.decide(&bash(&allowed)), Decision::Allow, "{allowed}");
        }
        for asked in [
            format!("sed -i{suffix} 's/a/b/w /tmp/x' flows/x.ts"),
            format!("sed -i{suffix} 's/a/b/e' flows/x.ts"),
            format!("sed -i{suffix} '1d' flows/x.ts"),
            format!("sed -i{suffix} 's/a/b/;s/c/d/' flows/x.ts"),
            format!("sed -i{suffix} 's/a/b/' ../outside.js"),
            format!("sed -i{suffix} 's/a/b/' .claude/settings.local.json"),
            format!("sed -i{suffix} 's/a/b/'"),
            "sed 's/a/b/' flows/x.ts".into(),
        ] {
            assert_eq!(guard.decide(&bash(&asked)), Decision::Ask, "{asked}");
        }
    }

    #[test]
    fn changes_outside_the_project_and_background_commands_are_refused() {
        let (dir, guard) = project();
        let outside = dir.path().join("x.js").display().to_string();
        let write = json!({"tool_name": "Write", "input": {"file_path": outside}});
        assert!(
            matches!(guard.decide(&write), Decision::Deny(m) if m.contains("outside the project"))
        );
        let inside = json!({"tool_name": "Write", "input": {"file_path": "flows/new.ts"}});
        assert_eq!(guard.decide(&inside), Decision::Ask);
        let rm =
            json!({"tool_name": "Bash", "input": {"command": "rm ../x"}, "blocked_path": outside});
        assert!(matches!(guard.decide(&rm), Decision::Deny(_)));
        let background = json!({"tool_name": "Bash", "input": {"command": "sleep 5", "run_in_background": true}});
        assert!(matches!(guard.decide(&background), Decision::Deny(m) if m.contains("background")));
    }

    #[test]
    fn refusals_name_the_rule() {
        let (_dir, guard) = project();
        let refusal = |command: &str| guard.refusal("Bash", &json!({"command": command}));
        let run = refusal("/opt/bt run breaktest.config.ts");
        assert!(run.contains("fixed rule Bash(/opt/bt run *)"), "{run}");
        assert!(
            run.contains("started with the studio_run tool and run in Studio"),
            "{run}"
        );
        assert!(
            refusal("echo hi && curl -s https://example.com")
                .contains("project's deny rule Bash(curl *)")
        );
        assert!(refusal("rg secret").contains("Claude Code settings"));
        let settings = guard.refusal(
            "Write",
            &json!({"file_path": ".claude/settings.local.json"}),
        );
        assert!(settings.contains("Write(./.claude/**)"), "{settings}");
        assert!(guard.denied().contains(&"Bash(bt run *)".to_owned()));
    }

    #[test]
    fn rules_are_kept_per_project_and_checked() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("home/.bt/agent-permissions.json");
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        assert_eq!(load(&store, &a).unwrap(), Rules::default());
        add_allow(&store, &a, "Bash(npm test *)").unwrap();
        add_allow(&store, &a, "Bash(npm test *)").unwrap();
        assert_eq!(load(&store, &a).unwrap().allow, ["Bash(npm test *)"]);
        assert_eq!(load(&store, &a).unwrap().deny, default_deny());
        assert_eq!(load(&store, &b).unwrap(), Rules::default());
        for bad in ["", "Bash(", "Bash()", "WebFetch", "Bash(a)\nRead", "rm -rf"] {
            let rules = Rules {
                allow: vec![bad.into()],
                deny: vec![],
            };
            assert!(save(&store, &a, &rules).is_err(), "{bad:?}");
        }
        for good in [
            "Edit(./data/**)",
            "mcp__breaktest__validate",
            "Bash",
            "Bash(git log:*)",
        ] {
            check_rule(good).unwrap();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&store).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "{mode:o}");
        }
        assert_eq!(
            rule_value("Bash(node .bt/scratch/a.js)"),
            json!({"toolName": "Bash", "ruleContent": "node .bt/scratch/a.js"})
        );
    }

    #[test]
    fn instructions_list_the_active_rules() {
        let (_dir, guard) = project();
        let text = guard.instructions();
        assert!(
            text.contains(".bt/scratch/")
                && text.contains("Bash(curl *)")
                && text.contains("Bash(/opt/bt run *)")
                && text.contains(
                    "start it with the studio_run tool (it runs in Studio), never `bt run`"
                )
        );
    }
}
