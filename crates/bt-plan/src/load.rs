//! Reads a plan file and every file it includes.

use crate::diag::{Diagnostic, Severity, display_path};
use crate::model::{Fragment, Plan, Step};
use crate::source::Source;
use indexmap::IndexMap;
use serde::de::DeserializeOwned;
use std::path::{Component, Path, PathBuf};

pub struct FileInfo {
    pub path: PathBuf,
    /// Absent when the file could not be read or is not valid YAML.
    pub source: Option<Source>,
}

/// A plan with its included files and everything found wrong with it so far.
pub struct Loaded {
    pub plan: Option<Plan>,
    /// `files[0]` is the plan file.
    pub files: Vec<FileInfo>,
    /// Included files by normalised path, with their index in `files`.
    pub fragments: IndexMap<PathBuf, (usize, Fragment)>,
    pub diagnostics: Vec<Diagnostic>,
    /// Files the plan names (CSV, scripts, bodies, uploads, certificates), found by the
    /// checker; includes are in `files`. `bt pack` packs these.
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
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|d| d.severity == Severity::Error)
    }

    /// Directory that relative paths in `file` are resolved against.
    pub fn dir_of(&self, file: usize) -> PathBuf {
        self.files[file].path.parent().map(Path::to_path_buf).unwrap_or_default()
    }

    pub fn report(&mut self, severity: Severity, code: &'static str, file: usize, path: &[String], message: impl Into<String>) {
        let info = &self.files[file];
        let (line, column) = info.source.as_ref().map(|s| s.position(path)).unwrap_or((0, 0));
        self.diagnostics.push(Diagnostic { severity, code, message: message.into(), file: info.path.clone(), line, column, path: display_path(path) });
    }

    fn open(&mut self, path: &Path) -> usize {
        self.open_with(path, None)
    }

    /// Opens a file; `text` stands in for its contents (an editor's unsaved buffer).
    fn open_with(&mut self, path: &Path, text: Option<&str>) -> usize {
        let index = self.files.len();
        self.files.push(FileInfo { path: path.to_path_buf(), source: None });
        match text.map(|t| Ok(t.to_owned())).unwrap_or_else(|| crate::archive::read_to_string(path)) {
            Err(e) => self.report(Severity::Error, "unreadable-file", index, &[], format!("cannot read file: {e}")),
            Ok(text) => match Source::parse(&text) {
                Ok(source) => self.files[index].source = Some(source),
                Err(e) => self.diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "yaml-syntax",
                    message: format!("not valid YAML: {}", e.message),
                    file: path.to_path_buf(),
                    line: e.line,
                    column: e.column,
                    path: String::new(),
                }),
            },
        }
        index
    }

    fn decode<T: DeserializeOwned>(&mut self, file: usize) -> Option<T> {
        let value = self.files[file].source.as_ref()?.value.clone();
        match serde_path_to_error::deserialize::<_, T>(value) {
            Ok(decoded) => Some(decoded),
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
                if let Some(key) = quoted_after(&message, "unknown key ")
                    && path.last() != Some(&key) {
                        path.push(key);
                    }
                self.report(Severity::Error, "schema", file, &path, message);
                None
            }
        }
    }
}

fn quoted_after(message: &str, prefix: &str) -> Option<String> {
    let rest = &message[message.find(prefix)? + prefix.len()..];
    let rest = rest.strip_prefix('`')?;
    Some(rest[..rest.find('`')?].to_owned())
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

/// Every `include` under `steps`, with its place in the document.
pub fn includes(steps: &[Step], path: &mut Vec<String>, out: &mut Vec<(String, Vec<String>)>) {
    for (index, step) in steps.iter().enumerate() {
        path.push(index.to_string());
        path.push(step.kind().to_owned());
        if let Step::Include(file) = step { out.push((file.clone(), path.clone())); }
        for (keys, steps) in child_blocks(step) {
            let len = path.len(); path.extend(keys);
            includes(steps, path, out); path.truncate(len);
        }
        path.pop();
        path.pop();
    }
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
        Step::Repeat(s) => Some(&s.steps),
        Step::While(s) => Some(&s.steps),
        Step::ForEach(s) => Some(&s.steps),
        _ => None,
    }
}

/// Child arrays and their relative YAML paths, including unwrapped `once` and choices.
pub fn child_blocks(step: &Step) -> Vec<(Vec<String>, &[Step])> {
    match step {
        Step::Once(steps) => vec![(vec![], steps)],
        Step::Choose(c) => c.options.iter().enumerate().map(|(i,o)| (vec!["options".into(),i.to_string(),"steps".into()],o.steps.as_slice())).collect(),
        Step::If(c) => vec![(vec!["then".into()], &c.then), (vec!["else".into()], &c.otherwise)],
        _ => children(step).map(|s| vec![(vec!["steps".into()], s)]).unwrap_or_default(),
    }
}

pub fn load(path: &Path) -> Loaded {
    load_text(path, None)
}

/// Loads a plan whose own text is given (not yet saved); included files are read from disk.
pub fn load_text(path: &Path, text: Option<&str>) -> Loaded {
    let mut loaded = Loaded { plan: None, files: Vec::new(), fragments: IndexMap::new(), diagnostics: Vec::new(), references: Vec::new() };
    // A plan archive opens at its entry plan.
    let entry = match crate::archive::entry_path(path) {
        Ok(entry) => entry,
        Err(message) => {
            loaded.files.push(FileInfo { path: path.to_path_buf(), source: None });
            loaded.report(Severity::Error, "archive", 0, &[], message);
            return loaded;
        }
    };
    let path = entry.as_path();
    let root = loaded.open_with(path, text);
    loaded.plan = loaded.decode::<Plan>(root);
    let mut pending = Vec::new();
    if let Some(plan) = &loaded.plan {
        for (id, flow) in &plan.flows {
            for (key, steps) in [("setup", &flow.setup),("steps", &flow.steps),("teardown", &flow.teardown)] {
                includes(steps, &mut vec!["flows".into(), id.clone(), key.into()], &mut pending);
            }
        }
        for (id, fragment) in &plan.fragments {
            includes(&fragment.steps, &mut vec!["fragments".into(), id.clone(), "steps".into()], &mut pending);
        }
    }
    let mut stack = vec![normalise(path)];
    for (file, at) in pending {
        load_fragment(&mut loaded, root, &file, &at, &mut stack);
    }
    loaded
}

fn load_fragment(loaded: &mut Loaded, from: usize, file: &str, at: &[String], stack: &mut Vec<PathBuf>) {
    let target = normalise(&loaded.dir_of(from).join(file));
    if stack.contains(&target) {
        loaded.report(Severity::Error, "include-cycle", from, at, format!("`{file}` includes itself, directly or through another file"));
        return;
    }
    if loaded.fragments.contains_key(&target) || loaded.files.iter().any(|f| f.path == target) {
        return;
    }
    if !crate::archive::is_file(&target) {
        loaded.report(Severity::Error, "missing-file", from, at, format!("included file `{file}` does not exist (looked for {})", target.display()));
        return;
    }
    let index = loaded.open(&target);
    let Some(fragment) = loaded.decode::<Fragment>(index) else { return };
    let mut nested = Vec::new();
    includes(&fragment.steps, &mut vec!["steps".to_owned()], &mut nested);
    loaded.fragments.insert(target.clone(), (index, fragment));
    stack.push(target);
    for (file, at) in nested {
        load_fragment(loaded, index, &file, &at, stack);
    }
    stack.pop();
}
