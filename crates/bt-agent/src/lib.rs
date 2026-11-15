//! Bounded stdio MCP tools for a single plan folder. Stdout is protocol only.
mod document;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
const MAX_FILE: u64 = 8 * 1024 * 1024;
const MAX_MESSAGE: u64 = 16 * 1024 * 1024;
const MAX_EVENTS: usize = 2000;
type Result<T> = std::result::Result<T, String>;

pub const GUIDE: &str = r#"# BreakTest agent guide
Start with plan_open, plan_outline and plan_check. Node paths are arrays such as
["flows","shop","steps","0","request","path"]. Read node_get before editing.
Every edit requires expectedText equal to the latest document text returned by plan_open.
Plans are format version 3 (`version: 3`), written in the order tests, profiles, shared, flows.
A profile holds the settings requests start from (`http` with baseUrl and timeouts, `headers`,
`cookies`, `scripts`, `variables`, `files`); there is no top-level `defaults`. A flow can replace
profile settings under `overrides` (http, headers, variables), name the `profile` its validation
runs use, and set `onError: continue` (default `stop`: a failed step ends the iteration).
`shared.headers.<id>` are header sets a request adds with `useHeaders: [id]`;
`shared.transactions.<id>` are steps run with `call: <id>`. A request's name defaults to its path.
A test has a required `duration` (the hard stop), an optional `profile` and `flows`, a list of
`{flow, stages, loops, duration, pacing}` entries: closed stages are `{users, ramp, hold}`, with
`model: open` they are `{rate, rampTo, ramp}`; the last stage holds until the test ends.
Projects: a folder with breaktest.yaml (tests, profiles). Each flow is a file flows/<id>.yaml
(name, profile, onError, overrides, setup, steps, teardown), each shared transaction
shared/transactions/<id>.yaml (steps, run with `call: <id>`) and each header set
shared/headers/<id>.yaml (a mapping of header name to value). Pass `file` (for example
"flows/checkout.yaml") to plan_open and the node/patch tools to work on one; paths are then
inside that file, e.g. ["steps","0","request"]. Outline nodes and diagnostics name their file.
Every relative path (CSV, scripts, include) is relative to the project folder. Add or remove
flows, shared transactions and header sets with file_create and file_delete instead of writing
them into breaktest.yaml. Run events carry sourceFile and sourceFilePath for steps written in
flow and shared files. validate without `test` runs every flow once; run_start needs `test`.
Use node_set for scalar fields, node_add for mapping/list entries, node_remove or node_move
for block nodes. plan_patch replaces one unique exact text passage and preserves all other bytes.
With Studio open, edits apply directly to the live YAML buffer and refresh its UI; then reopen.
Without Studio, edits are saved atomically. Never rewrite unrelated comments or settings.
Validate runs one user/iteration, asynchronously; poll run_status and call run_stop to cancel.
Validation is bounded by timeoutSeconds (default 30, maximum 120); it can contact test endpoints.
Scripts require server startup --allow-scripts: they are trusted executable code, not sandboxed.
Load runs require --allow-load. Read validation events (may contain credentials) to find failed
assertions, wire request/response and script errors. Per-step extracted-variable snapshots
are not available in current engine events; script_run returns resulting variables. Use response_search
to find a token in captured responses, then add a native extractor and replace later uses.
Use schema, functions, feature_doc and script_api for the installed engine's actual API.
For a broken extractor: validate, inspect the failed response, fix one field, check, validate.
For untranslated Groovy: read source with script_get, consult script_api, write JavaScript via
script_set, validate against recorded expectations. Use script_run to test a JavaScript file against supplied response/variables, then poll run_status.
Translation-cache adapters await WP7 contracts; do not mark translations reviewed.
All file tools are confined to --root. No plans or recordings are uploaded by this server.
"#;

pub struct Server {
    root: PathBuf,
    /// The open plan: a single plan file, or a project's breaktest.yaml.
    plan: Option<PathBuf>,
    /// The project folder when the open plan is a project.
    project: Option<PathBuf>,
    exe: PathBuf,
    allow_load: bool,
    allow_scripts: bool,
    run: Option<Run>,
}
struct Capture {
    events: Vec<Value>,
    bytes: usize,
    truncated: bool,
    readers: usize,
}
struct Run {
    child: Arc<Mutex<Child>>,
    events: Arc<Mutex<Capture>>,
    started: Instant,
    timeout: Duration,
    exit: Option<String>,
    temporary: Option<PathBuf>,
    source_offset: Option<(String, usize)>,
    /// In a project: plan places that are whole files (`["flows","checkout"]`), with the file.
    origins: Vec<(Vec<String>, String)>,
}
impl Run {
    fn mapped_events(&self, events: &[Value]) -> Vec<Value> {
        events
            .iter()
            .cloned()
            .map(|mut event| {
                if let Some((flow, offset)) = &self.source_offset {
                    if let Some(path) = event.get_mut("sourcePath").and_then(Value::as_array_mut) {
                        if path.len() >= 4
                            && path[0] == "flows"
                            && path[1] == flow.as_str()
                            && path[2] == "steps"
                        {
                            if let Some(index) =
                                path[3].as_str().and_then(|i| i.parse::<usize>().ok())
                            {
                                path[3] = json!((index + offset).to_string());
                            }
                        }
                    }
                }
                // In a project, also name the file the step is written in and its place there.
                let place = event.get("sourcePath").and_then(Value::as_array).map(|p| p.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect::<Vec<_>>());
                if let Some(place) = place
                    && let Some((prefix, file)) = self.origins.iter().find(|(prefix, _)| place.starts_with(prefix)) {
                        event["sourceFile"] = json!(file);
                        event["sourceFilePath"] = json!(place[prefix.len()..]);
                    }
                event
            })
            .collect()
    }
}
impl Drop for Run {
    fn drop(&mut self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(path) = &self.temporary {
            let _ = fs::remove_file(path);
        }
    }
}
/// Where a document tool reads a file from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Doc {
    /// Studio's editor buffer: edits go to Studio and stay unsaved there.
    Live,
    /// Unsaved text Studio keeps for a file that is not in its editor: read only.
    Unsaved,
    Disk,
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn string<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v.get(k)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("Missing string argument: {k}"))
}
fn path_arg(v: &Value, k: &str) -> Result<Vec<String>> {
    v.get(k)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("Missing path array: {k}"))?
        .iter()
        .map(|x| {
            x.as_str()
                .map(str::to_owned)
                .ok_or("Path segments must be strings".into())
        })
        .collect()
}
/// Why the server will not run a plan: its file references, one per line.
fn refused(problems: &[String]) -> String {
    format!(
        "The plan refers to files the agent server cannot use; fix these references (node_set) first:\n- {}",
        problems.join("\n- ")
    )
}
fn read(path: &Path) -> Result<String> {
    if fs::metadata(path).map_err(err)?.len() > MAX_FILE {
        return Err("File exceeds 8 MiB limit".into());
    }
    fs::read_to_string(path).map_err(err)
}
/// Whether process `pid` still exists. Without a way to tell, assume it does.
fn process_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        let Ok(pid) = libc::pid_t::try_from(pid) else { return false };
        // Signal 0 checks existence only; EPERM means it exists under another user.
        (unsafe { libc::kill(pid, 0) } == 0) || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        true
    }
}
/// Removes `.bt-validate-<pid>-<n>.yaml` files in `dir` left by servers that no longer run.
/// A client that kills `bt mcp` (instead of closing stdin) skips `Drop`, leaving them behind.
fn remove_stale_temporaries(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(rest) = name.to_str().and_then(|n| n.strip_prefix(".bt-validate-")).and_then(|n| n.strip_suffix(".yaml")) else { continue };
        let Some(pid) = rest.split_once('-').and_then(|(pid, _)| pid.parse::<u32>().ok()) else { continue };
        if pid != std::process::id() && !process_alive(pid) && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}
impl Server {
    pub fn new(root: &Path, exe: PathBuf, allow_load: bool, allow_scripts: bool) -> Result<Self> {
        let root = root.canonicalize().map_err(err)?;
        if !root.is_dir() {
            return Err("Root must be a directory".into());
        }
        remove_stale_temporaries(&root);
        Ok(Self {
            root,
            plan: None,
            project: None,
            exe,
            allow_load,
            allow_scripts,
            run: None,
        })
    }
    fn resolve(&self, value: &str, create: bool) -> Result<PathBuf> {
        let raw = Path::new(value);
        let joined = if raw.is_absolute() {
            raw.to_owned()
        } else {
            self.root.join(raw)
        };
        if joined
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err("Parent traversal is not allowed".into());
        }
        let path = if create && !joined.exists() {
            let parent = joined
                .parent()
                .ok_or("Missing parent")?
                .canonicalize()
                .map_err(err)?;
            parent.join(joined.file_name().ok_or("Missing filename")?)
        } else {
            joined.canonicalize().map_err(err)?
        };
        if !path.starts_with(&self.root) {
            return Err("Path is outside the plan folder".into());
        }
        Ok(path)
    }
    /// Refuses a plan whose file references the engine could not read inside the plan folder,
    /// naming each one.
    fn preflight(&self, path: &Path, text: &str) -> Result<()> {
        let problems = self.file_problems(path, text)?;
        if problems.is_empty() {
            return Ok(());
        }
        Err(refused(&problems))
    }
    /// Refuses an edit only for file references it adds, so a plan that already points outside
    /// its folder can still be repaired one reference at a time.
    fn preflight_edit(&self, path: &Path, before: &str, after: &str) -> Result<()> {
        let existing = self.file_problems(path, before).unwrap_or_default();
        let added: Vec<String> = self
            .file_problems(path, after)?
            .into_iter()
            .filter(|p| !existing.contains(p))
            .collect();
        if added.is_empty() {
            return Ok(());
        }
        Err(refused(&added))
    }
    /// File references (CSV, scripts, bodies, uploads, certificates, includes) that cannot be
    /// used through this server: outside the plan folder, missing, or computed.
    fn file_problems(&self, path: &Path, text: &str) -> Result<Vec<String>> {
        // `bt pack` kept every reference inside the archive.
        if bt_plan::archive::of(path).is_some() {
            return Ok(Vec::new());
        }
        let mut problems = Vec::new();
        self.inspect_refs(path, text, &mut Vec::new(), &mut problems)?;
        Ok(problems)
    }
    fn inspect_refs(
        &self,
        path: &Path,
        text: &str,
        seen: &mut Vec<PathBuf>,
        problems: &mut Vec<String>,
    ) -> Result<()> {
        if seen.contains(&path.to_owned()) {
            return Ok(());
        }
        if seen.len() > 128 {
            return Err("Too many included files".into());
        }
        seen.push(path.to_owned());
        let source = bt_plan::source::Source::parse(text).map_err(|e| e.message)?;
        use bt_plan::model::*;
        struct Refs<'a> {
            server: &'a Server,
            base: &'a Path,
            problems: &'a mut Vec<String>,
        }
        impl Refs<'_> {
            fn check(&mut self, kind: &str, p: &str) -> Option<PathBuf> {
                let problem = if p.contains("${") {
                    "is computed (`${...}`); the agent server only uses fixed paths".to_owned()
                } else {
                    match self.server.resolve(&self.base.join(p).to_string_lossy(), false) {
                        Ok(path) => return Some(path),
                        Err(e) if e.contains("outside the plan folder") => {
                            let mut message = "is outside the plan folder".to_owned();
                            if let Some(copy) = self.server.copy_inside(p) {
                                message += &format!("; the folder has `{copy}`, point the reference there");
                            }
                            message
                        }
                        Err(e) => e,
                    }
                };
                let problem = format!("{kind} file `{p}` {problem}");
                if !self.problems.contains(&problem) {
                    self.problems.push(problem);
                }
                None
            }
            fn script(&mut self, r: &ScriptRef) {
                if let Some(p) = &r.file {
                    self.check("script", p);
                }
            }
            fn steps(&mut self, list: &[Step], seen: &mut Vec<PathBuf>) -> Result<()> {
                for step in list {
                    match step {
                        Step::Include(p) => {
                            if let Some(p) = self.check("include", p) {
                                self.server.inspect_refs(&p, &read(&p)?, seen, self.problems)?;
                            }
                        }
                        Step::Csv(c) => {
                            self.check("csv", &c.file);
                        }
                        Step::Script(r) => self.script(r),
                        Step::Sample(r) => self.script(&r.script),
                        Step::Disabled(inner) => {
                            self.steps(std::slice::from_ref(inner.as_ref()), seen)?
                        }
                        Step::Request(r) => {
                            for h in r.before.iter().chain(&r.after) {
                                self.script(&h.script);
                            }
                            match &r.body {
                                Some(Body::Structured(StructuredBody::File(p))) => {
                                    self.check("body", p);
                                }
                                Some(Body::Structured(StructuredBody::Multipart(m))) => {
                                    for f in &m.files {
                                        self.check("upload", &f.file);
                                    }
                                }
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                    for (_, child) in bt_plan::load::child_blocks(step) {
                        self.steps(child, seen)?;
                    }
                }
                Ok(())
            }
        }
        let base = path.parent().ok_or("Missing plan folder")?;
        let mut refs = Refs {
            server: self,
            base,
            problems,
        };
        if let Ok(plan) = serde_json::from_value::<Plan>(source.value.clone()) {
            for profile in plan.profiles.values() {
                if let Some(c) = &profile.http.client_certificate {
                    refs.check("certificate", &c.cert);
                    refs.check("certificate key", &c.key);
                }
                for file in &profile.files {
                    refs.check("profile", file.path());
                }
            }
            for f in plan.flows.values() {
                refs.steps(&f.setup, seen)?;
                refs.steps(&f.steps, seen)?;
                refs.steps(&f.teardown, seen)?;
            }
            for f in plan.shared.transactions.values() {
                refs.steps(&f.steps, seen)?;
            }
        } else if let Ok(fragment) = serde_json::from_value::<Fragment>(source.value) {
            refs.steps(&fragment.steps, seen)?;
        }
        Ok(())
    }
    /// A file with the same name already inside the plan folder, as the importer places it.
    fn copy_inside(&self, reference: &str) -> Option<String> {
        let name = Path::new(reference).file_name()?.to_str()?;
        ["data", "files", "scripts", ""]
            .iter()
            .map(|dir| if dir.is_empty() { name.to_owned() } else { format!("{dir}/{name}") })
            .find(|candidate| self.root.join(candidate).is_file())
    }
    fn bridge(&self, method: &str, params: Value) -> Result<Option<Value>> {
        let path = self.root.join(".bt/studio.json");
        if !path.exists() {
            return Ok(None);
        }
        let path = self.resolve(&path.to_string_lossy(), false)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if fs::metadata(&path).map_err(err)?.permissions().mode() & 0o077 != 0 {
                return Err("Studio discovery must be readable only by its owner".into());
            }
        }
        let discovery: Value = serde_json::from_str(&read(&path)?).map_err(err)?;
        let port = discovery["port"]
            .as_u64()
            .filter(|p| *p > 0 && *p <= 65535)
            .ok_or("Invalid Studio port")?;
        let mut stream=std::net::TcpStream::connect_timeout(&format!("127.0.0.1:{port}").parse().map_err(err)?,Duration::from_secs(2)).map_err(|e|format!("Studio bridge unavailable ({e}); close Studio or remove stale .bt/studio.json before editing files"))?;
        stream
            .set_read_timeout(Some(Duration::from_secs(8)))
            .map_err(err)?;
        stream
            .set_write_timeout(Some(Duration::from_secs(8)))
            .map_err(err)?;
        writeln!(
            stream,
            "{}",
            json!({"token":string(&discovery,"token")?,"method":method,"params":params})
        )
        .map_err(err)?;
        let mut line = String::new();
        BufReader::new(stream)
            .take(MAX_MESSAGE + 1)
            .read_line(&mut line)
            .map_err(err)?;
        if line.len() as u64 > MAX_MESSAGE {
            return Err("Studio response too large".into());
        }
        let reply: Value = serde_json::from_str(&line).map_err(err)?;
        if let Some(e) = reply.get("error") {
            return Err(e.to_string());
        }
        Ok(Some(reply["result"].clone()))
    }
    /// Studio's state, when it runs with this plan open.
    fn snapshot(&self) -> Result<Option<Value>> {
        let Some(snapshot) = self.bridge("snapshot", json!({}))? else { return Ok(None) };
        let plan = self.plan.clone().ok_or("Call plan_open first")?;
        if self.resolve(string(&snapshot, "path")?, false)? != plan {
            return Err("Studio has a different plan open".into());
        }
        Ok(Some(snapshot))
    }
    /// The file in Studio's editor (in a project, one of its files).
    fn studio_file(&self, snapshot: &Value) -> Result<PathBuf> {
        self.resolve(snapshot["file"].as_str().map_or_else(|| string(snapshot, "path"), Ok)?, false)
    }
    /// The file a document tool works on: `file` of the project, or the plan itself.
    fn target(&self, args: &Value) -> Result<PathBuf> {
        let plan = self.plan.clone().ok_or("Call plan_open first")?;
        let Some(file) = args.get("file").and_then(Value::as_str).filter(|f| !f.is_empty()) else { return Ok(plan) };
        let root = self.project.as_ref().ok_or("`file` names a file of a project (a folder with breaktest.yaml); this plan is a single file")?;
        let path = self.resolve(&root.join(file).to_string_lossy(), false)?;
        if !path.starts_with(root) || !matches!(path.extension().and_then(|e| e.to_str()), Some("yaml" | "yml")) {
            return Err("`file` must be a YAML file inside the project, for example flows/checkout.yaml".into());
        }
        Ok(path)
    }
    /// A path relative to the project (or plan) folder, as tools report files.
    fn relative(&self, path: &Path) -> String {
        let base = self.project.clone().or_else(|| self.plan.as_ref().and_then(|p| p.parent().map(Path::to_owned))).unwrap_or_else(|| self.root.clone());
        path.strip_prefix(&base).unwrap_or(path).to_string_lossy().replace('\\', "/")
    }
    /// A file's text: Studio's editor buffer when it is the open file there, its unsaved text
    /// when Studio holds that for another file, else the file on disk.
    fn read_doc(&self, path: &Path) -> Result<(String, Doc)> {
        if bt_plan::archive::is_archive(path) {
            let archive = bt_plan::archive::mount(path)?;
            return Ok((archive.get(&archive.manifest.entry).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default(), Doc::Disk));
        }
        if let Some(snapshot) = self.snapshot()? {
            if self.studio_file(&snapshot)? == path {
                return Ok((string(&snapshot, "text")?.into(), Doc::Live));
            }
            for (file, text) in snapshot["dirtyFiles"].as_object().into_iter().flatten() {
                if self.resolve(file, false).ok().as_deref() == Some(path) {
                    return Ok((text.as_str().unwrap_or_default().into(), Doc::Unsaved));
                }
            }
        }
        Ok((read(path)?, Doc::Disk))
    }
    fn document(&self) -> Result<(PathBuf, String, bool)> {
        let path = self.plan.clone().ok_or("Call plan_open first")?;
        if bt_plan::archive::is_archive(&path) {
            // A packed plan (`bt pack`): read-only, every file it names is inside it.
            let archive = bt_plan::archive::mount(&path)?;
            let text = archive.get(&archive.manifest.entry).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
            return Ok((archive.plan_path(), text, false));
        }
        let (text, doc) = self.read_doc(&path)?;
        Ok((path, text, doc == Doc::Live))
    }
    /// Text Studio has that is not on disk, by file: its editor buffer and unsaved files.
    fn buffers(&self) -> Result<bt_plan::Buffers> {
        let mut out = bt_plan::Buffers::new();
        if let Some(snapshot) = self.snapshot()? {
            out.insert(self.studio_file(&snapshot)?, string(&snapshot, "text")?.into());
            for (file, text) in snapshot["dirtyFiles"].as_object().into_iter().flatten() {
                if let (Ok(path), Some(text)) = (self.resolve(file, false), text.as_str()) {
                    out.insert(path, text.into());
                }
            }
        }
        Ok(out)
    }
    /// The whole plan checked as Studio shows it, with `edited` standing in for one file.
    fn checked(&self, edited: Option<(&Path, &str)>) -> Result<bt_plan::Loaded> {
        let plan = self.plan.clone().ok_or("Call plan_open first")?;
        let mut buffers = self.buffers()?;
        if let Some((path, text)) = edited {
            buffers.insert(path.to_owned(), text.to_owned());
        }
        Ok(bt_plan::check_buffers(&plan, buffers))
    }
    /// File references of the open plan the agent server cannot use. A project is looked at as
    /// a whole, its paths resolved from the project folder.
    fn problems(&self, edited: Option<(&Path, &str)>) -> Result<Vec<String>> {
        let plan = self.plan.clone().ok_or("Call plan_open first")?;
        if self.project.is_none() {
            let (_, text, _) = self.document()?;
            return self.file_problems(&plan, edited.map_or(&text, |(_, t)| t));
        }
        // A project that cannot be read yet has no references to judge; plan_check says why.
        let loaded = self.checked(edited)?;
        let Some(whole) = &loaded.plan else { return Ok(Vec::new()) };
        self.file_problems(&plan, &bt_plan::write::yaml(&serde_json::to_value(whole).map_err(err)?))
    }
    /// The YAML files of the open project: the manifest, flows, shared transactions and
    /// header sets.
    fn project_files(&self) -> Vec<Value> {
        let Some(root) = &self.project else { return Vec::new() };
        let mut out = vec![json!({"file":bt_plan::load::MANIFEST,"kind":"manifest"})];
        for (folder, kind) in [("flows", "flow"), ("shared/transactions", "shared"), ("shared/headers", "headers")] {
            let mut names: Vec<String> = fs::read_dir(root.join(folder)).into_iter().flatten().flatten()
                .filter_map(|e| e.file_name().to_str().map(str::to_owned))
                .filter(|n| n.ends_with(".yaml") || n.ends_with(".yml"))
                .collect();
            names.sort();
            for name in names {
                let id = name.rsplit_once('.').map_or(name.as_str(), |(id, _)| id).to_owned();
                out.push(json!({"file":format!("{folder}/{name}"),"kind":kind,"id":id}));
            }
        }
        out
    }
    /// Tells Studio that files changed on disk, so it shows them; best effort.
    fn notify_studio(&self, files: &[&Path]) {
        let _ = self.bridge("files_changed", json!({"files":files}));
    }
    fn edit(&self, args: &Value, transform: impl FnOnce(&str) -> Result<String>) -> Result<Value> {
        let path = self.target(args)?;
        if bt_plan::archive::of(&path).is_some() {
            return Err("A plan archive (.btz) is read-only; edit the plan folder it was packed from and pack it again".into());
        }
        let (text, doc) = self.read_doc(&path)?;
        if string(args, "expectedText")? != text {
            return Err("Document changed; reopen it before editing".into());
        }
        if doc == Doc::Unsaved {
            return Err(format!("{} has unsaved changes in Studio but is not the file in its editor; ask the user to open it in Studio or save it, then retry", self.relative(&path)));
        }
        let next = transform(&text)?;
        if self.project.is_some() {
            let before = self.problems(None).unwrap_or_default();
            let added: Vec<String> = self.problems(Some((&path, &next)))?.into_iter().filter(|p| !before.contains(p)).collect();
            if !added.is_empty() {
                return Err(refused(&added));
            }
        } else {
            self.preflight_edit(&path, &text, &next)?;
        }
        if doc == Doc::Live {
            return self
                .bridge("propose_edit", json!({"expected":text,"text":next,"file":path}))?
                .ok_or("Studio closed during edit".into());
        }
        atomic_write(&path, &next)?;
        self.notify_studio(&[&path]);
        Ok(json!({"status":"saved","path":path,"file":self.relative(&path),"text":next}))
    }
    /// A new flow (`flows/<id>.yaml`), shared transaction (`shared/transactions/<id>.yaml`) or
    /// header set (`shared/headers/<id>.yaml`) in a project.
    fn file_create(&self, args: &Value) -> Result<Value> {
        const WHERE: &str = "file is flows/<id>.yaml, shared/transactions/<id>.yaml or shared/headers/<id>.yaml";
        let root = self.project.clone().ok_or("file_create adds a file to a project; open a project folder first")?;
        let file = string(args, "file")?;
        let text = string(args, "text")?;
        let (folder, name) = file.rsplit_once('/').ok_or(WHERE)?;
        let id = name.strip_suffix(".yaml").ok_or(WHERE)?;
        if !matches!(folder, "flows" | "shared/transactions" | "shared/headers") || id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return Err(format!("{WHERE}; the id uses letters, digits, `_` and `-`"));
        }
        let dir = root.join(folder);
        fs::create_dir_all(&dir).map_err(err)?;
        let path = self.resolve(&dir.join(name).to_string_lossy(), true)?;
        if path.exists() {
            return Err(format!("{file} already exists; edit it with the node tools and file: \"{file}\""));
        }
        let added: Vec<String> = {
            let before = self.problems(None).unwrap_or_default();
            self.problems(Some((&path, text)))?.into_iter().filter(|p| !before.contains(p)).collect()
        };
        if !added.is_empty() {
            return Err(refused(&added));
        }
        atomic_write(&path, text)?;
        self.notify_studio(&[&path]);
        let loaded = self.checked(None)?;
        let diagnostics: Vec<_> = loaded.diagnostics.iter().filter(|d| d.file == path).collect();
        Ok(json!({"status":"created","file":file,"diagnostics":diagnostics}))
    }
    /// Removes a flow, shared transaction or header set file of a project.
    fn file_delete(&self, args: &Value) -> Result<Value> {
        let root = self.project.clone().ok_or("file_delete removes a file of a project; open a project folder first")?;
        let path = self.target(args)?;
        let relative = self.relative(&path);
        if !(path.starts_with(root.join("flows")) || path.starts_with(root.join("shared"))) {
            return Err("Only flow, shared transaction and header set files (flows/, shared/transactions/, shared/headers/) can be deleted".into());
        }
        let (text, doc) = self.read_doc(&path)?;
        if doc != Doc::Disk {
            return Err(format!("{relative} is open or unsaved in Studio; ask the user to close or save it there first"));
        }
        if string(args, "expectedText")? != text {
            return Err("Document changed; read it again before deleting".into());
        }
        fs::remove_file(&path).map_err(err)?;
        self.notify_studio(&[&path]);
        let loaded = self.checked(None)?;
        Ok(json!({"status":"deleted","file":relative,"diagnostics":loaded.diagnostics}))
    }
    pub fn call(&mut self, name: &str, args: &Value) -> Result<Value> {
        match name {
            "plan_open" => {
                // A project opens at its folder or its breaktest.yaml.
                let given = self.resolve(string(args, "path")?, false)?;
                let path = self.resolve(&bt_plan::load::resolve(&given).to_string_lossy(), false)?;
                self.project = bt_plan::load::is_manifest(&path).then(|| path.parent().map(Path::to_owned)).flatten();
                self.plan = Some(path.clone());
                let target = self.target(args)?;
                let (text, doc) = self.read_doc(&target)?;
                // Opening reads no referenced file, so bad references are reported, not refused:
                // the agent can then repair them.
                let problems = self.problems(None)?;
                let mut opened = json!({"path":target,"text":text,"studio":doc == Doc::Live,"fileProblems":problems});
                if let Some(root) = &self.project {
                    opened["project"] = json!(root);
                    opened["plan"] = json!(path);
                    opened["file"] = json!(self.relative(&target));
                    opened["files"] = json!(self.project_files());
                    opened["unsavedInStudio"] = json!(doc == Doc::Unsaved);
                }
                Ok(opened)
            }
            "plan_outline" | "plan_check" => {
                let problems = self.problems(None)?;
                // Checking reads included files itself, so those must be inside the folder.
                let includes: Vec<String> = problems
                    .iter()
                    .filter(|p| p.starts_with("include "))
                    .cloned()
                    .collect();
                if !includes.is_empty() {
                    return Err(refused(&includes));
                }
                let loaded = self.checked(None)?;
                if name == "plan_outline" {
                    Ok(json!({
                    "nodes":bt_plan::outline::outline(&loaded),"diagnostics":loaded.diagnostics,"fileProblems":problems}
                    ))
                } else {
                    Ok(json!({
                    "ok":!loaded.has_errors()&&problems.is_empty(),"diagnostics":loaded.diagnostics,"fileProblems":problems}
                    ))
                }
            }
            "node_get" => {
                let (text, _) = self.read_doc(&self.target(args)?)?;
                document::get(&text, &path_arg(args, "path")?)
            }
            "node_set" => self.edit(args, |text| {
                document::set(
                    text,
                    &path_arg(args, "path")?,
                    args.get("value").ok_or("Missing value")?,
                )
            }),
            "node_add" => self.edit(args, |text| {
                document::add(
                    text,
                    &path_arg(args, "path")?,
                    args["key"].as_str(),
                    args.get("value").ok_or("Missing value")?,
                )
            }),
            "node_remove" => self.edit(args, |text| {
                document::remove(text, &path_arg(args, "path")?)
            }),
            "node_move" => self.edit(args, |text| {
                document::move_before(text, &path_arg(args, "path")?, &path_arg(args, "before")?)
            }),
            "plan_patch" => self.edit(args, |text| {
                let find = string(args, "find")?;
                if find.is_empty() || text.match_indices(find).count() != 1 {
                    return Err("find must match exactly once".into());
                }
                Ok(text.replacen(find, string(args, "replace")?, 1))
            }),
            "plan_search" => {
                let q = string(args, "query")?;
                // In a project, without `file`: every file of it.
                let files: Vec<PathBuf> = match (&self.project, args.get("file").and_then(Value::as_str)) {
                    (Some(root), None) => self.project_files().iter().filter_map(|f| f["file"].as_str()).map(|f| root.join(f)).collect(),
                    _ => vec![self.target(args)?],
                };
                let mut matches = Vec::new();
                for path in files {
                    let (text, _) = self.read_doc(&path)?;
                    for (i, line) in text.lines().enumerate().filter(|(_, l)| l.contains(q)) {
                        if matches.len() == 100 { break; }
                        let mut found = json!({"line":i+1,"text":line});
                        if self.project.is_some() { found["file"] = json!(self.relative(&path)); }
                        matches.push(found);
                    }
                }
                Ok(json!({"matches":matches}))
            }
            "file_create" => self.file_create(args),
            "file_delete" => self.file_delete(args),
            "proposal_status" => self
                .bridge(
                    "proposal_status",
                    json!({
                    "id":string(args,"id")?}
                    ),
                )?
                .ok_or("Studio is not connected".into()),
            "validate" | "run_start" => self.start(args, name == "run_start"),
            "run_status" => self.status(),
            "run_stop" => {
                if let Some(run) = &mut self.run {
                    let mut child = run.child.lock().map_err(err)?;
                    child.kill().map_err(err)?;
                    let status = child.wait().map_err(err)?;
                    run.exit = Some(format!("cancelled: {status}"));
                    drop(child);
                    // The child's pipes are closed now; let the readers take the last output.
                    let deadline = Instant::now() + Duration::from_secs(1);
                    while run.events.lock().map_err(err)?.readers > 0 && Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
                self.status()
            }
            "response_search" => {
                let q = string(args, "query")?;
                // Agents often read results by searching instead of polling run_status; refresh
                // the run state so a finished validation also reaches Studio's Results panel.
                self.status()?;
                let run = self.run.as_ref().ok_or("No validation results yet")?;
                let events = run.events.lock().map_err(err)?;
                Ok(json!({
                "matches":run.mapped_events(&events.events).iter().filter(|v|v.to_string().contains(q)).take(25).collect::<Vec<_>>()}
                ))
            }
            "script_get" => {
                let p = self.resolve(string(args, "path")?, false)?;
                Ok(json!({
                "path":p,"text":read(&p)?}
                ))
            }
            "script_set" => {
                if self.bridge("snapshot", json!({}))?.is_some() {
                    return Err("Script files cannot be written while Studio has this plan open (its script editor would not see the change). Put the JavaScript inline (`script: {inline: ...}`) through the plan tools, or close Studio and retry".into());
                }
                let p = self.resolve(string(args, "path")?, true)?;
                if p.extension().and_then(|s| s.to_str()) != Some("js") {
                    return Err("script_set only writes .js files".into());
                }
                let old = if p.exists() { read(&p)? } else { String::new() };
                if string(args, "expectedText")? != old {
                    return Err("Script changed; read it again".into());
                }
                atomic_write(&p, string(args, "text")?)?;
                Ok(json!({
                "status":"saved","path":p}
                ))
            }
            "schema" => Ok(bt_plan::schema()),
            "functions" => Ok(json!(bt_plan::functions::SIGNATURES.iter().map(|s|json!({
"name":s.name,"minArguments":s.arguments.0,"maxArguments":s.arguments.1,"summary":s.summary}
)).collect::<Vec<_>>())),
            "feature_doc" => {
                let all = include_str!("../../../docs/FEATURES.md");
                let topic = args["topic"].as_str().unwrap_or("").to_lowercase();
                let sections = all
                    .split("\n## ")
                    .filter(|s| {
                        topic.is_empty()
                            || s.lines()
                                .next()
                                .unwrap_or("")
                                .to_lowercase()
                                .contains(&topic)
                    })
                    .collect::<Vec<_>>();
                Ok(json!({
                "markdown":sections.join("\n## ")}
                ))
            }
            "script_api" => Ok(json!({
            "typescript":include_str!("../../../apps/studio/src/lib/bt.d.ts")}
            )),
            "import_har" | "import_jmx" | "import_curl" => self.import(name, args),
            "script_run" => self.script_run(args),
            "correlation_suggest" => self.correlations(),
            "correlation_apply" => self.correlate(args),
            "validate_from" => self.validate_from(args),
            "translations_pending" | "translation_save" => Err(format!(
                "{name} is unavailable: pending bounded WP6/WP7 integration; use the documented CLI importer outside this server"
            )),
            _ => Err(format!("Unknown tool: {name}")),
        }
    }

    fn correlations(&self) -> Result<Value> {
        let run = self.run.as_ref().ok_or("Validate first")?;
        let capture = run.events.lock().map_err(err)?;
        let events = run.mapped_events(&capture.events);
        fn leaves(v: &Value, path: String, out: &mut Vec<(String, String)>) {
            if out.len() >= 1000 {
                return;
            }
            match v {
                Value::Object(m) => {
                    for (k, v) in m {
                        leaves(
                            v,
                            format!("{path}[{}]", serde_json::to_string(k).unwrap()),
                            out,
                        )
                    }
                }
                Value::Array(a) => {
                    for (i, v) in a.iter().enumerate() {
                        leaves(v, format!("{path}[{i}]"), out)
                    }
                }
                Value::String(s) if (8..=256).contains(&s.len()) => out.push((path, s.clone())),
                _ => {}
            }
        }
        // Rule matches first: they come with the extractor to pass to correlation_apply.
        let exchanges: Vec<bt_recorder::correlate::Exchange> = events
            .iter()
            .map(|e| {
                use bt_recorder::correlate::Context;
                let sent = ["url", "requestBody", "requestHeaders"]
                    .iter()
                    .filter_map(|k| e[*k].as_str())
                    .map(|t| (Context::Raw, t.to_owned()))
                    .collect();
                let headers = e["responseHeaders"]
                    .as_str()
                    .unwrap_or("")
                    .lines()
                    .filter_map(|l| l.split_once(':'))
                    .map(|(n, v)| (n.trim().to_owned(), v.trim().to_owned()))
                    .collect();
                bt_recorder::correlate::Exchange {
                    request: sent,
                    response_headers: headers,
                    response_body: e["responseBody"].as_str().map(str::to_owned),
                    label: e["name"].as_str().unwrap_or("").to_owned(),
                }
            })
            .collect();
        let rules: Vec<Value> = bt_recorder::correlate::propose(&exchanges, &bt_recorder::correlate::builtin_rules())
            .into_iter()
            .filter(|p| !p.generic)
            .take(100)
            .map(|p| json!({"sourcePath":events[p.source]["sourcePath"],"rule":p.rule,"name":p.name,"variable":p.variable,"value":p.value,"extractor":p.extract,"laterRequests":p.targets.iter().map(|t| json!({"name":events[*t]["name"],"sourcePath":events[*t]["sourcePath"]})).collect::<Vec<_>>()}))
            .collect();
        let mut candidates = Vec::new();
        for (i, event) in events.iter().enumerate() {
            let Some(body) = event["responseBody"].as_str() else {
                continue;
            };
            let Ok(json) = serde_json::from_str::<Value>(body) else {
                continue;
            };
            let mut values = Vec::new();
            leaves(&json, "$".into(), &mut values);
            for (path, value) in values {
                let later = events[i + 1..]
                    .iter()
                    .filter(|e| {
                        ["url", "requestBody", "requestHeaders"]
                            .iter()
                            .any(|k| e[*k].as_str().is_some_and(|t| t.contains(&value)))
                    })
                    .map(|e| json!({"name":e["name"],"sourcePath":e["sourcePath"]}))
                    .collect::<Vec<_>>();
                if !later.is_empty() {
                    candidates.push(json!({"sourcePath":event["sourcePath"],"jsonpath":path,"value":value,"laterRequests":later}));
                    if candidates.len() >= 100 {
                        return Ok(json!({"rules":rules,"candidates":candidates,"truncated":true}));
                    }
                }
            }
        }
        Ok(
            json!({"rules":rules,"candidates":candidates,"truncated":false,"note":"Rule matches carry the extractor to apply; JSON candidates are suggestions only. Review token meaning and target fields before applying."}),
        )
    }
    fn correlate(&self, args: &Value) -> Result<Value> {
        let variable = string(args, "variable")?;
        if variable.is_empty()
            || !variable
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
            || variable.starts_with(|c: char| c.is_ascii_digit())
        {
            return Err("Variable must be an identifier".into());
        }
        let value = string(args, "value")?;
        if value.is_empty() {
            return Err("Correlation value cannot be empty".into());
        }
        let source = path_arg(args, "sourcePath")?;
        let extractor = args.get("extractor").ok_or("Missing extractor")?;
        let targets = args["targetPaths"]
            .as_array()
            .ok_or("Missing targetPaths")?;
        self.edit(args, |text| {
            let mut next = text.to_owned();
            let mut extract_path = source.clone();
            extract_path.push("extract".into());
            if document::get(&next, &extract_path).is_ok() {
                next = document::add(&next, &extract_path, Some(variable), extractor)?;
            } else {
                next = document::add(
                    &next,
                    &source,
                    Some("extract"),
                    &json!({variable:extractor}),
                )?;
            }
            for target in targets {
                let path = path_arg(&json!({"path":target}), "path")?;
                let current = document::get(&next, &path)?;
                let old = current
                    .as_str()
                    .ok_or("Correlation target must be a string field")?;
                if !old.contains(value) {
                    return Err("Correlation target no longer contains the value".into());
                }
                next = document::set(
                    &next,
                    &path,
                    &json!(old.replace(value, &format!("${{{variable}}}"))),
                )?;
            }
            Ok(next)
        })
    }
    fn import(&self, name: &str, args: &Value) -> Result<Value> {
        let (yaml, files, report) = if name == "import_curl" {
            let command = string(args, "command")?;
            if command.len() > 1 << 20 {
                return Err("The curl command is larger than 1 MiB".into());
            }
            // Files the command names (`@file`) are not read: the server stays in its folder.
            let result = bt_recorder::curl::convert_without_files(command, "curl")?;
            (
                result.yaml,
                result.files,
                json!({"requests":result.requests,"notes":result.notes}),
            )
        } else {
            self.import_file(name, args)?
        };
        self.write_import(args, yaml, files, report)
    }
    fn import_file(&self, name: &str, args: &Value) -> Result<(String, Vec<(String, Vec<u8>)>, Value)> {
        let source = self.resolve(string(args, "path")?, false)?;
        let text = read(&source)?;
        Ok(if name == "import_har" {
            let har = bt_recorder::har::parse(&text)?;
            let options = bt_recorder::har::Options {
                name: source
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                ..Default::default()
            };
            let result = bt_recorder::har::convert(&har, &options);
            (
                result.yaml,
                result.files,
                json!({"requests":result.requests,"transactions":result.transactions,"notes":result.notes,"correlations":result.correlations}),
            )
        } else {
            // The current converter can read absolute paths even with source_dir=None.
            // Reject file properties recursively before handing it any source tree.
            // Relative paths remain unresolved and are reported as missing assets.
            if text.as_bytes().starts_with(b"PK") {
                return Err(
                    "Archive imports require the CLI until bounded archive reads are available"
                        .into(),
                );
            }
            let parsed = bt_import::jmx::read_bytes(text.as_bytes())?;
            fn guard_props(props: &[(String, bt_import::jmx::Prop)]) -> Result<()> {
                for (name, prop) in props {
                    match prop {
                        bt_import::jmx::Prop::Text(value) if matches!(name.as_str(),"filename"|"File.path") && Path::new(value.trim()).is_absolute()=>return Err("Absolute JMX file references are not allowed through the agent importer; copy assets into the plan folder and use relative paths".into()),
                        bt_import::jmx::Prop::Element(element)=>guard(element)?,
                        bt_import::jmx::Prop::List(props)=>guard_props(props)?,
                        _=>{}
                    }
                }
                Ok(())
            }
            fn guard(element: &bt_import::jmx::Element) -> Result<()> {
                guard_props(&element.props)?;
                for child in &element.children {
                    guard(child)?;
                }
                Ok(())
            }
            guard(&parsed.root)?;
            let result = bt_import::convert(
                &parsed,
                None,
                source
                    .file_stem()
                    .unwrap_or_default()
                    .to_str()
                    .unwrap_or("Imported"),
            );
            (
                result.yaml,
                result.files,
                json!({"report":result.report,"note":"External referenced assets are not read. Copy missing files into the imported folder as indicated by the report."}),
            )
        })
    }
    fn write_import(&self, args: &Value, yaml: String, files: Vec<(String, Vec<u8>)>, report: Value) -> Result<Value> {
        if yaml.len() as u64 > MAX_FILE
            || files.iter().map(|(_, b)| b.len()).sum::<usize>() > MAX_FILE as usize
        {
            return Err("Imported output exceeds 8 MiB limit".into());
        }
        if args["out"].is_null() {
            return Ok(
                json!({"yaml":yaml,"report":report,"files":files.iter().map(|(p,b)|json!({"path":p,"bytes":b.len()})).collect::<Vec<_>>()}),
            );
        }
        let out = self.resolve(string(args, "out")?, true)?;
        if out.exists() {
            return Err("Import output folder already exists".into());
        }
        for (relative, _) in &files {
            let p = Path::new(relative);
            if p.is_absolute()
                || p.components()
                    .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                return Err("Importer produced an unsafe output path".into());
            }
        }
        fs::create_dir(&out).map_err(err)?;
        atomic_write(&out.join("plan.yaml"), &yaml)?;
        for (relative, bytes) in files {
            let p = out.join(relative);
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent).map_err(err)?;
            }
            fs::write(p, bytes).map_err(err)?;
        }
        atomic_write(&out.join("import-report.json"), &report.to_string())?;
        Ok(json!({"path":out.join("plan.yaml"),"report":report}))
    }
    fn ensure_studio_idle(&self) -> Result<()> {
        if let Some(snapshot) = self.bridge("snapshot", json!({}))? {
            if snapshot["validation"]["running"] == true && snapshot["validation"]["agent"] != true
            {
                return Err(
                    "Studio already has an execution running; stop it before validating from chat"
                        .into(),
                );
            }
        }
        Ok(())
    }
    fn validate_from(&mut self, args: &Value) -> Result<Value> {
        self.ensure_studio_idle()?;
        let (path, text, _studio) = self.document()?;
        if bt_plan::archive::of(&path).is_some() {
            return Err("validate_from needs the plan folder, not a plan archive (.btz)".into());
        }
        let mut selected = path_arg(args, "path")?;
        let (text, origins) = if self.project.is_some() {
            let (whole, origins) = self.whole()?;
            // A step of a flow file: `file` names it and `path` is its place in that file.
            if let Some(file) = args.get("file").and_then(Value::as_str) {
                let (prefix, _) = origins.iter().find(|(_, f)| f == file).ok_or_else(|| format!("{file} is not a flow file of this project"))?;
                selected = prefix.iter().cloned().chain(selected).collect();
            }
            (bt_plan::write::yaml(&whole), origins)
        } else {
            self.preflight(&path, &text)?;
            (text, Vec::new())
        };
        if selected.len() < 4
            || selected[0] != "flows"
            || selected[2] != "steps"
            || selected.len() > 5
        {
            return Err("validate_from supports a top-level flow step; nested starts need an explicit test flow".into());
        }
        let index = selected[3].parse::<usize>().map_err(err)?;
        let mut value = bt_plan::source::Source::parse(&text)
            .map_err(|e| e.message)?
            .value;
        let flow = value["flows"][&selected[1]]
            .as_object_mut()
            .ok_or("Flow not found")?;
        let steps = flow
            .get_mut("steps")
            .and_then(Value::as_array_mut)
            .ok_or("Missing flow steps")?;
        if index >= steps.len() {
            return Err("Step index out of range".into());
        }
        steps.drain(..index);
        value["tests"] =
            json!({"agent":{"duration":"1h","flows":[{"flow":selected[1],"loops":1}]}});
        remove_stale_temporaries(path.parent().unwrap());
        let temporary = path.parent().unwrap().join(format!(
            ".bt-validate-{}-{}.yaml",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(err)?
                .as_nanos()
        ));
        let yaml = bt_plan::write::yaml(&value);
        atomic_write(&temporary, &yaml)?;
        // Validation without a test runs every flow: name the temporary single-flow test.
        let mut params = args.clone();
        params.as_object_mut().unwrap().insert("test".into(), json!("agent"));
        let result = self.start_plan(&params, false, temporary.clone(), yaml, false);
        match result {
            Ok(v) if v["started"] == true => {
                if let Some(run) = &mut self.run {
                    run.temporary = Some(temporary);
                    run.source_offset = Some((selected[1].clone(), index));
                    run.origins = origins;
                }
                Ok(v)
            }
            other => {
                let _ = fs::remove_file(temporary);
                other
            }
        }
    }
    /// The open project as one plan, as Studio shows it, with the files flows and shared
    /// blocks were read from.
    fn whole(&self) -> Result<(Value, Vec<(Vec<String>, String)>)> {
        let loaded = self.checked(None)?;
        if loaded.has_errors() {
            let problems: Vec<String> = loaded.diagnostics.iter().filter(|d| d.severity == bt_plan::Severity::Error).map(|d| d.to_string()).collect();
            return Err(format!("The project has errors; fix them first:\n{}", problems.join("\n")));
        }
        let plan = loaded.plan.as_ref().ok_or("The project cannot be read; see plan_check")?;
        let origins = loaded.origins.iter().map(|o| (o.prefix.clone(), loaded.relative(o.file))).collect();
        Ok((serde_json::to_value(plan).map_err(err)?, origins))
    }
    /// Runs a project as one temporary plan file in its folder, so that its relative paths
    /// mean the same, with unsaved Studio text included.
    fn start_project(&mut self, args: &Value, load: bool) -> Result<Value> {
        let root = self.project.clone().ok_or("No project open")?;
        self.preflight_project()?;
        let (mut whole, origins) = match self.whole() {
            Ok(whole) => whole,
            Err(_) => return Ok(json!({"started":false,"diagnostics":self.checked(None)?.diagnostics})),
        };
        // Validation of a project without tests runs every flow once.
        if !load && whole["tests"].as_object().is_none_or(|t| t.is_empty()) {
            let flows: Vec<Value> = whole["flows"].as_object().into_iter().flatten().map(|(flow, _)| json!({"flow":flow,"loops":1})).collect();
            whole["tests"] = json!({"agent":{"duration":"1h","flows":flows}});
        }
        remove_stale_temporaries(&root);
        let temporary = root.join(format!(
            ".bt-validate-{}-{}.yaml",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(err)?.as_nanos()
        ));
        let yaml = bt_plan::write::yaml(&whole);
        atomic_write(&temporary, &yaml)?;
        match self.start_plan(args, load, temporary.clone(), yaml, false) {
            Ok(v) if v["started"] == true => {
                if let Some(run) = &mut self.run {
                    run.temporary = Some(temporary);
                    run.origins = origins;
                }
                self.status()?;
                Ok(v)
            }
            other => {
                let _ = fs::remove_file(temporary);
                other
            }
        }
    }
    fn preflight_project(&self) -> Result<()> {
        let problems = self.problems(None)?;
        if problems.is_empty() { Ok(()) } else { Err(refused(&problems)) }
    }
    fn start(&mut self, args: &Value, load: bool) -> Result<Value> {
        self.ensure_studio_idle()?;
        if self.project.is_some() {
            return self.start_project(args, load);
        }
        let (path, text, studio) = self.document()?;
        let result = self.start_plan(args, load, path, text, studio)?;
        if result["started"] == true {
            self.status()?;
        }
        Ok(result)
    }
    fn start_plan(
        &mut self,
        args: &Value,
        load: bool,
        path: PathBuf,
        text: String,
        studio: bool,
    ) -> Result<Value> {
        if load && !self.allow_load {
            return Err("Load runs require server --allow-load".into());
        }
        if self.run.as_mut().is_some_and(|r| {
            r.child
                .lock()
                .ok()
                .and_then(|mut c| c.try_wait().ok().flatten())
                .is_none()
        }) {
            return Err("A run is already active".into());
        }
        self.preflight(&path, &text)?;
        let checked = bt_plan::check_text(&path, &text);
        if checked.has_errors() {
            return Ok(json!({"started":false,"diagnostics":checked.diagnostics}));
        }
        let no_tests = !load
            && checked
                .plan
                .as_ref()
                .is_some_and(|p| p.tests.is_empty());
        if no_tests && bt_plan::archive::of(&path).is_some() {
            return Err("The plan archive has no tests to validate; validate the plan folder it was packed from".into());
        }
        if (studio && read(&path)? != text) || no_tests {
            let yaml = if no_tests {
                let mut value = bt_plan::source::Source::parse(&text)
                    .map_err(|e| e.message)?
                    .value;
                let flows = checked
                    .plan
                    .as_ref()
                    .unwrap()
                    .flows
                    .keys()
                    .map(|flow| json!({"flow":flow,"loops":1}))
                    .collect::<Vec<_>>();
                value["tests"] = json!({"agent":{"duration":"1h","flows":flows}});
                bt_plan::write::yaml(&value)
            } else {
                text
            };
            remove_stale_temporaries(path.parent().unwrap());
            let temporary = path.parent().unwrap().join(format!(
                ".bt-validate-{}-{}.yaml",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(err)?
                    .as_nanos()
            ));
            atomic_write(&temporary, &yaml)?;
            let result = self.start_plan(args, load, temporary.clone(), yaml, false);
            return match result {
                Ok(v) if v["started"] == true => {
                    if let Some(run) = &mut self.run {
                        run.temporary = Some(temporary);
                    }
                    Ok(v)
                }
                other => {
                    let _ = fs::remove_file(temporary);
                    other
                }
            };
        }
        if !self.allow_scripts {
            let program = bt_engine::program::compile(&checked).map_err(|e| e.join("\n"))?;
            if !program.scripts.is_empty() {
                return Err("Script execution requires server --allow-scripts (trusted code, not sandboxed)".into());
            }
        }
        let timeout = args["timeoutSeconds"].as_u64().unwrap_or(30).clamp(1, 120);
        let mut cmd = Command::new(&self.exe);
        cmd.arg(if load { "run" } else { "validate" })
            .arg(&path)
            .arg("--events")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .current_dir(&self.root);
        for flag in ["test", "profile"] {
            if let Some(v) = args[flag].as_str() {
                cmd.arg(format!("--{flag}")).arg(v);
            }
        }
        self.spawn(cmd, timeout, None)
    }
    fn script_run(&mut self, args: &Value) -> Result<Value> {
        if !self.allow_scripts {
            return Err("script_run requires server --allow-scripts".into());
        }
        if self.run.as_mut().is_some_and(|r| {
            r.child
                .lock()
                .ok()
                .and_then(|mut c| c.try_wait().ok().flatten())
                .is_none()
        }) {
            return Err("A run is already active".into());
        }
        let path = self.resolve(string(args, "path")?, false)?;
        let code = read(&path)?;
        let timeout = args["timeoutSeconds"].as_u64().unwrap_or(5).clamp(1, 120);
        let input=json!({"code":code,"variables":args.get("variables").cloned().unwrap_or(json!({})),"response":args.get("response").cloned().unwrap_or(json!({})),"dir":path.parent(),"timeoutSeconds":timeout}).to_string();
        if input.len() as u64 > MAX_FILE {
            return Err("Script fixture exceeds 8 MiB".into());
        }
        let mut cmd = Command::new(&self.exe);
        cmd.arg("script-probe")
            .current_dir(&self.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        self.spawn(cmd, timeout, Some(input))
    }
    fn spawn(&mut self, mut cmd: Command, timeout: u64, input: Option<String>) -> Result<Value> {
        let mut child = cmd.spawn().map_err(err)?;
        if let Some(input) = input {
            child
                .stdin
                .take()
                .ok_or("Child input unavailable")?
                .write_all(input.as_bytes())
                .map_err(err)?;
        }
        let events = Arc::new(Mutex::new(Capture {
            events: Vec::new(),
            bytes: 0,
            truncated: false,
            readers: 2,
        }));
        for (pipe, label) in [
            (
                Box::new(child.stdout.take().unwrap()) as Box<dyn Read + Send>,
                "stdout",
            ),
            (
                Box::new(child.stderr.take().unwrap()) as Box<dyn Read + Send>,
                "stderr",
            ),
        ] {
            let out = events.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(pipe);
                loop {
                    let mut line = String::new();
                    match reader.by_ref().take(MAX_FILE + 1).read_line(&mut line) {
                        Ok(0) | Err(_) => break,
                        _ => {}
                    }
                    if line.len() as u64 > MAX_FILE {
                        if let Ok(mut capture) = out.lock() {
                            capture.truncated = true;
                        }
                        break;
                    }
                    let value: Value = serde_json::from_str(&line)
                        .unwrap_or_else(|_| json!({"type":label,"message":line.trim_end()}));
                    let size = value.to_string().len();
                    if let Ok(mut capture) = out.lock() {
                        if capture.events.len() < MAX_EVENTS
                            && capture.bytes + size < 4 * 1024 * 1024
                        {
                            capture.bytes += size;
                            capture.events.push(value)
                        } else {
                            capture.truncated = true
                        }
                    }
                }
                if let Ok(mut capture) = out.lock() {
                    capture.readers -= 1;
                }
            });
        }
        let child = Arc::new(Mutex::new(child));
        let weak = Arc::downgrade(&child);
        std::thread::spawn(move || {
            let started = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(50));
                let Some(child) = weak.upgrade() else { break };
                let Ok(mut child) = child.lock() else { break };
                if child.try_wait().ok().flatten().is_some() {
                    break;
                }
                if started.elapsed() >= Duration::from_secs(timeout) {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
            }
        });
        self.run = Some(Run {
            child,
            events,
            started: Instant::now(),
            timeout: Duration::from_secs(timeout),
            exit: None,
            temporary: None,
            source_offset: None,
            origins: Vec::new(),
        });
        Ok(json!({"started":true,"timeoutSeconds":timeout}))
    }
    fn status(&mut self) -> Result<Value> {
        let Some(run) = &mut self.run else {
            return Ok(json!({"state":"idle"}));
        };
        if run.exit.is_none() {
            if let Some(status) = run.child.lock().map_err(err)?.try_wait().map_err(err)? {
                run.exit = Some(status.to_string())
            } else if run.started.elapsed() >= run.timeout {
                let mut child = run.child.lock().map_err(err)?;
                let _ = child.kill();
                let _ = child.wait();
                run.exit = Some("timeout".into())
            }
        }
        let capture = run.events.lock().map_err(err)?;
        let mut result = json!({"state":if run.exit.is_some()&&capture.readers==0{"finished"}else if run.exit.is_some(){"draining"}else{"running"},"exit":run.exit,"events":run.mapped_events(&capture.events),"truncated":capture.truncated});
        drop(capture);
        if let Some(path) = &self.plan {
            if let Err(error) = self.bridge("validation", json!({"path":path,"result":result})) {
                result["studioError"] = json!(error);
            }
        }
        Ok(result)
    }
}
fn atomic_write(path: &Path, text: &str) -> Result<()> {
    if text.len() as u64 > MAX_FILE {
        return Err("File exceeds 8 MiB limit".into());
    }
    let tmp = path.with_file_name(format!(
        ".bt-edit-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(err)?
            .as_nanos()
    ));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp).map_err(err)?;
    let result = (|| {
        file.write_all(text.as_bytes()).map_err(err)?;
        file.sync_all().map_err(err)?;
        fs::rename(&tmp, path).map_err(err)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}})
}
fn tools_list(allow_load: bool) -> Vec<Value> {
    let s = json!({"type":"string"});
    let p = json!({"type":"array","items":{"type":"string"}});
    let mut out = vec![
        tool(
            "plan_open",
            "Open a plan inside the configured folder: a plan file, or a project (a folder with breaktest.yaml, or that file). Returns the latest Studio buffer or file text of the plan, or of `file` of a project; for a project also its files (manifest, flows/, shared/).",
            json!({"path":s,"file":s}),
            &["path"],
        ),
        tool(
            "plan_outline",
            "Read the plan tree with node paths and diagnostics.",
            json!({}),
            &[],
        ),
        tool(
            "plan_check",
            "Check syntax and references without executing requests or scripts.",
            json!({}),
            &[],
        ),
        tool(
            "node_get",
            "Read a node by its path.",
            json!({"path":p,"file":s}),
            &["path"],
        ),
        tool(
            "node_set",
            "Replace a scalar field, preserving surrounding comments; expectedText prevents stale edits.",
            json!({"path":p,"value":{},"expectedText":s,"file":s}),
            &["path", "value", "expectedText"],
        ),
        tool(
            "node_add",
            "Append a list item or add a mapping entry; preserve all existing text.",
            json!({"path":p,"key":s,"value":{},"expectedText":s,"file":s}),
            &["path", "value", "expectedText"],
        ),
        tool(
            "node_remove",
            "Remove a complete block node.",
            json!({"path":p,"expectedText":s,"file":s}),
            &["path", "expectedText"],
        ),
        tool(
            "node_move",
            "Move a complete block node before another node.",
            json!({"path":p,"before":p,"expectedText":s,"file":s}),
            &["path", "before", "expectedText"],
        ),
        tool(
            "plan_patch",
            "Replace one unique exact passage; preserves every byte outside it. Studio applies edits directly to the live buffer.",
            json!({"find":s,"replace":s,"expectedText":s,"file":s}),
            &["find", "replace", "expectedText"],
        ),
        tool(
            "plan_search",
            "Search plan text, at most 100 matching lines; in a project every file unless `file` is given.",
            json!({"query":s,"file":s}),
            &["query"],
        ),
        tool(
            "file_create",
            "Project only: create a flow (flows/<id>.yaml: name, steps, setup, teardown), a shared transaction (shared/transactions/<id>.yaml: steps, run with `call: <id>`) or a header set (shared/headers/<id>.yaml: header names and values, added with `useHeaders: [<id>]`). The id is the file name. Returns the new file's diagnostics.",
            json!({"file":s,"text":s}),
            &["file", "text"],
        ),
        tool(
            "file_delete",
            "Project only: delete a flow, shared transaction or header set file. expectedText is its current text. Tests, calls or requests that still name it show up in the returned diagnostics.",
            json!({"file":s,"expectedText":s}),
            &["file", "expectedText"],
        ),
        tool(
            "proposal_status",
            "Read whether the live editor acknowledged a document update. Edits remain unsaved.",
            json!({"id":s}),
            &["id"],
        ),
        tool(
            "validate_from",
            "Validate selected top-level flow step and subsequent steps in fresh user state, with flow setup/teardown. Skipped steps do not supply variables/cookies. Uses a temporary single-flow test; nested starts are rejected.",
            json!({"path":p,"file":s,"profile":s,"timeoutSeconds":{"type":"integer","minimum":1,"maximum":120}}),
            &["path"],
        ),
        tool(
            "validate",
            "Run every flow once with one user, or with `test` the flows of that test; returns immediately. Each flow runs under its own `profile` or the default one unless `profile` is given. Poll run_status for request/response data, which can contain credentials.",
            json!({"test":s,"profile":s,"timeoutSeconds":{"type":"integer","minimum":1,"maximum":120}}),
            &[],
        ),
        tool(
            "run_status",
            "Read validation progress and captured wire data, which may contain credentials. Bounded to 2000 events.",
            json!({}),
            &[],
        ),
        tool(
            "run_stop",
            "Cancel the active child process.",
            json!({}),
            &[],
        ),
        tool(
            "correlation_suggest",
            "Suggest response values reused in later requests from captured validation (can contain credentials): matches of the predefined correlation rules (OAuth, ASP.NET, JSF, CSRF, SAML, Keycloak, Entra ID, Okta, Salesforce, SAP, …) with their extractor, and JSON values. Does not edit anything.",
            json!({}),
            &[],
        ),
        tool(
            "correlation_apply",
            "Add a reviewed extractor to sourcePath and replace the literal value in explicitly selected scalar targetPaths; never changes other fields.",
            json!({"sourcePath":p,"variable":s,"value":s,"extractor":{"type":"object"},"targetPaths":{"type":"array","items":p},"expectedText":s,"file":s}),
            &[
                "sourcePath",
                "variable",
                "value",
                "extractor",
                "targetPaths",
                "expectedText",
            ],
        ),
        tool(
            "response_search",
            "Search captured validation events, including request/response bodies which may contain credentials.",
            json!({"query":s}),
            &["query"],
        ),
        tool(
            "import_har",
            "Convert a HAR inside the plan folder. Without out, preview only; with out, create a new folder. May read recorded credentials.",
            json!({"path":s,"out":s}),
            &["path"],
        ),
        tool(
            "import_curl",
            "Convert curl commands (one per line, as browsers copy them) to a plan. Files named with @file are not read. Without out, preview only; with out, create a new folder. May contain credentials.",
            json!({"command":s,"out":s}),
            &["command"],
        ),
        tool(
            "import_jmx",
            "Convert plain JMX inside the plan folder. External assets are not read; missing files appear in the report. ZIP archives need the CLI importer.",
            json!({"path":s,"out":s}),
            &["path"],
        ),
        tool(
            "script_run",
            "Run one trusted script against supplied recorded response and variables in a bounded child process; requires --allow-scripts. Poll run_status for results/logs.",
            json!({"path":s,"variables":{"type":"object","additionalProperties":{"type":"string"}},"response":{"type":"object","properties":{"status":{"type":"integer"},"body":s,"headers":{"type":"object","additionalProperties":{"type":"string"}}}},"timeoutSeconds":{"type":"integer","minimum":1,"maximum":120}}),
            &["path"],
        ),
        tool(
            "script_get",
            "Read a script or recorded text file inside the plan folder; recordings can contain credentials.",
            json!({"path":s}),
            &["path"],
        ),
        tool(
            "script_set",
            "Save JavaScript with an optimistic text precondition; execution is separate.",
            json!({"path":s,"text":s,"expectedText":s}),
            &["path", "text", "expectedText"],
        ),
        tool(
            "schema",
            "Read the installed engine plan schema.",
            json!({}),
            &[],
        ),
        tool(
            "functions",
            "Read available native template functions.",
            json!({}),
            &[],
        ),
        tool(
            "feature_doc",
            "Read feature documentation, optionally filtered by section title.",
            json!({"topic":s}),
            &[],
        ),
        tool(
            "script_api",
            "Read the installed JavaScript API declarations.",
            json!({}),
            &[],
        ),
    ];
    if allow_load {
        out.push(tool("run_start","Start a load run of the test named by `test` (required; the error lists the tests otherwise), explicitly enabled at server startup; bounded by timeoutSeconds.",json!({"test":s,"profile":s,"timeoutSeconds":{"type":"integer","minimum":1,"maximum":120}}),&[]))
    }
    out
}
fn validate_arguments(schema: &Value, value: &Value) -> Result<()> {
    let valid = match schema["type"].as_str() {
        Some("string") => value.is_string(),
        Some("integer") => value.as_i64().is_some(),
        Some("object") => value.is_object(),
        Some("array") => value.is_array(),
        _ => true,
    };
    if !valid {
        return Err(format!("Expected {}", schema["type"]));
    }
    if let Some(number) = value.as_i64() {
        if schema["minimum"].as_i64().is_some_and(|min| number < min)
            || schema["maximum"].as_i64().is_some_and(|max| number > max)
        {
            return Err("Argument is outside the allowed range".into());
        }
    }
    if let Some(map) = value.as_object() {
        if let Some(required) = schema["required"].as_array() {
            for key in required {
                let key = key.as_str().unwrap_or("");
                if !map.contains_key(key) {
                    return Err(format!("Missing argument: {key}"));
                }
            }
        }
        for (key, value) in map {
            if let Some(property) = schema["properties"].get(key) {
                validate_arguments(property, value).map_err(|e| format!("{key}: {e}"))?;
            } else if schema["additionalProperties"] == false {
                return Err(format!("Unknown argument: {key}"));
            } else if schema["additionalProperties"].is_object() {
                validate_arguments(&schema["additionalProperties"], value)?;
            }
        }
    }
    if let Some(items) = value.as_array() {
        if schema["items"].is_object() {
            for item in items {
                validate_arguments(&schema["items"], item)?;
            }
        }
    }
    Ok(())
}
fn rpc_error(id: Value, code: i32, message: impl Into<String>) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message.into()}})
}
pub fn serve(root: &Path, exe: PathBuf, allow_load: bool, allow_scripts: bool) -> Result<()> {
    let server = Server::new(root, exe, allow_load, allow_scripts)?;
    serve_io(server, std::io::stdin().lock(), std::io::stdout().lock())
}
fn serve_io(mut server: Server, mut input: impl BufRead, mut output: impl Write) -> Result<()> {
    let mut initialized = false;
    let mut ready = false;
    loop {
        let mut line = String::new();
        let count = input
            .by_ref()
            .take(MAX_MESSAGE + 1)
            .read_line(&mut line)
            .map_err(err)?;
        if count == 0 {
            break;
        }
        if count as u64 > MAX_MESSAGE {
            return Err("MCP request exceeds 16 MiB limit".into());
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Err(e) => Some(rpc_error(Value::Null, -32700, e.to_string())),
            Ok(v) => {
                let id = v.get("id").cloned();
                let method = v["method"].as_str();
                if !v.is_object()
                    || v["jsonrpc"] != "2.0"
                    || method.is_none()
                    || id
                        .as_ref()
                        .is_some_and(|id| !id.is_string() && !id.is_number() && !id.is_null())
                {
                    Some(rpc_error(
                        id.unwrap_or(Value::Null),
                        -32600,
                        "Invalid JSON-RPC request",
                    ))
                } else if id.is_none() {
                    if method == Some("notifications/initialized") && initialized {
                        ready = true;
                    }
                    None
                } else {
                    let id = id.unwrap();
                    let params = v.get("params").cloned().unwrap_or_else(|| json!({}));
                    let result: std::result::Result<Value, (i32, String)> = match method.unwrap() {
                        "initialize" if !initialized => {
                            if !params["protocolVersion"].is_string()
                                || !params["clientInfo"].is_object()
                                || !params["capabilities"].is_object()
                            {
                                Err((-32602,"initialize requires protocolVersion, clientInfo and capabilities".into()))
                            } else {
                                initialized = true;
                                Ok(
                                    json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"breaktest","version":env!("CARGO_PKG_VERSION")},"instructions":GUIDE}),
                                )
                            }
                        }
                        "ping" => Ok(json!({})),
                        _ if !ready => Err((
                            -32002,
                            "Initialize and send notifications/initialized first".into(),
                        )),
                        "tools/list" => Ok(json!({"tools":tools_list(server.allow_load)})),
                        "tools/call" => {
                            if let Some(name) = params["name"].as_str() {
                                let args = params
                                    .get("arguments")
                                    .cloned()
                                    .unwrap_or_else(|| json!({}));
                                if !args.is_object() {
                                    Err((-32602, "arguments must be an object".into()))
                                } else if !tools_list(server.allow_load)
                                    .iter()
                                    .any(|t| t["name"] == name)
                                {
                                    Err((-32602, format!("Unknown or unavailable tool: {name}")))
                                } else if let Err(error) = validate_arguments(
                                    &tools_list(server.allow_load)
                                        .iter()
                                        .find(|t| t["name"] == name)
                                        .unwrap()["inputSchema"],
                                    &args,
                                ) {
                                    Err((-32602, error))
                                } else {
                                    let (result, is_error) = match server.call(name, &args) {
                                        Ok(v) => (v, false),
                                        Err(e) => (json!({"error":e}), true),
                                    };
                                    Ok(
                                        json!({"content":[{"type":"text","text":result.to_string()}],"isError":is_error}),
                                    )
                                }
                            } else {
                                Err((-32602, "Missing tool name".into()))
                            }
                        }
                        _ => Err((-32601, "Method not found".into())),
                    };
                    Some(match result {
                        Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
                        Err((code, msg)) => rpc_error(id, code, msg),
                    })
                }
            }
        };
        if let Some(reply) = reply {
            writeln!(output, "{reply}").map_err(err)?;
            output.flush().map_err(err)?;
        }
    }
    Ok(())
}

/// Writes AGENTS.md, CLAUDE.md and .mcp.json. `allow_scripts` adds `--allow-scripts` to the
/// configured server: imported plans with script placeholders cannot validate without it.
pub fn init_agent(root: &Path, exe: &Path, allow_scripts: bool) -> Result<Value> {
    let root = root.canonicalize().map_err(err)?;
    let mut args = json!(["mcp", "--root", root]);
    if allow_scripts {
        args.as_array_mut().unwrap().push(json!("--allow-scripts"));
    }
    let configuration = json!({"mcpServers":{"breaktest":{"command":exe,"args":args}}});
    let files = [
        ("AGENTS.md", GUIDE.to_owned()),
        ("CLAUDE.md", GUIDE.to_owned()),
        (
            ".mcp.json",
            serde_json::to_string_pretty(&configuration).map_err(err)?,
        ),
    ];
    for (name, _) in &files {
        if root.join(name).exists() {
            return Err(format!(
                "{} already exists; refusing to overwrite existing agent configuration",
                name
            ));
        }
    }
    for (name, text) in files {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        let mut f = options.open(root.join(name)).map_err(err)?;
        f.write_all(text.as_bytes()).map_err(err)?;
    }
    Ok(
        json!({"created":["AGENTS.md","CLAUDE.md",".mcp.json"],"mcp":configuration,"note":".mcp.json is Claude-compatible; use the displayed command and args in other clients' MCP settings."}),
    )
}

/// Private CLI child entry point; caller enforces a wall-clock timeout.
pub fn script_probe() -> Result<Value> {
    use std::{cell::RefCell, collections::HashMap};
    let mut input = String::new();
    std::io::stdin()
        .take(MAX_FILE + 1)
        .read_to_string(&mut input)
        .map_err(err)?;
    if input.len() as u64 > MAX_FILE {
        return Err("Script input too large".into());
    }
    let data: Value = serde_json::from_str(&input).map_err(err)?;
    let variables: HashMap<String, String> =
        serde_json::from_value(data["variables"].clone()).map_err(err)?;
    let vars = RefCell::new(vec![]);
    let extra = RefCell::new(variables);
    let slots = HashMap::new();
    let mut headers = http::HeaderMap::new();
    if let Some(map) = data["response"]["headers"].as_object() {
        for (k, v) in map {
            headers.insert(
                http::HeaderName::from_bytes(k.as_bytes()).map_err(err)?,
                http::HeaderValue::from_str(v.as_str().ok_or("Headers must be strings")?)
                    .map_err(err)?,
            );
        }
    }
    let response = bt_engine::http::Response {
        elapsed: Duration::ZERO,
        stats: None,
        status: data["response"]["status"]
            .as_u64()
            .unwrap_or(200)
            .try_into()
            .map_err(err)?,
        headers,
        body: bytes::Bytes::from(data["response"]["body"].as_str().unwrap_or("").to_owned()),
        latency: Duration::ZERO,
        connect: None,
        sent: 0,
        received: 0,
        http2: false,
        wire: None,
    };
    // `files.*` paths start at the script's folder; the engine's time limit is the caller's,
    // less a margin, so a runaway script reports a time-limit error before the caller kills
    // the process.
    let runtime = bt_engine::script::Runtime::new(
        data["dir"].as_str().unwrap_or("."),
        Duration::from_secs(data["timeoutSeconds"].as_u64().unwrap_or(5).clamp(1, 120))
            - Duration::from_millis(250),
    );
    let mut engine = bt_engine::script::Engine::new(
        &[bt_engine::script::Source {
            name: "agent script probe".into(),
            code: string(&data, "code")?.into(),
            kind: bt_engine::script::Kind::Body,
        }],
        &runtime,
    )?;
    let call = bt_engine::script::Call {
        vars: &vars,
        extra: &extra,
        slots: &slots,
        request: None,
        response: Some(&response),
        user: 1,
        iteration: 0,
        verbose: true,
        client: None,
        result: None,
        state: None,
    };
    let result = engine.run(0, &call);
    Ok(
        json!({"type":"script_result","ok":result.is_ok(),"error":result.err(),"variables":extra.into_inner()}),
    )
}

#[cfg(test)]
mod tests;
