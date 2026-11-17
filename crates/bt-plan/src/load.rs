//! Reads a plan file and every file it includes.

use crate::diag::{Diagnostic, Severity, display_path};
use crate::model::{Flow, Fragment, Plan, Step};
use crate::source::Source;
use indexmap::IndexMap;
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

/// The file that makes a folder a project. Its `include` list names the files that belong to
/// the project: flows in `flows/`, shared header sets in `shared/headers/` and shared
/// transactions in `shared/transactions/`, one per file. Nothing is read that it does not
/// include. Every relative path in the project is resolved from its folder.
pub const MANIFEST: &str = "breaktest.yaml";

/// Unsaved editor text, by file path, read instead of the file on disk.
pub type Buffers = HashMap<PathBuf, String>;

/// The manifest of a project folder, or the path itself when it is a file.
pub fn resolve(path: &Path) -> PathBuf {
    if path.is_dir() { let ts = path.join(crate::typescript::MANIFEST); if ts.is_file() { ts } else { path.join(MANIFEST) } } else { path.to_path_buf() }
}

/// Whether this plan file is the manifest of a project folder.
pub fn is_manifest(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == MANIFEST)
}

/// A part of the plan that was read from its own file: `prefix` in the plan (for example
/// `["flows", "checkout"]` or `["shared", "transactions", "home"]`) is the whole of `file`.
#[derive(Debug, Clone)]
pub struct Origin {
    pub prefix: Vec<String>,
    pub file: usize,
}

pub struct FileInfo {
    pub path: PathBuf,
    /// Absent when the file could not be read or is not valid YAML.
    pub source: Option<Source>,
}

/// A plan with its included files and everything found wrong with it so far.
pub struct Loaded {
    /// Required runtime-only secret binding names; never configuration values.
    pub required_secrets: Vec<String>,
    pub plan: Option<Plan>,
    /// `files[0]` is the plan file.
    pub files: Vec<FileInfo>,
    /// Included files by normalised path, with their index in `files`.
    pub fragments: IndexMap<PathBuf, (usize, Fragment)>,
    pub diagnostics: Vec<Diagnostic>,
    /// The project folder, when the plan is a project's manifest.
    pub root: Option<PathBuf>,
    /// Flows and shared blocks read from their own file in a project.
    pub origins: Vec<Origin>,
    /// Ids of flows and shared blocks whose file could not be read; they stand in empty.
    pub unreadable: Vec<String>,
    buffers: Buffers,
    /// Files in a project that exist but are not read, with why: not included, hidden, of an
    /// unknown kind, an id used twice, or leading outside the project.
    pub skipped: Vec<Skipped>,
    /// Files the plan names (CSV, scripts, bodies, uploads, certificates), found by the
    /// checker; includes are in `files`. `bt pack` packs these.
    pub references: Vec<FileRef>,
}

/// A file of a project that is not read.
#[derive(Debug, Clone)]
pub struct Skipped {
    pub path: PathBuf,
    /// The diagnostic said about it, for example `not-included`.
    pub code: &'static str,
    pub reason: String,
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
    pub(crate) fn empty_for(path: &Path) -> Self {
        Self {
            required_secrets: vec![],
            plan: None,
            files: vec![FileInfo {
                path: path.into(),
                source: None,
            }],
            fragments: IndexMap::new(),
            diagnostics: vec![],
            root: None,
            origins: vec![],
            unreadable: vec![],
            buffers: Buffers::new(),
            skipped: vec![],
            references: vec![],
        }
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

    /// The file a place in the plan was written in, and the place inside that file.
    /// Places in other files than the plan file are returned unchanged.
    pub fn locate(&self, file: usize, path: &[String]) -> (usize, Vec<String>) {
        if file == 0
            && let Some(origin) = self.origins.iter().find(|o| path.starts_with(&o.prefix)) {
                return (origin.file, path[origin.prefix.len()..].to_vec());
            }
        (file, path.to_vec())
    }

    /// The path of `file` relative to the project folder, or to the plan's folder.
    pub fn relative(&self, file: usize) -> String {
        let path = &self.files[file].path;
        let base = self.root.clone().unwrap_or_else(|| self.files[0].path.parent().map(Path::to_path_buf).unwrap_or_default());
        path.strip_prefix(&base).unwrap_or(path).to_string_lossy().replace('\\', "/")
    }

    pub fn report(&mut self, severity: Severity, code: &'static str, file: usize, path: &[String], message: impl Into<String>) {
        let (file, path) = self.locate(file, path);
        let path = path.as_slice();
        let info = &self.files[file];
        let (line, column) = info.source.as_ref().map(|s| s.position(path)).unwrap_or((0, 0));
        self.diagnostics.push(Diagnostic { severity, code, message: message.into(), file: info.path.clone(), line, column, path: display_path(path) });
    }

    fn skip(&mut self, path: &Path, code: &'static str, reason: &str) {
        self.skipped.push(Skipped { path: path.to_path_buf(), code, reason: reason.to_owned() });
    }

    fn open(&mut self, path: &Path) -> usize {
        self.open_with(path, None)
    }

    /// Opens a file; `text` stands in for its contents (an editor's unsaved buffer).
    fn open_with(&mut self, path: &Path, text: Option<&str>) -> usize {
        let index = self.files.len();
        self.files.push(FileInfo { path: path.to_path_buf(), source: None });
        let buffered = self.buffers.get(&normalise(path)).cloned();
        match text.map(|t| Ok(t.to_owned())).or(buffered.map(Ok)).unwrap_or_else(|| crate::archive::read_to_string(path)) {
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
                let mut message = message;
                if let Some(key) = quoted_after(&message, "unknown key ") {
                    if let Some(help) = removed(&key) {
                        message = help;
                    }
                    if path.last() != Some(&key) {
                        path.push(key);
                    }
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
impl Loaded {
    /// Every `rec` id the plan's requests carry: in its flows, shared transactions and
    /// included files. An import into this plan passes them on, so new ids differ.
    pub fn rec_ids(&self) -> std::collections::BTreeSet<String> {
        self.rec_uses().into_iter().collect()
    }

    /// The `rec` id of every request that has one, in plan order: an id that two requests
    /// share is there twice.
    pub fn rec_uses(&self) -> Vec<String> {
        fn collect(steps: &[Step], out: &mut Vec<String>) {
            for step in steps {
                if let Step::Request(request) = step {
                    out.extend(request.rec.clone());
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
        for (_, fragment) in self.fragments.values() {
            collect(&fragment.steps, &mut out);
        }
        out
    }
}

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
    load_buffers(path, Buffers::new())
}

/// Loads a plan whose own text is given (not yet saved); included files are read from disk.
pub fn load_text(path: &Path, text: Option<&str>) -> Loaded {
    let path = resolve(path);
    let mut buffers = Buffers::new();
    if let Some(text) = text { buffers.insert(normalise(&path), text.to_owned()); }
    load_buffers(&path, buffers)
}

/// Loads a plan or project folder; files in `buffers` are read from there instead of disk.
pub fn load_buffers(path: &Path, buffers: Buffers) -> Loaded {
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

    let buffers = buffers.into_iter().map(|(p, t)| (normalise(&p), t)).collect();
    let mut loaded = Loaded { required_secrets: vec![], plan: None, files: Vec::new(), fragments: IndexMap::new(), diagnostics: Vec::new(), root: None, origins: Vec::new(), unreadable: Vec::new(), buffers, skipped: Vec::new(), references: Vec::new() };
    // A plan archive opens at its entry plan (a packed project at its manifest).
    let path = match crate::archive::entry_path(&path) {
        Ok(entry) => entry,
        Err(message) => {
            loaded.files.push(FileInfo { path: path.clone(), source: None });
            loaded.report(Severity::Error, "archive", 0, &[], message);
            return loaded;
        }
    };
    if path.file_name().and_then(|s| s.to_str()) == Some("breaktest.resolved.json") {
        let metadata = path.with_file_name("breaktest.project.json");
        if crate::archive::is_file(&metadata) {
            match crate::archive::read(&metadata)
                .map_err(|e| e.to_string())
                .and_then(|bytes| {
                    let value: serde_json::Value =
                        serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                    serde_json::from_value::<Vec<String>>(
                        value
                            .get("requiredSecretBindings")
                            .cloned()
                            .unwrap_or(serde_json::json!([])),
                    )
                    .map_err(|e| e.to_string())
                }) {
                Ok(names) => loaded.required_secrets = names,
                Err(message) => loaded.report(
                    Severity::Error,
                    "archive",
                    0,
                    &[],
                    format!("invalid TypeScript package metadata: {message}"),
                ),
            }
        }
    }
    let root = is_manifest(&path).then(|| normalise(path.parent().unwrap_or(Path::new(""))));
    loaded.root = root.clone();
    let root_file = loaded.open(&path);
    loaded.plan = loaded.decode::<Plan>(root_file);
    if let Some(dir) = root
        && let Some(mut plan) = loaded.plan.take() {
        let (included, mut covered) = included_files(&mut loaded, &dir, &plan.include);
        for (file, kind) in included {
            let Some(id) = file.file_stem().map(|stem| stem.to_string_lossy().into_owned()) else { continue };
            let index = loaded.open(&file);
            match kind {
                Kind::Flow => {
                    // A flow file that cannot be read still exists: workloads naming it are not wrong.
                    let flow = loaded.decode::<Flow>(index).unwrap_or_else(|| { loaded.unreadable.push(id.clone()); Flow::empty() });
                    if plan.flows.contains_key(&id) {
                        let reason = format!("flow `{id}` is also written in {MANIFEST} or in another included file; a flow id is used once");
                        loaded.skip(&file, "duplicate-flow", &reason);
                        loaded.report(Severity::Error, "duplicate-flow", index, &[], reason);
                        continue;
                    }
                    loaded.origins.push(Origin { prefix: vec!["flows".into(), id.clone()], file: index });
                    plan.flows.insert(id, flow);
                }
                Kind::Headers => {
                    let headers = loaded.decode::<IndexMap<String, String>>(index).unwrap_or_default();
                    if plan.shared.headers.contains_key(&id) {
                        let reason = format!("header set `{id}` is also written in {MANIFEST} or in another included file; an id is used once");
                        loaded.skip(&file, "duplicate-headers", &reason);
                        loaded.report(Severity::Error, "duplicate-headers", index, &[], reason);
                        continue;
                    }
                    loaded.origins.push(Origin { prefix: vec!["shared".into(), "headers".into(), id.clone()], file: index });
                    plan.shared.headers.insert(id, headers);
                }
                Kind::Fragment => {
                    let fragment = loaded.decode::<Fragment>(index).unwrap_or_else(|| { loaded.unreadable.push(id.clone()); Fragment { steps: Vec::new() } });
                    if plan.shared.transactions.contains_key(&id) {
                        let reason = format!("shared transaction `{id}` is also written in {MANIFEST} or in another included file; an id is used once");
                        loaded.skip(&file, "duplicate-fragment", &reason);
                        loaded.report(Severity::Error, "duplicate-fragment", index, &[], reason);
                        continue;
                    }
                    loaded.origins.push(Origin { prefix: vec!["shared".into(), "transactions".into(), id.clone()], file: index });
                    plan.shared.transactions.insert(id, fragment);
                }
            }
        }
        // Nothing is read that the manifest does not include: say which files that leaves out.
        covered.sort();
        for folder in PROJECT_FOLDERS {
            for file in yaml_files(&dir.join(folder), &loaded.buffers, false).files {
                if covered.binary_search(&file).is_err() {
                    let relative = slashed(file.strip_prefix(&dir).unwrap_or(&file));
                    let reason = format!("`{relative}` is not included by {MANIFEST}, so it is not read; add `{folder}/` or the file to `include`");
                    loaded.skip(&file, "not-included", &reason);
                    loaded.report(Severity::Warning, "not-included", 0, &["include".to_owned()], reason);
                }
            }
        }
        loaded.plan = Some(plan);
    } else if let Some(plan) = &loaded.plan
        && !plan.include.is_empty() {
        loaded.report(Severity::Error, "include-not-project", 0, &["include".to_owned()], format!("`include` is read only in a project's {MANIFEST}; this plan is a single file"));
    }
    let mut pending = Vec::new();
    if let Some(plan) = &loaded.plan {
        for (id, flow) in &plan.flows {
            for (key, steps) in [("setup", &flow.setup),("steps", &flow.steps),("teardown", &flow.teardown)] {
                includes(steps, &mut vec!["flows".into(), id.clone(), key.into()], &mut pending);
            }
        }
        for (id, fragment) in &plan.shared.transactions {
            includes(&fragment.steps, &mut vec!["shared".into(), "transactions".into(), id.clone(), "steps".into()], &mut pending);
        }
    }
    let mut stack = vec![normalise(&path)];
    for (file, at) in pending {
        load_fragment(&mut loaded, root_file, &file, &at, &mut stack);
    }
    loaded
}

/// The folders of a project whose files are flows, header sets and shared transactions.
pub const PROJECT_FOLDERS: [&str; 3] = ["flows", "shared/headers", "shared/transactions"];

/// What an included file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind { Flow, Headers, Fragment }

/// The schema a file's `$schema=` modeline names, as editors read it:
/// `# yaml-language-server: $schema=../schemas/flow.schema.json`.
pub fn modeline(text: &str) -> Option<&'static str> {
    let mut end = text.len().min(600);
    while !text.is_char_boundary(end) { end -= 1; }
    let head = &text[..end];
    let rest = &head[head.find("$schema=")? + "$schema=".len()..];
    // A fragment (`#/...`) or query after the file name does not change the schema.
    let value = rest.split_whitespace().next()?.split(['#', '?']).next()?;
    let name = value.rsplit(['/', '\\']).next()?.strip_suffix(".schema.json")?;
    ["plan", "flow", "fragment", "headers"].into_iter().find(|kind| *kind == name)
}

/// What a file is: its `$schema=` modeline says, else the folder it is in.
fn kind_of(file: &Path, text: Option<&str>) -> Result<Kind, String> {
    match text.and_then(modeline) {
        Some("flow") => return Ok(Kind::Flow),
        Some("headers") => return Ok(Kind::Headers),
        Some("fragment") => return Ok(Kind::Fragment),
        Some(_) => return Err("its `$schema` line says it is a whole plan, and a project has one plan: its manifest".to_owned()),
        None => {}
    }
    let folder = file.parent().map(slashed).unwrap_or_default();
    let within = |name: &str| folder == name || folder.ends_with(&format!("/{name}"));
    if within("shared/transactions") { Ok(Kind::Fragment) }
    else if within("shared/headers") { Ok(Kind::Headers) }
    else if within("flows") { Ok(Kind::Flow) }
    else { Err("a flow is in `flows/`, a header set in `shared/headers/` and a shared transaction in `shared/transactions/`; or the file says what it is with a `# yaml-language-server: $schema=.../flow.schema.json` line (`flow`, `headers` or `fragment`)".to_owned()) }
}

fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// The files the manifest's `include` entries name, in that order, each once, with what they
/// are; and every file an entry covers, also those whose kind is unknown.
fn included_files(loaded: &mut Loaded, dir: &Path, include: &[String]) -> (Vec<(PathBuf, Kind)>, Vec<PathBuf>) {
    let mut out: Vec<(PathBuf, Kind)> = Vec::new();
    let mut covered: Vec<PathBuf> = Vec::new();
    let mut hidden: Vec<(PathBuf, usize)> = Vec::new();
    let manifest = normalise(&dir.join(MANIFEST));
    // Links may point anywhere inside the project, not out of it.
    let root = std::fs::canonicalize(on_disk(dir)).ok();
    let escapes = |path: &Path| -> Option<PathBuf> {
        let root = root.as_ref()?;
        let real = std::fs::canonicalize(on_disk(path)).ok().or_else(|| {
            let parent = std::fs::canonicalize(on_disk(path.parent()?)).ok()?;
            Some(parent.join(path.file_name()?))
        })?;
        (!real.starts_with(root)).then_some(real)
    };
    for (index, entry) in include.iter().enumerate() {
        let at = ["include".to_owned(), index.to_string()];
        let listing = match include_matches(dir, entry, &loaded.buffers) {
            Ok(listing) => listing,
            Err(message) => {
                loaded.report(Severity::Error, "include-path", 0, &at, message);
                continue;
            }
        };
        if let Some(real) = listing.folder.as_deref().and_then(escapes) {
            loaded.report(Severity::Error, "include-path", 0, &at, format!("include `{entry}` leads outside the project folder (to {}); a link may point only inside the project", real.display()));
            continue;
        }
        // The manifest is the project, not one of its files.
        let files: Vec<PathBuf> = listing.files.into_iter().filter(|file| *file != manifest).collect();
        hidden.extend(listing.hidden.into_iter().map(|file| (file, index)));
        if files.is_empty() {
            loaded.report(Severity::Warning, "include-empty", 0, &at, format!("include `{entry}` matches no file"));
        }
        for file in files {
            if covered.contains(&file) { continue; }
            covered.push(file.clone());
            let relative = slashed(file.strip_prefix(dir).unwrap_or(&file));
            if let Some(real) = escapes(&file) {
                let reason = format!("included file `{relative}` leads outside the project folder (to {}); a link may point only inside the project", real.display());
                loaded.skip(&file, "include-path", &reason);
                loaded.report(Severity::Error, "include-path", 0, &at, reason);
                continue;
            }
            let text = loaded.buffers.get(&file).cloned().or_else(|| crate::archive::read_to_string(&file).ok());
            match kind_of(file.strip_prefix(dir).unwrap_or(&file), text.as_deref()) {
                Ok(kind) => out.push((file, kind)),
                Err(why) => {
                    let reason = format!("cannot tell what included file `{relative}` is: {why}");
                    loaded.skip(&file, "include-kind", &reason);
                    loaded.report(Severity::Error, "include-kind", 0, &at, reason);
                }
            }
        }
    }
    // A folder or pattern leaves hidden files out; say so, as they look included.
    let mut said: Vec<PathBuf> = Vec::new();
    for (file, index) in hidden {
        if covered.contains(&file) || said.contains(&file) { continue; }
        said.push(file.clone());
        let relative = slashed(file.strip_prefix(dir).unwrap_or(&file));
        let reason = format!("`{relative}` is not included by {MANIFEST}, so it is not read: its name starts with `.`, and a folder or pattern leaves hidden files out; name the file in `include` to read it");
        loaded.skip(&file, "not-included", &reason);
        loaded.report(Severity::Warning, "not-included", 0, &["include".to_owned(), index.to_string()], reason);
    }
    (out, covered)
}

/// What an `include` entry lists.
struct Listing {
    /// The YAML files it names.
    files: Vec<PathBuf>,
    /// Hidden YAML files (`.name.yaml`) a folder or pattern leaves out.
    hidden: Vec<PathBuf>,
    /// The folder a folder entry or pattern lists.
    folder: Option<PathBuf>,
}

/// The files one `include` entry names: a folder (every YAML file directly in it), a pattern
/// (`flows/checkout-*.yaml`, `**` across folders) or one file.
fn include_matches(dir: &Path, entry: &str, buffers: &Buffers) -> Result<Listing, String> {
    let text = entry.replace('\\', "/");
    let drive = text.as_bytes().get(1) == Some(&b':');
    if text.trim().is_empty() {
        return Err("an include is a folder, a pattern or a file, for example `flows/`".to_owned());
    }
    if text.starts_with('/') || drive || Path::new(entry).is_absolute() || text.split('/').any(|part| part == "..") {
        return Err(format!("include `{entry}` must stay inside the project folder: a path relative to {MANIFEST}, without `..`"));
    }
    let parts: Vec<&str> = text.split('/').filter(|part| !part.is_empty() && *part != ".").collect();
    let is_pattern = |part: &str| part.contains(['*', '?']);
    if let Some(first) = parts.iter().position(|part| is_pattern(part)) {
        // Only the folder before the first wildcard is listed.
        let base = real_case(dir, &parts[..first]);
        let deep = first + 1 < parts.len() || parts[first].contains("**");
        let pattern = base.strip_prefix(dir).map(slashed).unwrap_or_default().split('/').filter(|part| !part.is_empty()).chain(parts[first..].iter().copied()).collect::<Vec<_>>().join("/");
        let listing = yaml_files(&base, buffers, deep);
        let matching = |files: Vec<PathBuf>| files.into_iter().filter(|file| crate::pack::matches(&pattern, &slashed(file.strip_prefix(dir).unwrap_or(file)))).collect();
        return Ok(Listing { files: matching(listing.files), hidden: matching(listing.hidden), folder: Some(base) });
    }
    let path = real_case(dir, &parts);
    let folder = yaml_files(&path, buffers, false);
    if text.ends_with('/') || parts.is_empty() || !folder.files.is_empty() || !folder.hidden.is_empty() || is_folder(&path) {
        return Ok(Listing { folder: Some(path), ..folder });
    }
    if path == normalise(&dir.join(MANIFEST)) {
        return Err(format!("include `{entry}` is {MANIFEST} itself: `include` names the other files of the project"));
    }
    let files = if buffers.contains_key(&path) || crate::archive::is_file(&path) { vec![path] } else { Vec::new() };
    Ok(Listing { files, hidden: Vec::new(), folder: None })
}

/// `dir` joined with `parts`, each part spelled as the folder on disk spells it: on a file system
/// that ignores case, `Flows/Main.yaml` is `flows/main.yaml`. Parts not on disk stay as written.
fn real_case(dir: &Path, parts: &[&str]) -> PathBuf {
    let mut path = normalise(dir);
    for part in parts {
        let name = if crate::archive::find(&path.join(part)).is_some() {
            None
        } else {
            let names: Vec<String> = std::fs::read_dir(on_disk(&path)).into_iter().flatten().flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
            if names.iter().any(|name| name == part) { None } else { names.into_iter().find(|name| name.to_lowercase() == part.to_lowercase()) }
        };
        path.push(name.as_deref().unwrap_or(part));
    }
    path
}

/// A folder as the file system takes it: an empty path (the folder of a manifest named
/// without one, `bt check breaktest.yaml`) is the current folder.
fn on_disk(path: &Path) -> &Path {
    if path.as_os_str().is_empty() { Path::new(".") } else { path }
}

fn is_folder(path: &Path) -> bool {
    match crate::archive::find(path) {
        Some((archive, folder)) => archive.files().any(|file| file.strip_prefix(folder.as_str()).is_some_and(|rest| rest.starts_with('/'))),
        None => on_disk(path).is_dir(),
    }
}

/// Whether a file name ends in `.yaml` or `.yml`, in any case.
pub fn is_yaml(path: &Path) -> bool {
    path.extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("yaml") || x.eq_ignore_ascii_case("yml"))
}

/// The YAML files directly in `dir` (or anywhere under it when `deep`), sorted by path. Files
/// only in `buffers` (new, not saved yet) and in a packed project count too. Hidden files and
/// folders (named `.something`) are left out the same way for all of them: hidden files directly
/// in a listed folder are returned apart, those in hidden folders not at all.
fn yaml_files(dir: &Path, buffers: &Buffers, deep: bool) -> Listing {
    let dir = normalise(dir);
    let mut found: Vec<PathBuf> = Vec::new();
    match crate::archive::find(&dir) {
        // A packed project: its files under this folder of the archive.
        Some((archive, folder)) => found.extend(archive.files().map(|file| archive.path.join(file)).filter(|file| !folder.starts_with("..") && file.strip_prefix(archive.path.join(&folder)).is_ok())),
        None => {
            fn walk(dir: &Path, deep: bool, out: &mut Vec<PathBuf>) {
                for entry in std::fs::read_dir(on_disk(dir)).into_iter().flatten().flatten() {
                    let path = dir.join(entry.file_name());
                    match entry.file_type() {
                        Ok(kind) if kind.is_dir() => if deep && !entry.file_name().to_string_lossy().starts_with('.') { walk(&path, deep, out) },
                        _ => if path.is_file() { out.push(path) },
                    }
                }
            }
            walk(&dir, deep, &mut found);
        }
    }
    found.extend(buffers.keys().filter(|file| file.strip_prefix(&dir).is_ok()).cloned());
    let mut listing = Listing { files: Vec::new(), hidden: Vec::new(), folder: None };
    for file in found.iter().map(|file| normalise(file)) {
        let Ok(rest) = file.strip_prefix(&dir) else { continue };
        let names: Vec<String> = rest.components().map(|part| part.as_os_str().to_string_lossy().into_owned()).collect();
        let Some((name, folders)) = names.split_last() else { continue };
        if !is_yaml(&file) || (!deep && !folders.is_empty()) || folders.iter().any(|folder| folder.starts_with('.')) { continue; }
        if name.starts_with('.') { listing.hidden.push(file) } else { listing.files.push(file) }
    }
    for list in [&mut listing.files, &mut listing.hidden] {
        list.sort();
        list.dedup();
    }
    listing
}

fn load_fragment(loaded: &mut Loaded, from: usize, file: &str, at: &[String], stack: &mut Vec<PathBuf>) {
    let target = normalise(&loaded.dir_of(from).join(file));
    if stack.contains(&target) {
        loaded.report(Severity::Error, "include-cycle", from, at, format!("`{file}` includes itself, directly or through another file"));
        return;
    }
    if loaded.fragments.contains_key(&target) {
        return;
    }
    // A project's shared block can also be included by its file; it was read already.
    if let Some(index) = loaded.files.iter().position(|f| f.path == target) {
        if loaded.origins.iter().any(|o| o.file == index && o.prefix[1] == "transactions")
            && let Some(fragment) = loaded.decode::<Fragment>(index) {
                loaded.fragments.insert(target, (index, fragment));
            }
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
