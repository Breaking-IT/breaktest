//! A recording, a HAR file or curl commands, as a flow of a TypeScript project: the flow becomes
//! the module `flows/<id>.ts` (its header sets and shared functions are its own, so no name can
//! clash); `breaktest.config.ts` imports it and runs it in a new test named after it, so it is
//! part of the plan and Validate runs it. Upload files go to `files/<id>/`, and what was
//! recorded for each request goes to `recorded/`, by the request's `id`. See [`typescript`].
//!
//! Every recording import has this layout: [`add`] puts the flow in an open project, [`create`]
//! makes a new project for it (the configuration with the recording's profile, then the same
//! steps as [`add`]). The import works on the converted plan as data, so it follows whatever
//! the converters make.

use crate::Error;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

mod typescript;
pub use typescript::jmx::{
    import_typescript_into, import_typescript_into_with_progress,
    import_typescript_into_with_traces,
};
pub use typescript::recording_flow_id;

/// What is imported.
pub enum Source<'a> {
    /// A HAR file, converted with these options.
    Har {
        path: &'a Path,
        options: crate::har::Options,
    },
    /// curl commands; files they name with `@file` are read relative to `dir`.
    Curl {
        text: &'a str,
        dir: &'a Path,
        name: &'a str,
    },
}

#[derive(Debug, serde::Serialize)]
pub struct ProjectImported {
    /// The new flow file.
    pub path: String,
    pub flow: String,
    pub requests: usize,
    pub transactions: usize,
    pub notes: Vec<String>,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !id.starts_with('-')
}

/// The default profile of a plan: the one with `default: true`, or the only one.
fn default_profile(plan: &Value) -> Option<&Value> {
    let profiles = plan["profiles"].as_object()?;
    profiles
        .values()
        .find(|p| p["default"] == Value::Bool(true))
        .or_else(|| {
            (profiles.len() == 1)
                .then(|| profiles.values().next())
                .flatten()
        })
}

/// Whether the default profile follows redirects (`http.followRedirects`, default false).
fn follows_redirects(plan: &Value) -> bool {
    default_profile(plan)
        .and_then(|p| p["http"]["followRedirects"].as_bool())
        .unwrap_or(false)
}

/// Every request mapping in a list of steps, however deeply nested.
fn each_request(value: &mut Value, visit: &mut dyn FnMut(&mut Map<String, Value>)) {
    match value {
        Value::Object(map) => {
            if let Some(Value::Object(request)) = map.get_mut("request") {
                visit(request);
            }
            for (key, inner) in map.iter_mut() {
                if key != "request" {
                    each_request(inner, visit);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| each_request(item, visit)),
        _ => {}
    }
}

/// Changes every `file:` value that names one of the moved upload files.
fn move_files(value: &mut Value, moved: &[(String, String)]) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map.iter_mut() {
                match inner {
                    Value::String(text) if key == "file" => {
                        if let Some((_, to)) = moved.iter().find(|(from, _)| from == text) {
                            *text = to.clone();
                        }
                    }
                    _ => move_files(inner, moved),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| move_files(item, moved)),
        _ => {}
    }
}

/// What [`write_all`] wrote: the files and the folders it made, to remove them again.
#[derive(Debug, Default)]
pub struct Written {
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
}

impl Written {
    pub fn undo(self) {
        for file in self.files.iter().rev() {
            let _ = std::fs::remove_file(file);
        }
        for dir in self.dirs.iter().rev() {
            let _ = std::fs::remove_dir(dir);
        }
    }
}

/// Writes new files in order, creating folders as needed. Every file must be new: when one is
/// already there nothing is written. When one write fails, the files and folders created so
/// far are removed again and the error is returned; a file that was there before is never
/// written or removed.
pub fn write_all(files: &[(PathBuf, Vec<u8>)]) -> Result<Written, Error> {
    write_with_progress(files, crate::ImportProgress::SILENT)
}

pub(crate) fn write_with_progress(
    files: &[(PathBuf, Vec<u8>)],
    progress: crate::ImportProgress<'_>,
) -> Result<Written, Error> {
    use std::io::Write;
    if let Some((file, _)) = files.iter().find(|(file, _)| file.exists()) {
        return Err(Error::AlreadyExists {
            path: file.clone(),
            detail: "already exists; the import would overwrite it",
        });
    }
    let mut written = Written::default();
    let result = (|| {
        progress.count("Writing project files", 0, files.len());
        for (i, (file, bytes)) in files.iter().enumerate() {
            if let Some(dir) = file.parent() {
                let mut missing: Vec<PathBuf> = dir
                    .ancestors()
                    .take_while(|d| !d.exists())
                    .map(Path::to_path_buf)
                    .collect();
                std::fs::create_dir_all(dir).map_err(crate::error::io("cannot create", dir))?;
                missing.reverse();
                written.dirs.extend(missing);
            }
            // `create_new`: a file that appeared since the check above is not overwritten, and
            // not counted as written, so a rollback leaves it alone.
            let mut out = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(file)
                .map_err(crate::error::io("cannot write", file))?;
            written.files.push(file.clone());
            out.write_all(bytes)
                .and_then(|()| out.sync_all())
                .map_err(crate::error::io("cannot write", file))?;
            progress.count("Writing project files", i + 1, files.len());
        }
        Ok(())
    })();
    match result {
        Ok(()) => Ok(written),
        Err(error) => {
            written.undo();
            Err(error)
        }
    }
}

/// A recording read and converted for a project, with what the project's requests use.
struct Recording {
    /// The HAR, for the store of recordings; null for curl commands, which record nothing.
    har: Value,
    converted: crate::har::Converted,
    /// The converted plan.
    plan: Value,
    /// The recorded flow.
    body: Value,
    notes: Vec<String>,
    /// The HAR file's name, which the store's recordings name as their source.
    source: String,
    /// What the flow module says it was imported from.
    origin: String,
}

/// Reads and converts a recording with request ids that differ from `used` and from every
/// recording in `store`.
fn record(
    source: Source,
    store: &Path,
    used: impl IntoIterator<Item = String>,
    new_profile: bool,
) -> Result<Recording, Error> {
    let (har, converted, source, origin) = match source {
        Source::Har { path, mut options } => {
            crate::har::check_think_variables(&options)?;
            let json =
                std::fs::read_to_string(path).map_err(crate::error::io("cannot read", path))?;
            options.used_ids.extend(used);
            options.used_ids.extend(crate::recorded::taken(store));
            let har = crate::har::root(&json)?;
            drop(json);
            let converted = crate::har::convert(&crate::har::from_root(&har)?, &options);
            let source = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let marker = &har["log"]["_breaktest"];
            let origin = if marker["source"] == "validation" {
                format!(
                    "a browser validation of flow {}",
                    marker["flowName"]
                        .as_str()
                        .or(marker["flowId"].as_str())
                        .unwrap_or("?")
                )
            } else {
                format!("the HAR recording {source}")
            };
            (har, converted, source, origin)
        }
        Source::Curl { text, dir, name } => (
            Value::Null,
            crate::curl::convert(text, dir, name)?,
            "curl".to_owned(),
            "curl commands".to_owned(),
        ),
    };
    let mut plan = converted.plan.clone();
    if new_profile {
        crate::promote_csv(&mut plan, "recorded", "/steps/0/transaction/steps");
    }
    let flows = plan["flows"]
        .as_object()
        .ok_or("the converted recording has no flow")?;
    let (_, body) = flows
        .iter()
        .next()
        .ok_or("the converted recording has no flow")?;
    let body = body.clone();
    let notes = converted.notes.clone();
    Ok(Recording {
        har,
        converted,
        plan,
        body,
        notes,
        source,
        origin,
    })
}

impl Recording {
    /// Requests to the recorded base URL keep a path when the project goes to the same place;
    /// otherwise they keep the recorded address. A request whose redirects the project's
    /// default profile treats otherwise says its own.
    fn adapt(&mut self, project_base: Option<String>, project_redirects: bool) {
        let recorded_base = default_profile(&self.plan)
            .and_then(|p| p["http"]["baseUrl"].as_str())
            .unwrap_or_default()
            .to_owned();
        let same_base = project_base
            .is_some_and(|b| b.trim_end_matches('/') == recorded_base.trim_end_matches('/'));
        let recorded_redirects = follows_redirects(&self.plan);
        each_request(&mut self.body, &mut |request| {
            if !same_base && !recorded_base.is_empty() && request.contains_key("path") {
                let entries = std::mem::take(request);
                for (key, value) in entries {
                    match (key.as_str(), value) {
                        ("path", Value::String(p)) => {
                            request.insert(
                                "url".into(),
                                Value::String(format!(
                                    "{}{p}",
                                    recorded_base.trim_end_matches('/')
                                )),
                            );
                        }
                        (_, value) => {
                            request.insert(key, value);
                        }
                    }
                }
            }
            if recorded_redirects != project_redirects {
                request.insert("followRedirects".into(), Value::Bool(recorded_redirects));
            }
        });
        if !same_base && !recorded_base.is_empty() {
            self.notes.push(format!("the project's base URL is not {recorded_base}, so the recorded requests keep their full address; change them to paths to use the project's profiles"));
        }
    }

    /// Upload files go to files/<flow>/ so they cannot overwrite another recording's.
    fn uploads(
        &mut self,
        root: &Path,
        flow: &str,
        writes: &mut Vec<(PathBuf, Vec<u8>)>,
    ) -> Result<(), Error> {
        let mut moved = Vec::new();
        for (relative, bytes) in &self.converted.files {
            let name = relative.strip_prefix("files/").unwrap_or(relative);
            let target = format!("files/{flow}/{name}");
            let full = root.join(&target);
            if full.exists() {
                return Err(Error::AlreadyExists {
                    path: full,
                    detail: "already exists; the import would overwrite it. Choose another flow id or remove the file",
                });
            }
            writes.push((full, bytes.clone()));
            moved.push((relative.clone(), target));
        }
        move_files(&mut self.body, &moved);
        Ok(())
    }

    /// What was recorded, by request id: the ids are new to the project and its store, and
    /// `write_all` refuses to replace a file, so no recording is replaced.
    fn recordings(&self, store: &Path, writes: &mut Vec<(PathBuf, Vec<u8>)>) -> Result<(), Error> {
        for (name, bytes) in crate::recorded::files(&crate::recorded::from_har(
            &self.har,
            &self.converted.recorded,
            &self.source,
        ))? {
            writes.push((store.join(name), bytes));
        }
        Ok(())
    }
}

/// Converts a HAR recording and adds it to the TypeScript project whose configuration
/// (`breaktest.config.ts`) is `manifest` as the flow `flow`.
pub fn import(
    path: &Path,
    manifest: &Path,
    flow: &str,
    options: crate::har::Options,
) -> Result<ProjectImported, Error> {
    add(Source::Har { path, options }, manifest, flow)
}

/// Converts a recording and adds it to the TypeScript project whose configuration
/// (`breaktest.config.ts`) is `manifest` as the flow `flow`.
pub fn add(source: Source, manifest: &Path, flow: &str) -> Result<ProjectImported, Error> {
    add_with_traces(source, manifest, flow, crate::Traceparent::default)
}

pub fn add_with_traces(
    source: Source,
    manifest: &Path,
    flow: &str,
    ask: crate::TracePrompt,
) -> Result<ProjectImported, Error> {
    let flow = flow_id(flow)?;
    if !bt_plan::typescript::is_typescript(manifest) {
        return Err(Error::NotAProject {
            path: manifest.to_owned(),
        });
    }
    let mut imported = typescript::import(source, manifest, &flow, false, ask)?;
    editor_support(manifest, &mut imported);
    Ok(imported)
}

/// Converts a recording into a new TypeScript project in `folder` (made when it does not exist)
/// with the flow `flow`: `breaktest.config.ts` with the recording's name and profile and a test
/// that runs the flow, laid out as [`add`] adds a flow. Returns the flow module; the
/// configuration is `folder/breaktest.config.ts`. A folder that already has a project is
/// refused: add the recording to it instead.
pub fn create(source: Source, folder: &Path, flow: &str) -> Result<ProjectImported, Error> {
    create_with_traces(source, folder, flow, crate::Traceparent::default)
}

pub fn create_with_traces(
    source: Source,
    folder: &Path,
    flow: &str,
    ask: crate::TracePrompt,
) -> Result<ProjectImported, Error> {
    let flow = flow_id(flow)?;
    let manifest = folder.join(bt_plan::typescript::MANIFEST);
    if manifest.exists() {
        return Err(Error::AlreadyAProject {
            path: folder.to_owned(),
        });
    }
    let mut imported = typescript::import(source, &manifest, &flow, true, ask)?;
    editor_support(&manifest, &mut imported);
    Ok(imported)
}

/// The folder of a new project given as `out`: the folder, or its `breaktest.config.ts`. A plan
/// file's name (`shop.ts`, `plan.yaml`) is refused: an import makes a project folder.
pub fn project_folder(out: &Path) -> Result<PathBuf, Error> {
    if out
        .file_name()
        .is_some_and(|n| n == bt_plan::typescript::MANIFEST)
    {
        return Ok(out.parent().unwrap_or(Path::new(".")).to_path_buf());
    }
    let file = out.extension().is_some_and(|x| {
        [
            "ts", "mts", "js", "mjs", "json", "yaml", "yml", "har", "jmx",
        ]
        .contains(&x.to_string_lossy().as_ref())
    });
    if out.is_file() || (file && !out.is_dir()) {
        return Err(format!(
            "an import makes a project: give its folder or its {}, not {}",
            bt_plan::typescript::MANIFEST,
            out.display()
        )
        .into());
    }
    Ok(out.to_path_buf())
}

fn flow_id(flow: &str) -> Result<String, Error> {
    let flow = flow.trim().to_owned();
    if valid_id(&flow) {
        Ok(flow)
    } else {
        Err(Error::InvalidFlowId { id: flow })
    }
}

/// A flow id made of a name (a HAR file's stem, a project's name): `My Shop` is `my-shop`;
/// `recorded` when nothing is left.
pub fn flow_id_from(name: &str) -> String {
    let id: String = name
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    Some(id.trim_matches('-').to_owned())
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| "recorded".into())
}

fn editor_support(manifest: &Path, imported: &mut ProjectImported) {
    if let Err(error) = bt_plan::editor_support::enable_for_plan(manifest) {
        imported.notes.push(format!("Editor support: {error}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The import as Studio's command calls it.
    fn har_import_project(
        path: String,
        manifest: String,
        flow: String,
        options: crate::har::Options,
    ) -> Result<ProjectImported, String> {
        import(Path::new(&path), Path::new(&manifest), &flow, options).map_err(|e| e.to_string())
    }

    fn recording(base: &str) -> String {
        let entry = |second: u32, url: &str| {
            json!({
                "startedDateTime": format!("2026-11-10T10:00:{second:02}.000Z"), "time": 50.0, "serverIPAddress": "10.0.0.1",
                "request": {"method": "GET", "url": url, "headers": [{"name": "Accept", "value": "application/json"}, {"name": "X-Shop", "value": "1"}, {"name": "Sec-Fetch-Mode", "value": "cors"}]},
                "response": {"status": 200, "headers": [{"name": "Content-Type", "value": "application/json"}], "content": {"mimeType": "application/json", "text": format!("{{\"at\":{second}}}")}},
            })
        };
        json!({"log": {"entries": [entry(0, &format!("{base}/api/home")), entry(1, &format!("{base}/api/products?page=1"))]}}).to_string()
    }

    #[test]
    fn a_failed_write_removes_what_was_written() {
        let dir =
            std::env::temp_dir().join(format!("bt-import-har-rollback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("blocker"), "a file, not a folder").unwrap();
        let files = vec![
            (dir.join("files/shop/a.bin"), b"a".to_vec()),
            (dir.join("shared/headers/h.ts"), b"h".to_vec()),
            (dir.join("blocker/flow.ts"), b"f".to_vec()),
        ];
        let error = write_all(&files).unwrap_err();
        assert!(matches!(error, Error::Io { .. }), "{error}");
        assert!(error.to_string().contains("blocker"), "{error}");
        assert!(
            !dir.join("files").exists() && !dir.join("shared").exists(),
            "folders it made are gone"
        );
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            1,
            "only the blocker is left"
        );
        write_all(&files[..2]).unwrap();
        assert!(
            dir.join("files/shop/a.bin").is_file() && dir.join("shared/headers/h.ts").is_file()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_typescript_config_without_define_project_gets_the_flow() {
        // The import is what makes it a flow of the project: no test is needed.
        let dir =
            std::env::temp_dir().join(format!("bt-import-har-ts-project-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("breaktest.config.ts");
        std::fs::write(&config, "export default {};\n").unwrap();
        let har = dir.join("shop.har");
        std::fs::write(&har, recording("http://localhost")).unwrap();
        let imported = har_import_project(
            har.to_string_lossy().into(),
            config.to_string_lossy().into(),
            "recorded".into(),
            Default::default(),
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(&config).unwrap(),
            "import { recorded } from \"./flows/recorded\";\nexport default {};\n"
        );
        assert!(
            imported
                .notes
                .iter()
                .any(|n| n.contains("added as flow `recorded`")
                    && n.contains("add it to a test to run it under load")),
            "{:?}",
            imported.notes
        );
        assert!(dir.join("flows/recorded.ts").is_file() && dir.join("recorded").is_dir());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_folder_without_a_typescript_project_is_refused_and_left_alone() {
        let dir =
            std::env::temp_dir().join(format!("bt-import-har-yaml-project-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = dir.join("breaktest.yaml");
        std::fs::write(&manifest, "version: 3\nname: Old\nflows: {}\n").unwrap();
        let har = dir.join("shop.har");
        std::fs::write(&har, recording("http://localhost")).unwrap();
        let error = har_import_project(
            har.to_string_lossy().into(),
            manifest.to_string_lossy().into(),
            "recorded".into(),
            Default::default(),
        )
        .unwrap_err();
        assert!(error.contains("is not the breaktest.config.ts"), "{error}");
        let error = har_import_project(
            har.to_string_lossy().into(),
            dir.join("plan.json").to_string_lossy().into(),
            "recorded".into(),
            Default::default(),
        )
        .unwrap_err();
        assert!(error.contains("is not the breaktest.config.ts"), "{error}");
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["breaktest.yaml", "shop.har"], "nothing was written");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_write_never_touches_a_file_that_was_there() {
        let dir =
            std::env::temp_dir().join(format!("bt-import-har-existing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("recorded")).unwrap();
        std::fs::write(dir.join("recorded/ka1.json"), "mine").unwrap();
        let files = vec![
            (dir.join("flows/new.ts"), b"f".to_vec()),
            (dir.join("recorded/ka1.json"), b"theirs".to_vec()),
        ];
        let error = write_all(&files).unwrap_err();
        assert!(matches!(error, Error::AlreadyExists { .. }), "{error}");
        assert!(error.to_string().contains("already exists"), "{error}");
        assert_eq!(
            std::fs::read_to_string(dir.join("recorded/ka1.json")).unwrap(),
            "mine",
            "neither replaced nor removed"
        );
        assert!(!dir.join("flows").exists(), "nothing was written");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
