//! Opens a plan: a TypeScript project (its `breaktest.config.ts`) or a packed project (`.btz`).

use crate::diag::{Diagnostic, Severity, display_path};
use crate::model::{Plan, Step};
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

/// Unsaved editor text, by file path, read instead of the file on disk.
pub type Buffers = HashMap<PathBuf, String>;

/// What `bt` says about a plan in the format it no longer runs.
pub const UNSUPPORTED: &str = "YAML plans are no longer supported; this version runs TypeScript projects (breaktest.config.ts)";

/// The manifest of a project folder in the format `bt` no longer runs; only recognised to
/// refuse it with [`UNSUPPORTED`].
const LEGACY_MANIFEST: &str = "breaktest.yaml";

/// The manifest of a project folder, or the path itself when it is a file.
pub fn resolve(path: &Path) -> PathBuf {
    if path.is_dir() { path.join(crate::typescript::MANIFEST) } else { path.to_path_buf() }
}

/// Whether `path` is a plan file in the old text format, or a project folder of one: `bt`
/// refuses it with [`UNSUPPORTED`].
pub fn is_legacy(path: &Path) -> bool {
    if path.is_dir() {
        return !path.join(crate::typescript::MANIFEST).is_file() && path.join(LEGACY_MANIFEST).is_file();
    }
    path.extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("yaml") || x.eq_ignore_ascii_case("yml"))
}

/// `Err` with [`UNSUPPORTED`] (naming `path`) when `path` is a plan in the old text format.
pub fn refuse_legacy(path: &Path) -> Result<(), String> {
    if is_legacy(path) { Err(format!("{}: {UNSUPPORTED}", path.display())) } else { Ok(()) }
}

pub struct FileInfo {
    pub path: PathBuf,
}

/// A plan with its files and everything found wrong with it so far.
pub struct Loaded {
    /// Maps a TypeScript module and export to its configured flow ID.
    pub flow_sources: std::collections::BTreeMap<String, String>,
    /// Required runtime-only secret binding names; never configuration values.
    pub required_secrets: Vec<String>,
    pub plan: Option<Plan>,
    /// `files[0]` is the plan file (a project's `breaktest.config.ts`); the others are the
    /// project's modules.
    pub files: Vec<FileInfo>,
    pub diagnostics: Vec<Diagnostic>,
    /// The project folder.
    pub root: Option<PathBuf>,
    /// Files the plan names (CSV, scripts, bodies, uploads, certificates, assets), found by
    /// the checker. `bt pack` packs these.
    pub references: Vec<FileRef>,
}

/// A file named in a plan, as written there.
#[derive(Debug, Clone)]
pub struct FileRef {
    /// Index in `Loaded::files` of the file that names it.
    pub file: usize,
    pub path: Vec<String>,
    /// The path as written, relative to that file's folder; may hold `${...}`.
    pub relative: String,
    /// What it is, for example `CSV file`.
    pub what: &'static str,
}

impl Loaded {
    pub fn empty_for(path: &Path) -> Self {
        Self { flow_sources: Default::default(), required_secrets: vec![], plan: None, files: vec![FileInfo { path: path.into() }], diagnostics: vec![], root: None, references: vec![] }
    }

    /// A plan that could not be opened: only `diagnostic`, about `path`.
    fn failed(path: &Path, code: &'static str, message: String) -> Self {
        let mut loaded = Self::empty_for(path);
        loaded.report(Severity::Error, code, 0, &[], message);
        loaded
    }

    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|d| d.severity == Severity::Error)
    }

    /// Directory that relative paths in `file` are resolved against.
    /// In a project every path is relative to the project folder.
    pub fn dir_of(&self, file: usize) -> PathBuf {
        if let Some(root) = &self.root { return root.clone(); }
        self.files[file].path.parent().map(Path::to_path_buf).unwrap_or_default()
    }

    /// The path of `file` relative to the project folder, or to the plan's folder.
    pub fn relative(&self, file: usize) -> String {
        let path = &self.files[file].path;
        let base = self.root.clone().unwrap_or_else(|| self.files[0].path.parent().map(Path::to_path_buf).unwrap_or_default());
        path.strip_prefix(&base).unwrap_or(path).to_string_lossy().replace('\\', "/")
    }

    pub fn report(&mut self, severity: Severity, code: &'static str, file: usize, path: &[String], message: impl Into<String>) {
        let info = &self.files[file];
        self.diagnostics.push(Diagnostic { severity, code, message: message.into(), file: info.path.clone(), line: 0, column: 0, path: display_path(path) });
    }

    /// Decodes `value` as `T`; when it does not fit, says where in `file` and why.
    pub(crate) fn decode_value<T: DeserializeOwned>(&mut self, file: usize, value: serde_json::Value) -> Option<T> {
        match decode_value::<T>(value) {
            Ok(decoded) => Some(decoded),
            Err((path, message)) => {
                self.report(Severity::Error, "schema", file, &path, message);
                None
            }
        }
    }

    /// Every request `id` the plan's requests carry: in its flows and shared transactions.
    /// An import into this plan passes them on, so new ids differ.
    pub fn rec_ids(&self) -> std::collections::BTreeSet<String> {
        self.rec_uses().into_iter().collect()
    }

    /// The `id` of every request that has one, in plan order: an id that two requests
    /// share is there twice.
    pub fn rec_uses(&self) -> Vec<String> {
        fn collect(steps: &[Step], out: &mut Vec<String>) {
            for step in steps {
                if let Step::Request(request) = step {
                    out.extend(request.id.clone());
                }
                for (_, children) in child_blocks(step) {
                    collect(children, out);
                }
            }
        }
        let mut out = Vec::new();
        for flow in self.plan.iter().flat_map(|plan| plan.flows.values()) {
            for steps in [&flow.setup, &flow.steps, &flow.teardown] {
                collect(steps, &mut out);
            }
        }
        for shared in self.plan.iter().flat_map(|plan| plan.shared.transactions.values()) {
            collect(&shared.steps, &mut out);
        }
        out
    }
}

/// Decodes plan data as `T`, or the place in it (keys and list indexes) that does not fit
/// and what a plan author needs to read about it.
pub(crate) fn decode_value<T: DeserializeOwned>(value: serde_json::Value) -> Result<T, (Vec<String>, String)> {
    match serde_path_to_error::deserialize::<_, T>(value) {
        Ok(decoded) => Ok(decoded),
        Err(error) => {
            let mut path: Vec<String> = error
                .path()
                .iter()
                .filter_map(|segment| match segment {
                    serde_path_to_error::Segment::Seq { index } => Some(index.to_string()),
                    serde_path_to_error::Segment::Map { key } => Some(key.clone()),
                    serde_path_to_error::Segment::Enum { variant } => Some(variant.clone()),
                    serde_path_to_error::Segment::Unknown => None,
                })
                .collect();
            let message = friendly(&error.inner().to_string());
            // serde reports an unknown key at its parent; point at the key itself.
            let mut message = message;
            if let Some(key) = quoted_after(&message, "unknown key ") {
                if let Some(help) = removed(&key) {
                    message = help;
                }
                if path.last() != Some(&key) {
                    path.push(key);
                }
            }
            Err((path, message))
        }
    }
}

fn quoted_after(message: &str, prefix: &str) -> Option<String> {
    let rest = &message[message.find(prefix)? + prefix.len()..];
    let rest = rest.strip_prefix('`')?;
    Some(rest[..rest.find('`')?].to_owned())
}

/// What to say about a key that BreakTest used to accept and no longer does.
fn removed(key: &str) -> Option<String> {
    match key {
        "cache" | "cacheExpires" => Some(format!("`{key}` was removed: BreakTest no longer emulates a browser cache; delete this key")),
        _ => None,
    }
}

/// serde's wording, turned into what a plan author needs to read.
fn friendly(message: &str) -> String {
    let mut text = message.replace("unknown field ", "unknown key ").replace("unknown variant ", "unknown step or value ").replace("missing field ", "missing key ");
    for (needle, help) in [
        ("untagged enum Body", "a body is text, or one of `json:`, `form:`, `file:`, `multipart:`"),
        ("untagged enum Think", "a pause is a duration such as `2s`, or `{random: {min: 1s, max: 3s}}`"),
        ("untagged enum StatusCheck", "`status` is a code such as 200, or a list of codes"),
        ("untagged enum Scalar", "expected text, a number or true/false"),
        ("untagged enum ForEachItems", "`in` is a list of values or a `${variable}`"),
        ("untagged enum Pacing", "pacing is a duration such as `15s`, or `{min: 10s, max: 20s, distribution: random}`"),
        ("untagged enum Rate", "a rate is a number of new users per second, or text with a unit such as `6/min`"),
    ] {
        if text.contains(needle) {
            text = help.to_owned();
        }
    }
    if text.contains("expected map with a single key") {
        text = "a step is written as one key, for example `- request: {...}`; this entry has none or several".to_owned();
    }
    text
}

/// Removes `.` and resolves `..` without touching the file system.
pub fn normalise(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// The nested steps of a container step that keeps them under `steps`.
pub fn children(step: &Step) -> Option<&[Step]> {
    match step {
        Step::Group(s) => Some(&s.steps),
        Step::Percent(s) => Some(&s.steps),
        Step::TimeBox(s) => Some(&s.steps),
        Step::Transaction(s) => Some(&s.steps),
        Step::Parallel(s) => Some(&s.steps),
        Step::Background(s) => Some(&s.steps),
        Step::Retry(s) => Some(&s.steps),
        Step::Repeat(s) => Some(&s.steps),
        Step::While(s) => Some(&s.steps),
        Step::ForEach(s) => Some(&s.steps),
        _ => None,
    }
}

/// Child arrays and their relative paths in the plan, including unwrapped `once` and choices.
pub fn child_blocks(step: &Step) -> Vec<(Vec<String>, &[Step])> {
    match step {
        Step::Once(steps) => vec![(vec![], steps)],
        Step::Choose(c) => c.options.iter().enumerate().map(|(i,o)| (vec!["options".into(),i.to_string(),"steps".into()],o.steps.as_slice())).collect(),
        Step::If(c) => vec![(vec!["then".into()], &c.then), (vec!["else".into()], &c.otherwise)],
        _ => children(step).map(|s| vec![(vec!["steps".into()], s)]).unwrap_or_default(),
    }
}

pub fn load(path: &Path) -> Loaded {
    load_buffers(path, Buffers::new())
}

/// Loads a project whose entry file text is given (not yet saved); its other files are read
/// from disk.
pub fn load_text(path: &Path, text: Option<&str>) -> Loaded {
    let path = resolve(path);
    let mut buffers = Buffers::new();
    if let Some(text) = text { buffers.insert(normalise(&path), text.to_owned()); }
    load_buffers(&path, buffers)
}

/// Loads a TypeScript project (its folder or its `breaktest.config.ts`) or a packed project;
/// files in `buffers` are read from there instead of disk. Not yet checked.
pub fn load_buffers(path: &Path, buffers: Buffers) -> Loaded {
    if is_legacy(path) {
        return Loaded::failed(path, "unsupported-format", format!("{}: {UNSUPPORTED}", path.display()));
    }
    if path.is_dir() && !path.join(crate::typescript::MANIFEST).is_file() && !buffers.contains_key(&normalise(&path.join(crate::typescript::MANIFEST))) {
        return Loaded::failed(path, "not-a-project", format!("{} is not a project folder: it has no {}", path.display(), crate::typescript::MANIFEST));
    }
    let path = resolve(path);
    if crate::typescript::is_typescript(&path) {
        return match crate::typescript::prepare_buffers(&path, buffers) {
            Ok(project) => project.static_loaded(),
            Err(diagnostics) => {
                let mut loaded = Loaded::empty_for(&path);
                loaded.diagnostics = diagnostics;
                loaded
            }
        };
    }
    // A packed project opens at its entry.
    let entry = match crate::archive::entry_path(&path) {
        Ok(entry) => entry,
        Err(message) => return Loaded::failed(&path, "archive", message),
    };
    // A packed TypeScript project holds its resolved plan as JSON.
    if entry.file_name().and_then(|s| s.to_str()) == Some(crate::json::RESOLVED) {
        return crate::json::load_resolved(&entry);
    }
    if crate::archive::of(&entry).is_some() {
        return Loaded::failed(&entry, "unsupported-format", format!("{}: {UNSUPPORTED}; pack the TypeScript project instead", entry.parent().unwrap_or(&entry).display()));
    }
    let what = format!("{} is not a TypeScript project ({}) or a packed project (.btz)", path.display(), crate::typescript::MANIFEST);
    Loaded::failed(&path, "not-a-project", what)
}
