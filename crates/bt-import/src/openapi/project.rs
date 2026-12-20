//! Writes an OpenAPI document's request functions into a TypeScript project: one module per
//! tag in `api/<document>/`, each imported by `breaktest.config.ts` so the project knows them.

use super::{Converted, Group};
use crate::har_project::write_all;
use crate::{Error, ImportProgress};
use bt_codegen::config::{Config, Edits};
use serde_json::{Map, json};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// What an OpenAPI import added to a project.
#[derive(Debug)]
pub struct Imported {
    /// The project's `breaktest.config.ts`.
    pub config: PathBuf,
    /// The folder of the modules, `api/<document>`.
    pub folder: PathBuf,
    /// The modules, by their path in the project.
    pub modules: Vec<String>,
    /// How many request functions they hold.
    pub functions: usize,
    /// What to know or do after the import.
    pub notes: Vec<String>,
}

/// A lower-case name for a file or folder: letters, digits and dashes.
fn slug(name: &str, fallback: &str) -> String {
    let mut slug = String::new();
    for c in name.chars().take(48) {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-');
    if slug.is_empty() { fallback } else { slug }.to_owned()
}

/// The first of `name`, `name-2`, … that `taken` does not hold.
fn free(name: &str, mut taken: impl FnMut(&str) -> bool) -> String {
    std::iter::once(name.to_owned())
        .chain((2..).map(|n| format!("{name}-{n}")))
        .find(|candidate| !taken(candidate))
        .expect("a free name")
}

/// The most of an operation's summary that goes above its function.
const SUMMARY: usize = 160;

/// A text of the document or a file name as part of a comment: on one line (line and
/// paragraph separators are white space too), and without the end of a block comment.
fn plain(text: &str) -> String {
    // Control characters go first: taking one out of `*<control>/` would make a `*/`.
    let visible: String = text
        .chars()
        .filter(|c| !c.is_control() || c.is_whitespace())
        .collect();
    visible
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace("*/", "* /")
}

/// The module of a group's functions, each with what the document says about its operation.
fn module(
    group: &Group,
    title: &str,
    source: &str,
    hints: &mut bt_codegen::Hints,
    ask: impl FnOnce() -> crate::Traceparent,
) -> Result<String, Error> {
    let transactions: Map<String, serde_json::Value> = group
        .operations
        .iter()
        .map(|op| {
            (
                op.function.clone(),
                json!({"steps": [{"request": op.request}]}),
            )
        })
        .collect();
    let plan = json!({"version": 3, "name": title, "shared": {"transactions": transactions}});
    let decoded = bt_codegen::ir::decode(&plan)?;
    hints.traceparent = decoded.traceparent(ask);
    let emitted = bt_codegen::emit_files(&decoded, hints, "api")?;
    let (_, mut code) = emitted
        .modules
        .into_iter()
        .find(|(path, _)| path == "api/shared.ts")
        .ok_or("the OpenAPI document gave no request function")?;
    for op in &group.operations {
        // At the start of a line: a text of the document is inside a string, on one line.
        let head = format!("\nexport async function {}(vu: VU)", op.function);
        let at = code
            .find(&head)
            .ok_or_else(|| format!("the function {} was not written", op.function))?
            + 1;
        let mut comment = format!("/** {}", plain(&op.label));
        // A summary is a line; a description that stands in for one is cut to a line.
        let mut summary = plain(&op.summary);
        if summary.chars().count() > SUMMARY {
            summary = summary
                .chars()
                .take(SUMMARY - 1)
                .collect::<String>()
                .trim_end()
                .to_owned()
                + "…";
        }
        if !summary.is_empty() {
            comment.push_str(&format!(": {summary}"));
        }
        comment.push_str(" */\n");
        for todo in &op.todo {
            comment.push_str(&format!("// TODO(bt import): {}\n", plain(todo)));
        }
        code.insert_str(at, &comment);
    }
    Ok(format!(
        "// {}: {} request{} imported from {}, with sample values.\n{code}",
        plain(&group.name),
        group.operations.len(),
        if group.operations.len() == 1 { "" } else { "s" },
        plain(source),
    ))
}

/// Adds the request functions of the OpenAPI document `source`, a file or a URL (see [`url`]),
/// to the project of `manifest`.
pub fn import_into(source: &Path, manifest: &Path) -> Result<Imported, Error> {
    import_into_with_traces(source, manifest, crate::Traceparent::default)
}

pub fn import_into_with_traces(
    source: &Path,
    manifest: &Path,
    ask: crate::TracePrompt,
) -> Result<Imported, Error> {
    import_into_with_progress(source, manifest, ask, ImportProgress::SILENT)
}

pub fn import_into_with_progress(
    source: &Path,
    manifest: &Path,
    ask: crate::TracePrompt,
    progress: ImportProgress<'_>,
) -> Result<Imported, Error> {
    add_to_manifest(source, manifest, ask, progress, || read(source))
}

fn add_to_manifest(
    source: &Path,
    manifest: &Path,
    ask: crate::TracePrompt,
    progress: ImportProgress<'_>,
    convert: impl FnOnce() -> Result<Converted, Error>,
) -> Result<Imported, Error> {
    let config_path = manifest
        .canonicalize()
        .map_err(|e| format!("cannot open {}: {e}", manifest.display()))?;
    add(convert()?, source, &config_path, false, ask, progress)
}

/// Creates the project `out`, which must not exist, with the request functions of the OpenAPI
/// document `source`, a file or a URL: the starter project, sending to the document's server.
pub fn import(source: &Path, out: &Path) -> Result<Imported, Error> {
    import_with_traces(source, out, crate::Traceparent::default)
}

pub fn import_with_traces(
    source: &Path,
    out: &Path,
    ask: crate::TracePrompt,
) -> Result<Imported, Error> {
    import_with_progress(source, out, ask, ImportProgress::SILENT)
}

pub fn import_with_progress(
    source: &Path,
    out: &Path,
    ask: crate::TracePrompt,
    progress: ImportProgress<'_>,
) -> Result<Imported, Error> {
    create(source, out, ask, progress, || read(source))
}

/// Import pasted JSON in memory. The label is used for generated names only.
pub fn import_pasted(
    text: &str,
    manifest: Option<&Path>,
    folder: Option<&Path>,
    ask: crate::TracePrompt,
) -> Result<Imported, Error> {
    import_pasted_with_progress(text, manifest, folder, ask, ImportProgress::SILENT)
}

pub fn import_pasted_with_progress(
    text: &str,
    manifest: Option<&Path>,
    folder: Option<&Path>,
    ask: crate::TracePrompt,
    progress: ImportProgress<'_>,
) -> Result<Imported, Error> {
    let label = Path::new("openapi.json");
    let convert = || Ok(super::convert(text, "the pasted OpenAPI document")?);
    if let Some(manifest) = manifest {
        add_to_manifest(label, manifest, ask, progress, convert)
    } else {
        let out = crate::free_folder(
            folder.ok_or("Choose a folder for the new project")?,
            "openapi",
        );
        create(label, &out, ask, progress, convert)
    }
}

fn create(
    source: &Path,
    out: &Path,
    ask: crate::TracePrompt,
    progress: ImportProgress<'_>,
    convert: impl FnOnce() -> Result<Converted, Error>,
) -> Result<Imported, Error> {
    if out.exists() {
        return Err(Error::AlreadyExists {
            path: out.to_owned(),
            detail: "exists; give a new folder",
        });
    }
    // Read first: a document that does not convert leaves no folder behind.
    let converted = convert()?;
    let mut config = bt_codegen::starter::config(&converted.title)?;
    if let Some(server) = &converted.server {
        // The profile's address, not a project that happens to be named like it.
        config = config.replacen(
            "baseUrl: \"http://localhost\"",
            &format!("baseUrl: {}", bt_plan::ts_syntax::quote(server)),
            1,
        );
    }
    let flow = bt_codegen::starter::flow()?;
    let io = |e: std::io::Error| format!("cannot create {}: {e}", out.display());
    let parent = match out.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        Some(parent) => {
            fs::create_dir_all(parent).map_err(io)?;
            parent.to_owned()
        }
        None => PathBuf::from("."),
    };
    // The project is made in a folder of its own beside where it goes, inside a folder only
    // this user can open, under a name nobody else has, and moved into place in one step
    // when it is whole. A failure removes that folder only: nothing anyone else can have
    // opened or saved is touched.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let staging = parent.join(format!(".bt-import-{}-{stamp}", std::process::id()));
    let private = &mut fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(private, 0o700);
    private.create(&staging).map_err(io)?;
    // The project itself has the access any new folder gets: it is what stays.
    let building = staging.join("project");
    if let Err(e) = fs::create_dir(&building) {
        let _ = fs::remove_dir(&staging);
        return Err(io(e).into());
    }
    // A failure takes back what this import wrote, file by file, and each folder only when
    // nothing else is in it: whatever another put in the staging folder stays, with it.
    let take_back = |modules: &[String], starter: crate::har_project::Written| {
        // Only through folders that are still folders: one that was made a link since
        // leads somewhere else, and nothing there is this import's.
        let folder = |path: &Path| fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir());
        let ours = |file: &Path| {
            file.ancestors()
                .skip(1)
                .take_while(|parent| parent.starts_with(&staging))
                .all(folder)
        };
        if !ours(&building.join(bt_codegen::starter::FLOW_FILE)) {
            return;
        }
        for module in modules.iter().filter(|module| ours(&building.join(module))) {
            let file = building.join(module);
            let _ = fs::remove_file(&file);
            // `api/<document>`, then `api`.
            for folder in file.ancestors().skip(1).take(2) {
                let _ = fs::remove_dir(folder);
            }
        }
        starter.undo();
        let _ = fs::remove_dir(&building);
        let _ = fs::remove_dir(&staging);
    };
    let config_path = building.join(bt_plan::typescript::MANIFEST);
    let starter = match write_all(&[
        (
            building.join(bt_codegen::starter::FLOW_FILE),
            flow.as_bytes().to_vec(),
        ),
        (config_path.clone(), config.into_bytes()),
    ]) {
        Ok(starter) => starter,
        Err(error) => {
            take_back(&[], Default::default());
            return Err(error);
        }
    };
    // The document as it was read above: the profile and the requests are one reading.
    // When this fails it has taken back its own modules.
    let imported = match add(converted, source, &config_path, true, ask, progress) {
        Ok(imported) => imported,
        Err(error) => {
            take_back(&[], starter);
            return Err(error);
        }
    };
    // Into place: onto nothing, or an empty folder; a folder with something in it, or a
    // file, made there meanwhile is another's and stays.
    let moved = match out.exists() {
        true => Err(None),
        false => fs::rename(&building, out).map_err(Some),
    };
    if let Err(why) = moved {
        take_back(&imported.modules, starter);
        return Err(match why.filter(|_| !out.exists()) {
            Some(e) => io(e).into(),
            None => Error::AlreadyExists {
                path: out.to_owned(),
                detail: "exists; give a new folder",
            },
        });
    }
    let _ = fs::remove_dir(&staging);
    bt_plan::editor_support::enable(out)?;
    let folder = imported
        .folder
        .strip_prefix(&building)
        .map(|relative| out.join(relative))
        .unwrap_or_else(|_| imported.folder.clone());
    Ok(Imported {
        config: out.join(bt_plan::typescript::MANIFEST),
        folder,
        ..imported
    })
}

/// The document is a file, or with `http://` or `https://` in front a URL to fetch it from.
pub fn url(source: &Path) -> Option<&str> {
    source.to_str().filter(|text| {
        let scheme = text
            .split_once("://")
            .map(|(scheme, _)| scheme.to_ascii_lowercase());
        matches!(scheme.as_deref(), Some("http" | "https"))
    })
}

/// A URL as it is shown and written into the project: without the credentials and the
/// query it may carry (`https://user:secret@host/api.json?token=…`), which are for the
/// fetch only.
pub fn shown(address: &str) -> String {
    match url::Url::parse(address) {
        Ok(mut parsed) => {
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
            parsed.set_query(None);
            parsed.set_fragment(None);
            parsed.to_string()
        }
        Err(_) => "the URL".to_owned(),
    }
}

/// What the document is called in the modules' comments, and the name its folder gets: a
/// file's name and stem; of a URL its last part, and the host's first name
/// (`https://shop-api.example/v1/swagger.json`: `swagger.json` and `shop-api`), since the
/// documents of many APIs are all called `swagger.json`.
pub fn names(source: &Path) -> (String, String) {
    let text = |name: Option<&std::ffi::OsStr>| {
        name.map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    // A URL this cannot take apart is not looked into: its text may hold what signs in.
    if url(source).is_some_and(|address| url::Url::parse(address).is_err()) {
        return ("the OpenAPI document".to_owned(), "openapi".to_owned());
    }
    match url(source).and_then(|address| url::Url::parse(address).ok()) {
        Some(address) => {
            let file = address
                .path_segments()
                .and_then(|mut parts| parts.next_back().map(str::to_owned))
                .filter(|part| !part.is_empty())
                .unwrap_or_else(|| "the OpenAPI document".into());
            let host = address.host_str().unwrap_or_default();
            // The host's first name, as a folder can be called (an address has `[` and `:`).
            let stem = slug(host.split('.').next().unwrap_or_default(), "openapi");
            (file, stem)
        }
        None => (text(source.file_name()), text(source.file_stem())),
    }
}

/// The most of a document that is fetched: as much as a module may hold.
const FETCH_LIMIT: u64 = 32 * 1024 * 1024;

/// The document at `address`, and where it was in the end: a redirect leads to the host
/// that serves it.
fn fetch(address: &str) -> Result<(String, String), Error> {
    use ureq::ResponseExt;
    let said = shown(address);
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(30)))
            .build(),
    );
    // Uncompressed, so the limit is on what is read into memory. Errors say the URL as it
    // is shown, and the kind of failure: the client's own text may hold the whole URL.
    let mut response = agent
        .get(address)
        .header("Accept", "application/json")
        .header("Accept-Encoding", "identity")
        .header("User-Agent", "BreakTest")
        .call()
        .map_err(|e| {
            let why = match e {
                ureq::Error::StatusCode(status) => format!("the server answered {status}"),
                ureq::Error::Timeout(_) => "it took longer than 30 seconds".to_owned(),
                ureq::Error::Io(e) => e.to_string(),
                ureq::Error::HostNotFound => "the host was not found".to_owned(),
                ureq::Error::TooManyRedirects => "it redirects too often".to_owned(),
                _ => "the connection failed".to_owned(),
            };
            format!("cannot fetch {said}: {why}")
        })?;
    // Relative server paths resolve against the final document URL after redirects.
    let location = shown(&response.get_uri().to_string());
    let text = response
        .body_mut()
        .with_config()
        .limit(FETCH_LIMIT)
        .read_to_string()
        .map_err(|_| {
            format!(
                "cannot read {said}: it is not text, or larger than {} MB",
                FETCH_LIMIT >> 20
            )
        })?;
    Ok((text, location))
}

fn read(source: &Path) -> Result<Converted, Error> {
    let (name, _) = names(source);
    let name = if name.is_empty() {
        "the OpenAPI document".to_owned()
    } else {
        name
    };
    let (text, location) = match url(source) {
        Some(address) => {
            let (text, location) = fetch(address)?;
            (text, Some(location))
        }
        None => (
            fs::read_to_string(source)
                .map_err(|e| format!("cannot read {}: {e}", source.display()))?,
            None,
        ),
    };
    // A document that names no server (or only a path) is served by the host it came from.
    Ok(super::convert_at(&text, &name, location.as_deref())?)
}

fn add(
    converted: Converted,
    source: &Path,
    config_path: &Path,
    new: bool,
    ask: crate::TracePrompt,
    progress: ImportProgress<'_>,
) -> Result<Imported, Error> {
    // One import at a time in this process (Studio's windows share it): two that read the
    // same configuration would each write their own imports over the other's.
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = config_path.parent().ok_or("the project has no folder")?;
    let original = fs::read_to_string(config_path)
        .map_err(|e| format!("cannot read {}: {e}", config_path.display()))?;
    let target = Config::read(&original)?;
    let (file, stem) = names(source);
    // A URL is said with its host and path: its last part alone does not say which API it
    // was. Not with what it may carry to sign in.
    let file = url(source).map(shown).unwrap_or(file);
    let namespace = free(&slug(&stem, "openapi"), |name| {
        root.join("api").join(name).exists()
    });
    let folder = format!("api/{namespace}");
    let mut taken = BTreeSet::new();
    let mut writes: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    let mut modules = Vec::new();
    let mut choice = None;
    let mut hints = bt_codegen::Hints::default();
    let total = converted.groups.len();
    progress.count("Generating OpenAPI modules", 0, total);
    for group in &converted.groups {
        let name = free(&slug(&group.name, "endpoints"), |name| taken.contains(name));
        taken.insert(name.clone());
        let path = format!("{folder}/{name}.ts");
        writes.push((
            root.join(&path),
            module(group, &converted.title, &file, &mut hints, || {
                *choice.get_or_insert_with(ask)
            })?
            .into_bytes(),
        ));
        modules.push(path);
        progress.count("Generating OpenAPI modules", modules.len(), total);
    }
    // The configuration imports each module, as it does a functions file made in Studio: a
    // module nothing imports is not part of the project.
    let imports: Vec<String> = modules
        .iter()
        .map(|path| format!("import \"./{}\";", path.trim_end_matches(".ts")))
        .collect();
    let mut edits = Edits::default();
    edits.insert(target.add_import(&imports.join("\n")));
    let updated = edits.apply(&original)?;

    // The configuration is replaced in one step by a finished copy beside it, so a write that
    // fails half-way leaves the project's own as it was.
    let staged = root.join(format!(".{namespace}-openapi-config.tmp"));
    writes.push((staged.clone(), updated.clone().into_bytes()));
    let written = crate::har_project::write_with_progress(&writes, progress)?;
    progress.stage("Validating the project");
    let finish = (|| -> Result<(), String> {
        let buffers = bt_plan::load::Buffers::from([(config_path.to_path_buf(), updated.clone())]);
        bt_plan::typescript::prepare_buffers(config_path, buffers).map_err(|issues| {
            issues
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        })?;
        if fs::read_to_string(config_path).map_err(|e| e.to_string())? != original {
            return Err("the project configuration changed during the import".into());
        }
        let permissions = fs::metadata(config_path)
            .map_err(|e| e.to_string())?
            .permissions();
        fs::set_permissions(&staged, permissions).map_err(|e| e.to_string())?;
        fs::rename(&staged, config_path).map_err(|e| e.to_string())
    })();
    if let Err(error) = finish {
        written.undo();
        return Err(format!("the OpenAPI document was not added: {error}").into());
    }

    let functions = converted.operations().count();
    // What was done, then what to know, then what is left to do: each a line that starts
    // with what it is about.
    let plural = |count: usize| if count == 1 { "" } else { "s" };
    let mut notes = vec![format!(
        "Imported {functions} request function{} into {folder} ({} module{}, one per tag)",
        plural(functions),
        modules.len(),
        plural(modules.len()),
    )];
    notes.push(match (&converted.server, new) {
        (Some(server), true) if converted.fetched => format!(
            "Base URL set to {server}, where the document was fetched (it names no server)"
        ),
        (Some(server), true) => format!("Base URL set to {server}"),
        (Some(server), false) => format!(
            "Base URL not changed: the API is at {server}, and the requests go to the profile's `http.baseUrl`"
        ),
        (None, _) => {
            "No base URL: the document names no server. Set `http.baseUrl` in the profile".into()
        }
    });
    notes.push("Use: import a function into a flow and call it with `await name(vu)`".into());
    notes.push(
        "Values are samples (the document's examples, or `sample_…` placeholders): replace them with real data"
            .into(),
    );
    notes.extend(converted.notes.iter().cloned());
    for op in converted.operations() {
        if let Some(url) = op.request["url"].as_str() {
            let own = url.split('/').take(3).collect::<Vec<_>>().join("/");
            notes.push(format!(
                "Own server: {} (`{}`) is sent to {own}, not to the profile's `http.baseUrl`",
                op.label, op.function
            ));
        }
    }
    let todo = converted
        .operations()
        .map(|op| op.todo.len())
        .sum::<usize>();
    if todo > 0 {
        notes.push(format!(
            "To do: {todo} thing{} left, marked `TODO(bt import)` above the function{}",
            plural(todo),
            plural(todo)
        ));
        for op in converted.operations() {
            for item in &op.todo {
                notes.push(format!("To do: {} (`{}`): {item}", op.label, op.function));
            }
        }
    }
    Ok(Imported {
        config: config_path.to_path_buf(),
        folder: root.join(&folder),
        modules,
        functions,
        notes,
    })
}
