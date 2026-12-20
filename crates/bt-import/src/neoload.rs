//! NeoLoad projects: a project folder (with its `.nlp` file and `config/repository.xml`) or a
//! ZIP export of one. Each User Path becomes a thread group of a BreakTest JMX built in memory
//! ([`build`]), which the JMX conversion then turns into flows like any other plan: one place
//! decides how requests, extractors, assertions, loops and conditions are written.
//!
//! What has no JMX counterpart is never dropped silently: it is listed in [`Read::notes`], and
//! the TypeScript import puts it in the report as not converted.

mod build;
mod java;
pub mod results;
mod tree;

use crate::Error;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use tree::N;

/// Options of the conversion.
#[derive(Debug, Clone)]
pub struct Options {
    /// The uids of the User Paths to convert; all of them when empty.
    pub user_paths: Vec<String>,
    /// Connect and response timeouts of every request, in milliseconds.
    pub connect_timeout_ms: u64,
    pub response_timeout_ms: u64,
    /// In a ZIP of several projects, the one to convert: its folder or `.nlp` name.
    pub project: Option<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            user_paths: Vec::new(),
            connect_timeout_ms: 10_000,
            response_timeout_ms: 60_000,
            project: None,
        }
    }
}

/// A User Path of the project, for choosing what to convert.
#[derive(Debug, Clone, serde::Serialize)]
pub struct UserPath {
    pub uid: String,
    pub name: String,
    pub transactions: usize,
    pub requests: usize,
    /// The JavaScript actions, by name; they need translating after the import.
    pub scripts: Vec<String>,
}

/// Something of the NeoLoad project that the JMX does not carry.
#[derive(Debug, Clone)]
pub struct Note {
    /// The NeoLoad element, as `neoload:<tag>`.
    pub element: String,
    /// Where it is: the User Path and containers down to it.
    pub path: String,
    pub reason: String,
    /// Converted, but to check; else not converted.
    pub review: bool,
}

/// A converted project.
pub struct Read {
    /// The BreakTest JMX the User Paths became.
    pub jmx: String,
    /// Files of the project the JMX refers to (CSV data), by their path in the project.
    pub files: Vec<(String, Vec<u8>)>,
    pub notes: Vec<Note>,
    /// What NeoLoad recorded for the requests of the JMX, by the request's uid (which the
    /// sampler names as its `BreakTest.recording.exchangeId`).
    pub recordings: Vec<(String, crate::recorded::Recording)>,
}

/// Whether `path` is a NeoLoad project: its `.nlp` file, its folder, or a ZIP of either (also
/// a ZIP of only its configuration, which holds `repository.xml`).
pub fn is_project(path: &Path) -> bool {
    if path.is_dir() {
        return ["config.zip", "config/repository.xml", "repository.xml"]
            .iter()
            .any(|name| path.join(name).is_file());
    }
    match extension(path).as_deref() {
        Some("nlp") => true,
        Some("zip") => Outer::open(path).is_ok_and(|outer| {
            outer
                .names()
                .iter()
                .any(|n| n.ends_with(".nlp") || basename(n) == "repository.xml")
        }),
        _ => false,
    }
}

/// The User Paths of the project at `path` (with `project`, the one of a ZIP of several).
pub fn user_paths(path: &Path, project: Option<&str>) -> Result<Vec<UserPath>, Error> {
    Project::load(path, project)?.user_paths()
}

/// Converts the project at `path` into a BreakTest JMX.
pub fn read(path: &Path, options: &Options) -> Result<Read, Error> {
    read_with_progress(path, options, crate::ImportProgress::SILENT)
}

pub(crate) fn read_with_progress(
    path: &Path,
    options: &Options,
    progress: crate::ImportProgress<'_>,
) -> Result<Read, Error> {
    let project = Project::load(path, options.project.as_deref())?;
    progress.stage("Preparing NeoLoad User Paths");
    let mut notes = Vec::new();
    let mut files = Vec::new();
    let jmx = build::jmx(&project, options, &mut notes, &mut files, progress)?;
    // The files the JMX names, so that they land in the project like an archive's: bodies that
    // are not text, the recorded or uploaded parts of multipart bodies, and data files.
    let mut parts = BTreeSet::new();
    for action in &project.root.children {
        if let Some(bytes) = build::binary_body(action) {
            files.push((build::body_file(action), bytes));
        }
        for part in action.child("multiparts").iter().flat_map(|m| &m.children) {
            let name = part.a("attachedFilename", "");
            if part.tag != "multipart-string"
                && !name.is_empty()
                && parts.insert(name)
                && let Some(bytes) = project.file(name)
            {
                files.push((name.replace('\\', "/"), bytes));
            }
        }
    }
    for variable in project.root.all("variable-file") {
        let name = variable.a("filename", "");
        if name.is_empty() {
            continue;
        }
        match project.file(name) {
            Some(bytes) => files.push((name.replace('\\', "/"), bytes)),
            None => notes.push(Note {
                element: "neoload:variable-file".into(),
                path: variable.a("name", "variable").into(),
                reason: format!("the data file `{name}` is not in the project; copy it into data/"),
                review: true,
            }),
        }
    }
    let source = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let recordings = recordings(&project, &jmx, &source, progress);
    Ok(Read {
        jmx,
        files,
        notes,
        recordings,
    })
}

/// The recordings of the requests the JMX carries: the request as NeoLoad recorded it
/// (`recorded-requests/req_<uid>.txt`: the request line, headers, a blank line and the body),
/// the response's status line and headers (kept in the project's configuration) and its body
/// (`recorded-responses/res_<uid>…`).
fn recordings(
    project: &Project,
    jmx: &str,
    source: &str,
    progress: crate::ImportProgress<'_>,
) -> Vec<(String, crate::recorded::Recording)> {
    let marked =
        regex::Regex::new(&format!(r#"name="{}">([^<]+)<"#, build::RECORDING)).expect("pattern");
    let uids: BTreeSet<&str> = marked
        .captures_iter(jmx)
        .map(|c| c.get(1).unwrap().as_str())
        .collect();
    let total = uids.len();
    let mut records = Vec::with_capacity(total);
    progress.count("Reading recorded exchanges", 0, total);
    for (index, uid) in uids.into_iter().enumerate() {
        if let Some(action) = project.by_uid.get(uid) {
            records.push((uid.to_owned(), recording(project, action, source)));
        }
        progress.count("Reading recorded exchanges", index + 1, total);
    }
    records
}

fn recording(project: &Project, a: &N, source: &str) -> crate::recorded::Recording {
    use crate::recorded::{Body, Recording, Request, Response, VERSION};
    let file = |tag: &str| {
        a.child(tag)
            .map(|n| n.text.trim().to_owned())
            .filter(|name| !name.is_empty())
            .map(|name| (name.clone(), project.files.recorded(&name)))
    };
    let body = |headers: &[String], bytes: Vec<u8>| {
        let mime = header(headers, "content-type")
            .map(|v| v.split(';').next().unwrap_or("").trim().to_owned())
            .unwrap_or_default();
        Body::new(&mime, bytes)
    };
    let omitted = |name: &str, why: String| Body {
        omitted: Some(format!("{name} {why}")),
        ..Default::default()
    };

    let mut request = Request {
        method: a.a("method", "GET").to_ascii_uppercase(),
        url: a.a("path", "/").to_owned(),
        ..Default::default()
    };
    let mut sent = None;
    match file("requestContentFileDescription") {
        Some((_, Some(Ok(bytes)))) => {
            let (head, rest) = split_message(&bytes);
            let mut lines = head.lines();
            if let Some(first) = lines.next() {
                let mut parts = first.split_whitespace();
                if let (Some(method), Some(url)) = (parts.next(), parts.next()) {
                    request.method = method.to_owned();
                    request.url = url.to_owned();
                }
                request.http_version = parts.next().unwrap_or("").to_owned();
            }
            request.headers = lines
                .filter(|l| l.contains(':'))
                .map(str::to_owned)
                .collect();
            sent = (!rest.is_empty()).then(|| rest.to_vec());
        }
        Some((name, Some(Err(size)))) => request.body = Some(omitted(&name, too_large(size))),
        _ => {}
    }
    if request.body.is_none() {
        request.body = sent
            .or_else(|| build::request_body(a))
            .map(|bytes| body(&request.headers, bytes));
    }

    let mut response = Response::default();
    if let Some(raw) = a.child("responseHeaders") {
        let text = raw.text.replace('\r', "");
        let mut lines = text.lines();
        if let Some(first) = lines.next() {
            let mut parts = first.splitn(3, ' ');
            response.http_version = parts.next().unwrap_or("").to_owned();
            response.status = parts
                .next()
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0);
            response.status_text = parts.next().unwrap_or("").trim().to_owned();
        }
        response.headers = lines
            .map(str::trim_end)
            .filter(|l| l.contains(':'))
            .map(str::to_owned)
            .collect();
    }
    if let Ok(code) = a.a("recordedResponseCode", "").parse() {
        response.status = code;
    }
    response.body = match file("responsePageFileDescription") {
        Some((_, Some(Ok(bytes)))) => Some(body(&response.headers, bytes)),
        Some((name, Some(Err(size)))) => Some(omitted(&name, too_large(size))),
        Some((name, None)) => Some(omitted(&name, "is not in the project".into())),
        None => None,
    };
    Recording {
        version: VERSION,
        id: String::new(),
        source: source.to_owned(),
        request,
        response,
        ..Default::default()
    }
}

fn too_large(size: u64) -> String {
    format!(
        "is {} MiB, larger than {} MiB",
        size / 1024 / 1024,
        crate::recorded::BODY_LIMIT / 1024 / 1024
    )
}

fn header<'a>(headers: &'a [String], name: &str) -> Option<&'a str> {
    headers.iter().find_map(|h| {
        let (n, v) = h.split_once(':')?;
        n.trim().eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

/// A recorded message's head (as text) and body: they part at the first empty line.
fn split_message(bytes: &[u8]) -> (String, &[u8]) {
    let at = bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|i| (i, i + 4))
        .or_else(|| {
            bytes
                .windows(2)
                .position(|w| w == b"\n\n")
                .map(|i| (i, i + 2))
        });
    let (head, body) = match at {
        Some((end, start)) => (&bytes[..end], &bytes[start..]),
        None => (bytes, &[][..]),
    };
    (String::from_utf8_lossy(head).replace('\r', ""), body)
}

fn extension(path: &Path) -> Option<String> {
    path.extension().map(|e| e.to_string_lossy().to_lowercase())
}

/// The last part of a path in the project, which NeoLoad writes with either slash.
fn basename(s: &str) -> &str {
    s.rsplit(['/', '\\']).next().unwrap_or(s)
}

/// Where the files of a project are: a folder, or a ZIP. They are read when asked for; a
/// project holds recorded responses and results the conversion does not need.
enum Outer {
    Folder {
        root: PathBuf,
        names: Vec<String>,
    },
    Zip {
        zip: Box<std::cell::RefCell<zip::ZipArchive<std::fs::File>>>,
        names: Vec<String>,
    },
}

impl Outer {
    fn open(path: &Path) -> Result<Self, Error> {
        if path.is_dir() {
            let mut names = Vec::new();
            fn walk(root: &Path, dir: &Path, names: &mut Vec<String>, depth: usize) {
                // The depth keeps a stray link from walking the disk; results and recordings
                // are many files that a conversion never reads.
                if depth > 8 || names.len() > 500_000 {
                    return;
                }
                let Ok(entries) = std::fs::read_dir(dir) else {
                    return;
                };
                for entry in entries.flatten() {
                    let path = entry.path();
                    let Ok(kind) = entry.file_type() else {
                        continue;
                    };
                    let name = entry.file_name();
                    if kind.is_dir() && !SKIPPED.contains(&name.to_string_lossy().as_ref()) {
                        walk(root, &path, names, depth + 1);
                    } else if kind.is_file()
                        && let Ok(relative) = path.strip_prefix(root)
                    {
                        names.push(relative.to_string_lossy().replace('\\', "/"));
                    }
                }
            }
            walk(path, path, &mut names, 0);
            return Ok(Outer::Folder {
                root: path.to_owned(),
                names,
            });
        }
        let file = std::fs::File::open(path).map_err(crate::error::io("cannot read", path))?;
        let zip = zip::ZipArchive::new(file)
            .map_err(|e| format!("{} is not a readable ZIP: {e}", path.display()))?;
        let mut names = Vec::new();
        for name in zip.file_names() {
            let name = name.map_err(|e| format!("{}: {e}", path.display()))?;
            if !name.ends_with('/') {
                names.push(name.into_owned());
            }
        }
        Ok(Outer::Zip {
            zip: Box::new(std::cell::RefCell::new(zip)),
            names,
        })
    }

    fn names(&self) -> &[String] {
        match self {
            Outer::Folder { names, .. } | Outer::Zip { names, .. } => names,
        }
    }

    fn read(&self, name: &str) -> Option<Vec<u8>> {
        match self {
            Outer::Folder { root, .. } => std::fs::read(root.join(name)).ok(),
            Outer::Zip { zip, .. } => {
                let mut zip = zip.borrow_mut();
                let mut entry = zip.by_name(name).ok()?;
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).ok()?;
                Some(bytes)
            }
        }
    }
}

/// Folders of a project that hold what was recorded or run, never what the conversion reads.
const SKIPPED: [&str; 5] = [
    "results",
    "recorded-requests",
    "recorded-screenshots",
    "recorded-resources",
    ".git",
];

/// A project's files: its folder (in a folder or a ZIP), and its configuration, which NeoLoad
/// keeps in a `config.zip` in that folder.
struct Files {
    outer: Outer,
    /// The project's folder in `outer`: empty, or ending in `/`.
    root: String,
    /// The entries of `config.zip`, when the project has one.
    config: Vec<(String, Vec<u8>)>,
}

impl Files {
    /// The project at `path`: a folder, a ZIP, or the `.nlp` file in a folder.
    fn open(path: &Path, project: Option<&str>) -> Result<Self, Error> {
        let nlp = extension(path).as_deref() == Some("nlp");
        let outer = Outer::open(if nlp {
            path.parent().unwrap_or(Path::new("."))
        } else {
            path
        })?;
        let root = if nlp {
            String::new()
        } else {
            project_root(&outer, path, project)?
        };
        // NeoLoad names the configuration in the .nlp; config.zip unless it says otherwise.
        let description = outer
            .names()
            .iter()
            .find(|n| n.starts_with(&root) && n.ends_with(".nlp") && !n[root.len()..].contains('/'))
            .and_then(|n| outer.read(n))
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        let config_name = description
            .lines()
            .find_map(|l| l.trim().strip_prefix("project.config.path="))
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .unwrap_or("config.zip");
        let mut config = Vec::new();
        if let Some(bytes) = outer.read(&format!("{root}{config_name}")) {
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))
                .map_err(|e| format!("{root}{config_name} is not a readable ZIP: {e}"))?;
            for i in 0..zip.len() {
                let mut entry = zip.by_index(i).map_err(|e| format!("{config_name}: {e}"))?;
                if entry.is_dir() {
                    continue;
                }
                let mut bytes = Vec::new();
                entry
                    .read_to_end(&mut bytes)
                    .map_err(|e| format!("{config_name}: {e}"))?;
                let name = entry.name().map_err(|e| format!("{config_name}: {e}"))?;
                config.push((name.into_owned(), bytes));
            }
        }
        Ok(Files {
            outer,
            root,
            config,
        })
    }

    /// The project's configuration file `name` (`repository.xml`, `scenario.xml`).
    fn config(&self, name: &str) -> Option<String> {
        let bytes = self
            .config
            .iter()
            .filter(|(n, _)| basename(n) == name)
            .min_by_key(|(n, _)| n.matches('/').count())
            .map(|(_, b)| b.clone())
            .or_else(|| self.find(name).and_then(|found| self.outer.read(&found)))?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// The file `name` (a path from the project's folder, as NeoLoad writes it): there, else
    /// the least nested file of its name in the project.
    fn find(&self, name: &str) -> Option<String> {
        let name = name.replace('\\', "/");
        let name = name.trim_start_matches("./");
        let names = self.outer.names();
        let exact = format!("{}{name}", self.root);
        if names.contains(&exact) {
            return Some(exact);
        }
        names
            .iter()
            .filter(|n| n.starts_with(&self.root) && basename(n) == basename(name))
            .filter(|n| !n.ends_with(".bak"))
            .min_by_key(|n| n.matches('/').count())
            .cloned()
    }

    fn read(&self, name: &str) -> Option<Vec<u8>> {
        self.find(name)
            .and_then(|found| self.outer.read(&found))
            .or_else(|| {
                self.config
                    .iter()
                    .find(|(n, _)| basename(n) == basename(name))
                    .map(|(_, b)| b.clone())
            })
    }

    /// A file of the project's recordings (`recorded-requests/…`, `recorded-responses/…`):
    /// read where the project's description says, which the listing of a folder leaves out.
    /// Its size instead of its bytes when it is larger than a recording keeps.
    fn recorded(&self, name: &str) -> Option<Result<Vec<u8>, u64>> {
        let name = format!(
            "{}{}",
            self.root,
            name.replace('\\', "/").trim_start_matches("./")
        );
        if name.split('/').any(|part| part == "..") {
            return None;
        }
        let limit = crate::recorded::BODY_LIMIT as u64;
        let size = match &self.outer {
            Outer::Folder { root, .. } => std::fs::metadata(root.join(&name)).ok()?.len(),
            Outer::Zip { zip, .. } => zip.borrow_mut().by_name(&name).ok()?.size(),
        };
        if size > limit {
            return Some(Err(size));
        }
        self.outer.read(&name).map(Ok)
    }

    fn text(&self, name: &str) -> Option<String> {
        self.read(name)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
    }
}

/// The folder of the project in a folder or ZIP: where its `.nlp` is, else where its
/// configuration is. A ZIP of several projects is refused rather than guessed.
fn project_root(outer: &Outer, path: &Path, project: Option<&str>) -> Result<String, Error> {
    let folder = |n: &str| {
        n.rsplit_once('/')
            .map(|(d, _)| format!("{d}/"))
            .unwrap_or_default()
    };
    let depth = |n: &&String| n.matches('/').count();
    let mut nlps: Vec<&String> = outer
        .names()
        .iter()
        .filter(|n| n.ends_with(".nlp"))
        .collect();
    nlps.sort_by_key(depth);
    if let Some(wanted) = project {
        let stem = |n: &str| basename(n).trim_end_matches(".nlp").to_owned();
        return nlps
            .iter()
            .find(|n| stem(n) == wanted)
            .map(|n| folder(n))
            .ok_or_else(|| {
                format!(
                    "{} has no NeoLoad project `{wanted}`; it has {}",
                    path.display(),
                    nlps.iter().map(|n| stem(n)).collect::<Vec<_>>().join(", ")
                )
                .into()
            });
    }
    match nlps.as_slice() {
        [] => {}
        [one] => return Ok(folder(one)),
        [first, second, ..] if depth(first) < depth(second) => return Ok(folder(first)),
        several => {
            return Err(format!(
                "{} holds {} NeoLoad projects ({}); unpack the one to convert and give its .nlp, or name it with `bt import-neoload --project-name`",
                path.display(),
                several.len(),
                several
                    .iter()
                    .map(|n| n.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
            .into());
        }
    }
    let config = outer
        .names()
        .iter()
        .filter(|n| basename(n) == "repository.xml" || basename(n) == "config.zip")
        .min_by_key(depth)
        .ok_or_else(|| {
            format!(
                "{} is not a NeoLoad project: it has no .nlp, config.zip or repository.xml",
                path.display()
            )
        })?;
    let dir = folder(config);
    // config/repository.xml sits in the project's config folder.
    Ok(dir
        .strip_suffix("config/")
        .map(str::to_owned)
        .unwrap_or(dir))
}

/// Top-level elements of a repository that are settings of the infrastructure, not actions.
const SETTINGS: [&str; 8] = [
    "lg-host",
    "me-host",
    "monitored-host-system",
    "monitored-host",
    "connection-system",
    "zone",
    "zones",
    "population",
];

pub(crate) struct Project {
    root: N,
    by_uid: BTreeMap<String, N>,
    /// The HTTP servers by uid; apart, since a load generator or monitor can share its uid.
    servers: BTreeMap<String, N>,
    files: Files,
    /// The scenario's runtime policy: its think time setting applies to every User Path.
    runtime: Option<N>,
    /// The folder the project or its ZIP is in, where a ZIP of only the configuration leaves
    /// the scripts.
    beside: PathBuf,
}

impl Project {
    fn load(path: &Path, project: Option<&str>) -> Result<Self, Error> {
        let files = Files::open(path, project)?;
        let text = files.config("repository.xml").ok_or_else(|| {
            format!(
                "{} is not a NeoLoad project: there is no repository.xml",
                path.display()
            )
        })?;
        let root = N::parse(&text, "repository.xml")?;
        let mut by_uid = BTreeMap::new();
        let mut servers = BTreeMap::new();
        for n in &root.children {
            let Some(uid) = n.attrs.get("uid") else {
                continue;
            };
            if n.tag == "http-server" {
                servers.insert(uid.clone(), n.clone());
            } else if !SETTINGS.contains(&n.tag.as_str()) {
                by_uid.insert(uid.clone(), n.clone());
            }
        }
        let runtime = match files.config("scenario.xml") {
            Some(text) => {
                fn find(n: &N) -> Option<N> {
                    if n.tag == "runtime-policy" {
                        Some(n.clone())
                    } else {
                        n.children.iter().find_map(find)
                    }
                }
                find(&N::parse(&text, "scenario.xml")?)
            }
            None => None,
        };
        let folder = if extension(path).as_deref() == Some("nlp") {
            path.parent().unwrap_or(Path::new("."))
        } else {
            path
        };
        let beside = folder.parent().unwrap_or(Path::new(".")).to_owned();
        Ok(Self {
            root,
            by_uid,
            servers,
            files,
            runtime,
            beside,
        })
    }

    /// The elements a container refers to, in order.
    fn refs<'a>(&'a self, n: &N) -> Vec<&'a N> {
        n.children
            .iter()
            .filter_map(|r| match r.tag.as_str() {
                "weighted-embedded-action" => self.by_uid.get(r.a("uid", "")),
                "embedded-action" => self.by_uid.get(r.text.trim()),
                _ => None,
            })
            .collect()
    }

    fn container<'a>(&'a self, vu: &N, which: &str) -> Vec<&'a N> {
        vu.child(which).map(|n| self.refs(n)).unwrap_or_default()
    }

    /// The requests of a page.
    fn pages<'a>(&'a self, n: &N) -> Vec<&'a N> {
        self.refs(n)
            .into_iter()
            .filter(|n| n.tag == "http-action")
            .collect()
    }

    fn walk<'a>(
        &'a self,
        items: Vec<&'a N>,
        out: &mut Vec<&'a N>,
        depth: usize,
    ) -> Result<(), Error> {
        if depth > 64 || out.len() > 200_000 {
            return Err("the NeoLoad action graph is cyclic or nests deeper than 64 levels".into());
        }
        for n in items {
            out.push(n);
            match n.tag.as_str() {
                "basic-logical-action-container"
                | "random-logical-action-container"
                | "loop-action"
                | "while-action" => self.walk(self.refs(n), out, depth + 1)?,
                "if-action" => {
                    for branch in ["then-container", "else-container"] {
                        if let Some(n) = n.child(branch) {
                            self.walk(self.refs(n), out, depth + 1)?;
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Every action of a User Path, nested ones too, in the order they appear.
    fn all_actions<'a>(&'a self, vu: &N) -> Result<Vec<&'a N>, Error> {
        let mut out = vec![];
        for which in ["init-container", "actions-container", "end-container"] {
            self.walk(self.container(vu, which), &mut out, 0)?;
        }
        Ok(out)
    }

    /// A file the project refers to (a script, a data file): in the project, else beside it.
    fn file(&self, name: &str) -> Option<Vec<u8>> {
        let absolute = Path::new(name);
        if absolute.is_absolute() && absolute.is_file() {
            return std::fs::read(absolute).ok();
        }
        self.files.read(name).or_else(|| {
            let name = name.replace('\\', "/");
            [self.beside.join(&name), self.beside.join(basename(&name))]
                .into_iter()
                .find_map(|path| std::fs::read(path).ok())
        })
    }

    /// The text of a JavaScript action's file.
    fn script(&self, name: &str) -> Option<String> {
        self.file(name)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
    }

    fn users(&self, selected: &[String]) -> Result<Vec<&N>, Error> {
        let known: BTreeSet<&str> = self
            .root
            .all("virtual-user")
            .map(|n| n.a("uid", ""))
            .collect();
        if let Some(missing) = selected.iter().find(|s| !known.contains(s.as_str())) {
            return Err(format!(
                "the project has no User Path `{missing}`; it has {}",
                known.iter().copied().collect::<Vec<_>>().join(", ")
            )
            .into());
        }
        let users: Vec<&N> = self
            .root
            .all("virtual-user")
            .filter(|n| selected.is_empty() || selected.iter().any(|s| s == n.a("uid", "")))
            .collect();
        if users.is_empty() {
            return Err("the NeoLoad project has no User Path to convert".into());
        }
        Ok(users)
    }

    fn user_paths(&self) -> Result<Vec<UserPath>, Error> {
        let mut out = vec![];
        for vu in self.root.all("virtual-user") {
            let actions = self.all_actions(vu)?;
            out.push(UserPath {
                uid: vu.a("uid", "UserPath").into(),
                name: vu.a("name", vu.a("uid", "UserPath")).into(),
                transactions: actions
                    .iter()
                    .filter(|n| n.tag == "basic-logical-action-container")
                    .count(),
                requests: actions
                    .iter()
                    .map(|n| match n.tag.as_str() {
                        "http-page" => self.pages(n).len(),
                        "http-action" => 1,
                        _ => 0,
                    })
                    .sum(),
                scripts: actions
                    .iter()
                    .filter(|n| n.tag == "js-action")
                    .map(|n| n.a("name", "JavaScript").to_owned())
                    .collect(),
            });
        }
        Ok(out)
    }
}
