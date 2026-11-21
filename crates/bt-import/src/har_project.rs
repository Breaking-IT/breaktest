//! A HAR recording added to an open TypeScript project: the flow becomes the module
//! `flows/<id>.ts` (its header sets and shared functions are its own, so no name can clash);
//! `breaktest.config.ts` imports it and runs it in a new test named after it, so it is part of
//! the plan and Validate runs it. Upload files go to `files/<id>/`, and what was recorded for
//! each request goes to `recorded/`, by the request's `id`. See [`typescript`].
//! The import works on the converted plan as data, so it follows whatever the recorder makes.

use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

mod typescript;
pub use typescript::jmx::import_typescript_into;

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
pub fn write_all(files: &[(PathBuf, Vec<u8>)]) -> Result<Written, String> {
    use std::io::Write;
    if let Some((file, _)) = files.iter().find(|(file, _)| file.exists()) {
        return Err(format!(
            "{} already exists; the import would overwrite it",
            file.display()
        ));
    }
    let mut written = Written::default();
    let result = (|| {
        for (file, bytes) in files {
            if let Some(dir) = file.parent() {
                let mut missing: Vec<PathBuf> = dir
                    .ancestors()
                    .take_while(|d| !d.exists())
                    .map(Path::to_path_buf)
                    .collect();
                std::fs::create_dir_all(dir)
                    .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
                missing.reverse();
                written.dirs.extend(missing);
            }
            // `create_new`: a file that appeared since the check above is not overwritten, and
            // not counted as written, so a rollback leaves it alone.
            let mut out = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(file)
                .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
            written.files.push(file.clone());
            out.write_all(bytes)
                .and_then(|()| out.sync_all())
                .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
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

/// A HAR recording read and converted for a project, with what the project's requests use.
struct Recording {
    har: Value,
    converted: bt_recorder::har::Converted,
    /// The converted plan.
    plan: Value,
    /// The recorded flow.
    body: Value,
    notes: Vec<String>,
    /// The HAR file's name.
    source: String,
}

/// Reads and converts a HAR recording with request ids that differ from `used` and from every
/// recording in `store`.
fn record(
    path: &Path,
    store: &Path,
    used: impl IntoIterator<Item = String>,
    mut options: bt_recorder::har::Options,
) -> Result<Recording, String> {
    bt_recorder::har::check_think_variables(&options)?;
    let json = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    options.used_ids.extend(used);
    options.used_ids.extend(bt_recorder::recorded::taken(store));
    let har = bt_recorder::har::root(&json)?;
    drop(json);
    let converted = bt_recorder::har::convert(&bt_recorder::har::from_root(&har)?, &options);
    let plan = converted.plan.clone();
    let flows = plan["flows"]
        .as_object()
        .ok_or("the converted recording has no flow")?;
    let (_, body) = flows
        .iter()
        .next()
        .ok_or("the converted recording has no flow")?;
    let body = body.clone();
    let notes = converted.notes.clone();
    let source = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(Recording {
        har,
        converted,
        plan,
        body,
        notes,
        source,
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
    ) -> Result<(), String> {
        let mut moved = Vec::new();
        for (relative, bytes) in &self.converted.files {
            let name = relative.strip_prefix("files/").unwrap_or(relative);
            let target = format!("files/{flow}/{name}");
            let full = root.join(&target);
            if full.exists() {
                return Err(format!(
                    "{} already exists; the import would overwrite it. Choose another flow id or remove the file",
                    full.display()
                ));
            }
            writes.push((full, bytes.clone()));
            moved.push((relative.clone(), target));
        }
        move_files(&mut self.body, &moved);
        Ok(())
    }

    /// What was recorded, by request id: the ids are new to the project and its store, and
    /// `write_all` refuses to replace a file, so no recording is replaced.
    fn recordings(&self, store: &Path, writes: &mut Vec<(PathBuf, Vec<u8>)>) -> Result<(), String> {
        for (name, bytes) in bt_recorder::recorded::files(&bt_recorder::recorded::from_har(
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
    options: bt_recorder::har::Options,
) -> Result<ProjectImported, String> {
    let flow = flow.trim().to_owned();
    if !valid_id(&flow) {
        return Err(format!(
            "`{flow}` cannot be a flow id: use letters, digits, - and _"
        ));
    }
    if bt_plan::typescript::is_typescript(manifest) {
        let mut imported = typescript::import(path, manifest, &flow, options)?;
        if let Err(error) = bt_plan::editor_support::enable_for_plan(manifest) {
            imported.notes.push(format!("Editor support: {error}"));
        }
        return Ok(imported);
    }
    Err(format!(
        "{} is not the {} of a TypeScript project",
        manifest.display(),
        bt_plan::typescript::MANIFEST
    ))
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
        options: bt_recorder::har::Options,
    ) -> Result<ProjectImported, String> {
        import(Path::new(&path), Path::new(&manifest), &flow, options)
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
        assert!(error.contains("blocker"), "{error}");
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
    fn a_typescript_config_without_define_project_gets_the_flow_and_a_note() {
        // Formerly refused; now the flow is added, and what cannot be changed safely is a note.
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
                .any(|n| n.contains("not `defineProject({...})`")
                    && n.contains(
                        "recorded: { duration: \"1m\", flows: [{ flow: recorded, loops: 1 }] }"
                    )),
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
        assert!(error.contains("already exists"), "{error}");
        assert_eq!(
            std::fs::read_to_string(dir.join("recorded/ka1.json")).unwrap(),
            "mine",
            "neither replaced nor removed"
        );
        assert!(!dir.join("flows").exists(), "nothing was written");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
