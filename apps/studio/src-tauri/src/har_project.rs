//! A HAR recording added to an open project: its flow becomes `flows/<id>.yaml`, its shared
//! header sets become `shared/headers/<id>-….yaml` (renamed so they cannot clash), and upload
//! files go to `files/<id>/`, and what was recorded for each request goes to `recorded/`, by the
//! request's `rec` id. The project's files (breaktest.yaml with its tests and profiles,
//! the other flows and header sets) are left as they are, comments and all; only when the
//! manifest's `include` does not cover a new file's folder is that folder added to the list.
//! The import works on the converted plan as data, so it follows whatever the recorder writes.

use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

#[derive(Debug, serde::Serialize)]
pub struct ProjectImported {
    /// The new flow file.
    pub path: String,
    pub flow: String,
    pub requests: usize,
    pub transactions: usize,
    pub notes: Vec<String>,
}

fn parse(text: &str, what: &str) -> Result<Value, String> {
    bt_plan::source::Source::parse(text).map(|s| s.value).map_err(|e| format!("{what} line {}: {}", e.line, e.message))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') && !id.starts_with('-')
}

/// The default profile of a plan: the one with `default: true`, or the only one.
fn default_profile(plan: &Value) -> Option<&Value> {
    let profiles = plan["profiles"].as_object()?;
    profiles.values().find(|p| p["default"] == Value::Bool(true)).or_else(|| (profiles.len() == 1).then(|| profiles.values().next()).flatten())
}

/// The base URL a project's requests go to: the default profile's `http.baseUrl`, with a
/// `${name}` taken from that profile's variables.
fn project_base(manifest: &Value) -> Option<String> {
    let profile = default_profile(manifest)?;
    let base = profile["http"]["baseUrl"].as_str()?;
    let Some(name) = base.strip_prefix("${").and_then(|b| b.strip_suffix('}')) else { return Some(base.to_owned()) };
    profile["variables"][name].as_str().map(str::to_owned)
}

/// Whether the default profile follows redirects (`http.followRedirects`, default false).
fn follows_redirects(plan: &Value) -> bool {
    default_profile(plan).and_then(|p| p["http"]["followRedirects"].as_bool()).unwrap_or(false)
}

/// The ids of the files in a folder with a YAML extension.
fn yaml_ids(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir).into_iter().flatten().flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "yaml" || x == "yml"))
        .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .collect()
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

/// Writes new files in order, creating folders as needed. Every file must be new: when one is
/// already there nothing is written. When one write fails, the files and folders created so
/// far are removed again and the error is returned; a file that was there before is never
/// written or removed.
fn write_all(files: &[(PathBuf, Vec<u8>)]) -> Result<(), String> {
    use std::io::Write;
    if let Some((file, _)) = files.iter().find(|(file, _)| file.exists()) {
        return Err(format!("{} already exists; the import would overwrite it", file.display()));
    }
    let mut written: Vec<&Path> = Vec::new();
    let mut made: Vec<PathBuf> = Vec::new();
    let result = (|| {
        for (file, bytes) in files {
            if let Some(dir) = file.parent() {
                let mut missing: Vec<PathBuf> = dir.ancestors().take_while(|d| !d.exists()).map(Path::to_path_buf).collect();
                std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
                missing.reverse();
                made.extend(missing);
            }
            // `create_new`: a file that appeared since the check above is not overwritten, and
            // not counted as written, so a rollback leaves it alone.
            let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(file).map_err(|e| format!("cannot write {}: {e}", file.display()))?;
            written.push(file);
            out.write_all(bytes).and_then(|()| out.sync_all()).map_err(|e| format!("cannot write {}: {e}", file.display()))?;
        }
        Ok(())
    })();
    if result.is_err() {
        for file in written.iter().rev() {
            let _ = std::fs::remove_file(file);
        }
        for dir in made.iter().rev() {
            let _ = std::fs::remove_dir(dir);
        }
    }
    result
}

/// Converts a HAR recording and adds it to the project whose manifest is `manifest` as the flow
/// `flow`.
#[tauri::command]
pub fn har_import_project(path: String, manifest: String, flow: String, mut options: bt_recorder::har::Options) -> Result<ProjectImported, String> {
    let flow = flow.trim().to_owned();
    if !valid_id(&flow) {
        return Err(format!("`{flow}` cannot be a flow id: use letters, digits, - and _"));
    }
    let manifest_path = Path::new(&manifest);
    if bt_plan::typescript::is_typescript(manifest_path) {
        return Err("Adding a recording as a flow to a TypeScript project is not supported yet. Import it into a new .ts file and copy the flow into the project.".into());
    }
    if !bt_plan::load::is_manifest(manifest_path) {
        return Err(format!("{manifest} is not the {} of a project folder", bt_plan::load::MANIFEST));
    }
    let root = manifest_path.parent().ok_or("the project has no folder")?;
    let flow_file = root.join("flows").join(format!("{flow}.yaml"));
    let manifest_text = std::fs::read_to_string(manifest_path).map_err(|e| format!("cannot read {manifest}: {e}"))?;
    let project = parse(&manifest_text, "breaktest.yaml")?;
    if project["flows"].get(&flow).is_some() || yaml_ids(&root.join("flows")).contains(&flow) {
        return Err(format!("the project already has a flow `{flow}`; choose another id"));
    }

    bt_recorder::har::check_think_variables(&options)?;
    let json = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
    // New `rec` ids must differ from the ones the project's requests already carry, and from
    // every recording in the store: a flow that does not load (or unsaved editor text) can
    // still name one.
    let store = bt_recorder::recorded::dir_for(manifest_path);
    options.used_ids.extend(bt_plan::load::load(manifest_path).rec_ids());
    options.used_ids.extend(bt_recorder::recorded::taken(&store));
    let har = bt_recorder::har::root(&json)?;
    drop(json);
    let converted = bt_recorder::har::convert(&bt_recorder::har::from_root(&har)?, &options);
    let plan = parse(&converted.yaml, "the converted recording")?;
    let mut notes = converted.notes.clone();

    // Shared header sets, renamed so they cannot clash with the project's, in the manifest's
    // `shared.headers` or in `shared/headers/`.
    let headers_dir = root.join("shared").join("headers");
    let mut taken: Vec<String> = project["shared"]["headers"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
    taken.extend(yaml_ids(&headers_dir));
    let mut renamed: Vec<(String, String)> = Vec::new();
    let mut sets: Vec<(String, Value)> = Vec::new();
    for (name, headers) in plan["shared"]["headers"].as_object().into_iter().flatten() {
        let mut new = format!("{flow}-{name}");
        let mut n = 2;
        while taken.contains(&new) {
            new = format!("{flow}-{name}-{n}");
            n += 1;
        }
        taken.push(new.clone());
        sets.push((new.clone(), headers.clone()));
        renamed.push((name.clone(), new));
    }

    let flows = plan["flows"].as_object().ok_or("the converted recording has no flow")?;
    let (_, recorded) = flows.iter().next().ok_or("the converted recording has no flow")?;
    let mut body = recorded.clone();

    // Requests to the recorded base URL keep a path when the project goes to the same place;
    // otherwise they keep the recorded address.
    let recorded_base = default_profile(&plan).and_then(|p| p["http"]["baseUrl"].as_str()).unwrap_or_default().to_owned();
    let same_base = project_base(&project).is_some_and(|b| b.trim_end_matches('/') == recorded_base.trim_end_matches('/'));
    let recorded_redirects = follows_redirects(&plan);
    let project_redirects = follows_redirects(&project);
    each_request(&mut body, &mut |request| {
        if let Some(Value::Array(used)) = request.get_mut("useHeaders") {
            for name in used.iter_mut() {
                if let Some((_, new)) = renamed.iter().find(|(old, _)| Value::String(old.clone()) == *name) {
                    *name = Value::String(new.clone());
                }
            }
        }
        if !same_base && !recorded_base.is_empty() && request.contains_key("path") {
            let entries = std::mem::take(request);
            for (key, value) in entries {
                match (key.as_str(), value) {
                    ("path", Value::String(p)) => {
                        request.insert("url".into(), Value::String(format!("{}{p}", recorded_base.trim_end_matches('/'))));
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
        notes.push(format!("the project's base URL is not {recorded_base}, so the recorded requests keep their full address; change them to paths to use the project's profiles"));
    }

    // Upload files go to files/<flow>/ so they cannot overwrite another recording's. Everything
    // that can fail is checked before the first write, and the flow file is written last.
    let mut moved = Vec::new();
    let mut writes: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    for (relative, bytes) in &converted.files {
        let name = relative.strip_prefix("files/").unwrap_or(relative);
        let target = format!("files/{flow}/{name}");
        let full = root.join(&target);
        if full.exists() {
            return Err(format!("{} already exists; the import would overwrite it. Choose another flow id or remove the file", full.display()));
        }
        writes.push((full, bytes.clone()));
        moved.push((relative.clone(), target));
    }
    move_files(&mut body, &moved);

    let source = Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    for (id, headers) in &sets {
        let file = headers_dir.join(format!("{id}.yaml"));
        let text = format!("# Headers from the HAR recording {source}: requests add them with `useHeaders: [{id}]`.\n{}", bt_plan::write::yaml(headers));
        writes.push((file, text.into_bytes()));
    }
    if !sets.is_empty() {
        let list: Vec<String> = sets.iter().map(|(id, _)| format!("`{id}`")).collect();
        notes.push(format!("header sets {} added in shared/headers/", list.join(", ")));
    }
    // What was recorded, by `rec` id: the ids are new to the project and its store, and
    // `write_all` refuses to replace a file, so no recording is replaced.
    for (name, bytes) in bt_recorder::recorded::files(&bt_recorder::recorded::from_har(&har, &converted.recorded, &source))? {
        writes.push((store.join(name), bytes));
    }
    let text = format!("# Imported from the HAR recording {source}.\n{}", bt_plan::write::yaml(&body));
    writes.push((flow_file.clone(), text.into_bytes()));
    // The manifest reads only what it includes: the new files go into its list (their folder,
    // unless the list names single files or patterns in it).
    let mut included = manifest_text.clone();
    for file in std::iter::once(format!("flows/{flow}.yaml")).chain(sets.iter().map(|(id, _)| format!("shared/headers/{id}.yaml"))) {
        if let Some(entry) = bt_plan::include::entry_for(&bt_plan::include::entries(&included), &file) {
            included = bt_plan::include::add(&included, &entry)?;
            notes.push(format!("`{entry}` added to `include` in {}", bt_plan::load::MANIFEST));
        }
    }
    // Think time variables: into the default profile, text-preserving. A variable the profile
    // has keeps its value. A layout that cannot be edited safely leaves the manifest alone.
    let mut variables_added = false;
    if !converted.variables.is_empty() {
        match bt_plan::profile_variables::add(&included, &converted.variables) {
            Ok(done) => {
                for (name, value) in &done.kept {
                    notes.push(format!("the profile `{}` already defines `{name}` ({value}); it was kept, so the recorded think time is not used for it", done.profile));
                }
                if !done.added.is_empty() {
                    let list: Vec<String> = done.added.iter().map(|name| format!("`{name}`")).collect();
                    notes.push(format!("think time variables {} added to the variables of profile `{}`{}", list.join(", "), done.profile, if done.profiles > 1 { "; the project's other profiles do not define them, add them there to run with those" } else { "" }));
                    variables_added = true;
                }
                included = done.text;
            }
            Err(error) => notes.push(format!("the flow uses think time variables, but {manifest} was not changed for them: {error}")),
        }
    }
    write_all(&writes)?;
    if included != manifest_text {
        // Written last: when it fails the project is as it was, the new files are just not read.
        let missing = if variables_added { " and define the think time variables in the default profile" } else { "" };
        std::fs::write(manifest_path, &included).map_err(|e| format!("the files were added, but {manifest} could not be changed to include them ({e}); add `flows/` and `shared/headers/` to its `include` list{missing}"))?;
    }
    notes.push(format!("added as flow `{flow}` (flows/{flow}.yaml); Validate runs it once, and a test's flows can name it to run it under load"));
    Ok(ProjectImported { path: flow_file.to_string_lossy().into_owned(), flow, requests: converted.requests, transactions: converted.transactions, notes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn recording(base: &str) -> String {
        let entry = |second: u32, url: &str| json!({
            "startedDateTime": format!("2026-11-10T10:00:{second:02}.000Z"), "time": 50.0, "serverIPAddress": "10.0.0.1",
            "request": {"method": "GET", "url": url, "headers": [{"name": "Accept", "value": "application/json"}, {"name": "X-Shop", "value": "1"}, {"name": "Sec-Fetch-Mode", "value": "cors"}]},
            "response": {"status": 200, "headers": [{"name": "Content-Type", "value": "application/json"}], "content": {"mimeType": "application/json", "text": format!("{{\"at\":{second}}}")}},
        });
        json!({"log": {"entries": [entry(0, &format!("{base}/api/home")), entry(1, &format!("{base}/api/products?page=1"))]}}).to_string()
    }

    fn project(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("bt-studio-har-project-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let shop = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../examples/shop");
        copy(&shop, &dir);
        dir
    }

    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap().flatten() {
            let target = to.join(entry.file_name());
            if entry.path().is_dir() { copy(&entry.path(), &target) } else { std::fs::copy(entry.path(), target).unwrap(); }
        }
    }

    fn errors(manifest: &Path) -> Vec<String> {
        bt_plan::check(manifest).diagnostics.iter().filter(|d| d.severity == bt_plan::Severity::Error).map(|d| format!("{d}")).collect()
    }

    #[test]
    fn a_failed_write_removes_what_was_written() {
        let dir = std::env::temp_dir().join(format!("bt-studio-har-rollback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("blocker"), "a file, not a folder").unwrap();
        let files = vec![
            (dir.join("files/shop/a.bin"), b"a".to_vec()),
            (dir.join("shared/headers/h.yaml"), b"h".to_vec()),
            (dir.join("blocker/flow.yaml"), b"f".to_vec()),
        ];
        let error = write_all(&files).unwrap_err();
        assert!(error.contains("blocker"), "{error}");
        assert!(!dir.join("files").exists() && !dir.join("shared").exists(), "folders it made are gone");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "only the blocker is left");
        write_all(&files[..2]).unwrap();
        assert!(dir.join("files/shop/a.bin").is_file() && dir.join("shared/headers/h.yaml").is_file());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_recording_becomes_a_new_flow_of_the_project() {
        let dir = project("add");
        let har = dir.join("shop.har");
        std::fs::write(&har, recording("https://shop.recorded.example")).unwrap();
        let manifest = dir.join("breaktest.yaml");
        let before = std::fs::read_to_string(&manifest).unwrap();
        let api_before = std::fs::read_to_string(dir.join("shared/headers/api.yaml")).unwrap();
        let options = bt_recorder::har::Options { include_sec_fetch: false, ..Default::default() };
        let imported = har_import_project(har.to_string_lossy().into(), manifest.to_string_lossy().into(), "recorded-shop".into(), options.clone()).unwrap();
        assert_eq!(Path::new(&imported.path), dir.join("flows/recorded-shop.yaml"));
        assert_eq!(imported.requests, 2);
        let flow = std::fs::read_to_string(&imported.path).unwrap();
        // The project's base URL differs: the requests keep their address.
        assert!(flow.contains("url: https://shop.recorded.example/api/home"), "{flow}");
        assert!(!flow.contains("path:"), "{flow}");
        assert!(flow.contains("rec: "), "{flow}");
        assert!(!flow.contains("followRedirects"), "{flow}");
        assert!(!flow.to_ascii_lowercase().contains("sec-fetch"), "{flow}");
        assert!(flow.contains("useHeaders: [recorded-shop-recorded-common]"), "{flow}");
        let set = std::fs::read_to_string(dir.join("shared/headers/recorded-shop-recorded-common.yaml")).unwrap();
        assert!(set.starts_with("# ") && set.contains("\nAccept: application/json\n"), "{set}");
        // The project's own files are left as they were, comments and all: the manifest
        // includes both folders already.
        assert_eq!(std::fs::read_to_string(&manifest).unwrap(), before);
        assert_eq!(std::fs::read_to_string(dir.join("shared/headers/api.yaml")).unwrap(), api_before);
        assert_eq!(errors(&manifest), Vec::<String>::new());
        let plan = bt_plan::check(&manifest).plan.unwrap();
        assert!(plan.flows.contains_key("recorded-shop"));
        assert!(plan.shared.headers.contains_key("recorded-shop-recorded-common"));
        // What was recorded is in the project's store, one recording per request of the flow.
        let store = dir.join("recorded");
        let loaded = bt_plan::load::load(&manifest);
        let status = bt_recorder::recorded::status(&store, &loaded.rec_uses());
        assert_eq!(status.stored.len(), 2);
        assert!(status.orphaned.is_empty() && status.missing.is_empty() && status.shared.is_empty(), "{status:?}");
        let first = bt_recorder::recorded::load(&store, &status.stored[0].0).unwrap();
        assert_eq!(first.source, "shop.har");
        assert!(first.request.url.starts_with("https://shop.recorded.example/api/"), "{}", first.request.url);
        assert!(first.response.body.unwrap().text.unwrap().starts_with("{\"at\":"));
        // A second import of the same recording gets ids of its own: nothing is overwritten.
        let again = har_import_project(har.to_string_lossy().into(), manifest.to_string_lossy().into(), "recorded-again".into(), options.clone()).unwrap();
        assert_eq!(again.requests, 2);
        let status = bt_recorder::recorded::status(&store, &bt_plan::load::load(&manifest).rec_uses());
        assert_eq!(status.stored.len(), 4);
        assert!(status.orphaned.is_empty() && status.missing.is_empty() && status.shared.is_empty(), "{status:?}");
        // The id is taken now.
        assert!(har_import_project(har.to_string_lossy().into(), manifest.to_string_lossy().into(), "recorded-shop".into(), options.clone()).is_err());
        assert!(har_import_project(har.to_string_lossy().into(), manifest.to_string_lossy().into(), "bad id".into(), options.clone()).is_err());
        // Only a project folder's manifest takes a new flow file.
        let single = dir.join("single.yaml");
        std::fs::write(&single, &before).unwrap();
        assert!(har_import_project(har.to_string_lossy().into(), single.to_string_lossy().into(), "other".into(), options).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn folders_the_manifest_does_not_include_are_added_to_it() {
        let dir = project("include");
        let har = dir.join("shop.har");
        std::fs::write(&har, recording("https://shop.recorded.example")).unwrap();
        let manifest = dir.join("breaktest.yaml");
        // A manifest with comments that includes its flows one by one, and no header sets.
        let before = std::fs::read_to_string(&manifest).unwrap().replace("include: [flows/, shared/headers/, shared/transactions/]", "include: [flows/browse.yaml, flows/checkout.yaml, shared/headers/api.yaml, shared/headers/json.yaml, shared/transactions/]  # by hand");
        assert!(before.contains("# by hand"));
        std::fs::write(&manifest, &before).unwrap();
        // A flow left out on purpose stays out.
        std::fs::write(dir.join("flows/old.yaml"), "steps: [{request: {name: Old, path: /old}}]\n").unwrap();
        assert_eq!(errors(&manifest), Vec::<String>::new());
        let imported = har_import_project(har.to_string_lossy().into(), manifest.to_string_lossy().into(), "recorded".into(), bt_recorder::har::Options::default()).unwrap();
        let after = std::fs::read_to_string(&manifest).unwrap();
        // The list names single files, so the new files are named too.
        assert_eq!(after, before.replace("shared/transactions/]  # by hand", "shared/transactions/, flows/recorded.yaml, shared/headers/recorded-recorded-common.yaml]  # by hand"), "only the list changed");
        assert!(imported.notes.iter().any(|note| note.contains("`flows/recorded.yaml` added to `include`")), "{:?}", imported.notes);
        assert!(imported.notes.iter().any(|note| note.contains("`shared/headers/recorded-recorded-common.yaml` added to `include`")), "{:?}", imported.notes);
        let checked = bt_plan::check(&manifest);
        let not_included: Vec<String> = checked.diagnostics.iter().filter(|d| d.code == "not-included").map(|d| d.message.clone()).collect();
        assert!(not_included.len() == 1 && not_included[0].contains("flows/old.yaml"), "{not_included:?}");
        let plan = checked.plan.unwrap();
        assert!(plan.flows.contains_key("recorded") && plan.shared.headers.contains_key("recorded-recorded-common"));
        assert!(!plan.flows.contains_key("old"));
        // A second import names its files too.
        har_import_project(har.to_string_lossy().into(), manifest.to_string_lossy().into(), "again".into(), bt_recorder::har::Options::default()).unwrap();
        assert_eq!(std::fs::read_to_string(&manifest).unwrap(), after.replace("recorded-recorded-common.yaml]", "recorded-recorded-common.yaml, flows/again.yaml, shared/headers/again-recorded-common.yaml]"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A recording of two transactions: the second starts ten seconds after the first.
    fn two_transactions() -> String {
        recording("https://shop.recorded.example").replace("10:00:01.000Z", "10:00:11.000Z")
    }

    fn think_options(min_ms: u64, max_ms: u64) -> bt_recorder::har::Options {
        bt_recorder::har::Options { delay: bt_recorder::har::Delay::Random { min_ms, max_ms }, think_variables: Some(Default::default()), ..Default::default() }
    }

    #[test]
    fn think_time_variables_go_into_the_default_profile_and_keep_the_manifest_text() {
        let dir = project("think");
        let har = dir.join("shop.har");
        std::fs::write(&har, two_transactions()).unwrap();
        let manifest = dir.join("breaktest.yaml");
        let before = std::fs::read_to_string(&manifest).unwrap();
        let imported = har_import_project(har.to_string_lossy().into(), manifest.to_string_lossy().into(), "recorded".into(), think_options(5000, 25000)).unwrap();
        let after = std::fs::read_to_string(&manifest).unwrap();
        // Only the two new lines of the default profile (`local`) are added; comments stay.
        assert_eq!(before.lines().count() + 3, after.lines().count(), "{after}");
        assert!(after.contains("    variables:\n      thinkMin: 5s\n      thinkMax: 25s\n  acceptance:"), "{after}");
        assert!(after.starts_with(before.lines().next().unwrap()) && after.contains("# Environments: where requests go"));
        assert!(imported.notes.iter().any(|n| n.contains("`thinkMin`, `thinkMax` added") && n.contains("profile `local`") && n.contains("other profiles")), "{:?}", imported.notes);
        let flow = std::fs::read_to_string(dir.join("flows/recorded.yaml")).unwrap();
        assert!(flow.contains("min: ${thinkMin}") && flow.contains("max: ${thinkMax}"), "{flow}");
        assert_eq!(errors(&manifest), Vec::<String>::new());
        let plan = bt_plan::check(&manifest).plan.unwrap();
        assert_eq!(plan.profiles["local"].variables.len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_think_time_variable_the_profile_has_keeps_its_value() {
        let dir = project("think-kept");
        let har = dir.join("shop.har");
        std::fs::write(&har, two_transactions()).unwrap();
        let manifest = dir.join("breaktest.yaml");
        let before = std::fs::read_to_string(&manifest).unwrap().replace("    headers:\n      User-Agent: BreakTest\n  acceptance:", "    variables:\n      thinkMin: 2s   # mine\n    headers:\n      User-Agent: BreakTest\n  acceptance:");
        assert!(before.contains("# mine"));
        std::fs::write(&manifest, &before).unwrap();
        let imported = har_import_project(har.to_string_lossy().into(), manifest.to_string_lossy().into(), "recorded".into(), think_options(5000, 25000)).unwrap();
        let after = std::fs::read_to_string(&manifest).unwrap();
        assert_eq!(after, before.replace("thinkMin: 2s   # mine\n", "thinkMin: 2s   # mine\n      thinkMax: 25s\n"));
        assert!(imported.notes.iter().any(|n| n.contains("already defines `thinkMin` (2s)") && n.contains("kept")), "{:?}", imported.notes);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_manifest_that_cannot_be_edited_safely_is_left_alone_with_a_note() {
        let dir = project("think-refused");
        let har = dir.join("shop.har");
        std::fs::write(&har, two_transactions()).unwrap();
        let manifest = dir.join("breaktest.yaml");
        let before = std::fs::read_to_string(&manifest).unwrap().replace("    default: true\n    http:\n      baseUrl: http://localhost\n", "    default: true\n    variables: ~\n    http:\n      baseUrl: http://localhost\n");
        std::fs::write(&manifest, &before).unwrap();
        let imported = har_import_project(har.to_string_lossy().into(), manifest.to_string_lossy().into(), "recorded".into(), think_options(5000, 25000)).unwrap();
        assert_eq!(std::fs::read_to_string(&manifest).unwrap(), before);
        assert!(imported.notes.iter().any(|n| n.contains("was not changed") && n.contains("thinkMin: 5s, thinkMax: 25s")), "{:?}", imported.notes);
        assert!(dir.join("flows/recorded.yaml").is_file());
        // Names and ranges are checked before anything is written.
        let bad = bt_recorder::har::Options { think_variables: Some(bt_recorder::har::ThinkVariables { min: "1 bad".into(), ..Default::default() }), ..think_options(5000, 25000) };
        assert!(har_import_project(har.to_string_lossy().into(), manifest.to_string_lossy().into(), "second".into(), bad).unwrap_err().contains("1 bad"));
        assert!(!dir.join("flows/second.yaml").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_typescript_project_is_refused_with_a_message_and_left_alone() {
        let dir = std::env::temp_dir().join(format!("bt-studio-har-ts-project-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("breaktest.config.ts");
        std::fs::write(&config, "export default {};\n").unwrap();
        let har = dir.join("shop.har");
        std::fs::write(&har, recording("http://localhost")).unwrap();
        let error = har_import_project(har.to_string_lossy().into(), config.to_string_lossy().into(), "recorded".into(), Default::default()).unwrap_err();
        assert!(error.contains("TypeScript project") && error.contains("not supported"), "{error}");
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "export default {};\n");
        assert!(!dir.join("flows").exists() && !dir.join("recorded").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_write_never_touches_a_file_that_was_there() {
        let dir = std::env::temp_dir().join(format!("bt-studio-har-existing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("recorded")).unwrap();
        std::fs::write(dir.join("recorded/ka1.json"), "mine").unwrap();
        let files = vec![(dir.join("flows/new.yaml"), b"f".to_vec()), (dir.join("recorded/ka1.json"), b"theirs".to_vec())];
        let error = write_all(&files).unwrap_err();
        assert!(error.contains("already exists"), "{error}");
        assert_eq!(std::fs::read_to_string(dir.join("recorded/ka1.json")).unwrap(), "mine", "neither replaced nor removed");
        assert!(!dir.join("flows").exists(), "nothing was written");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recordings_a_flow_that_does_not_load_still_names_are_kept() {
        let dir = project("unloaded");
        let har = dir.join("shop.har");
        std::fs::write(&har, recording("https://shop.recorded.example")).unwrap();
        let manifest = dir.join("breaktest.yaml");
        let first = har_import_project(har.to_string_lossy().into(), manifest.to_string_lossy().into(), "first".into(), Default::default()).unwrap();
        let store = dir.join("recorded");
        let snapshot = || {
            let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(&store).unwrap().flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap())).collect();
            files.sort();
            files
        };
        let before = snapshot();
        assert_eq!(before.len(), 2);
        // The flow gets a YAML error: it loads empty, so the plan names none of its ids.
        let text = std::fs::read_to_string(&first.path).unwrap();
        std::fs::write(&first.path, format!("{text}\n  : [unclosed\n")).unwrap();
        let named = bt_plan::load::load(&manifest).rec_ids();
        assert!(before.iter().all(|(name, _)| !named.contains(name.trim_end_matches(".json"))), "{named:?}");
        har_import_project(har.to_string_lossy().into(), manifest.to_string_lossy().into(), "second".into(), Default::default()).unwrap();
        let after = snapshot();
        assert_eq!(after.len(), 4, "{:?}", after.iter().map(|(n, _)| n).collect::<Vec<_>>());
        for file in &before {
            assert!(after.contains(file), "{} was overwritten", file.0);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn requests_use_paths_when_the_project_goes_to_the_recorded_host() {
        // A new project, as Studio creates it, with a header set id already used inline and one
        // as a file.
        let dir = std::env::temp_dir().join(format!("bt-studio-har-project-same-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("flows")).unwrap();
        std::fs::create_dir_all(dir.join("shared/headers")).unwrap();
        std::fs::write(dir.join("flows/main.yaml"), "name: Main\nsteps:\n  - request: {path: /, useHeaders: [local-recorded-common]}\n").unwrap();
        std::fs::write(dir.join("shared/headers/local-recorded-common-2.yaml"), "# Mine\nX-Mine: \"1\"\n").unwrap();
        let manifest = dir.join("breaktest.yaml");
        let text = "version: 3\nname: New\ninclude: [flows/, shared/headers/, shared/transactions/]\n\ntests:\n  load:\n    duration: 1m\n    flows:\n      - {flow: main, loops: 1}\n\nprofiles:\n  local:\n    default: true\n    http:\n      baseUrl: ${host}\n      followRedirects: true\n    variables:\n      host: http://localhost\n\nshared:\n  headers:\n    local-recorded-common: {X-Old: \"1\"}\n";
        std::fs::write(&manifest, text).unwrap();
        let har = dir.join("local.har");
        std::fs::write(&har, recording("http://localhost")).unwrap();
        let imported = har_import_project(har.to_string_lossy().into(), manifest.to_string_lossy().into(), "local".into(), Default::default()).unwrap();
        let flow = std::fs::read_to_string(&imported.path).unwrap();
        assert!(flow.contains("path: /api/home") && !flow.contains("url:"), "{flow}");
        // The project follows redirects and the recording does not.
        assert!(flow.contains("followRedirects: false"), "{flow}");
        assert!(flow.contains("useHeaders: [local-recorded-common-3]"), "{flow}");
        assert!(dir.join("shared/headers/local-recorded-common-3.yaml").is_file());
        assert_eq!(std::fs::read_to_string(&manifest).unwrap(), text);
        assert_eq!(std::fs::read_to_string(dir.join("shared/headers/local-recorded-common-2.yaml")).unwrap(), "# Mine\nX-Mine: \"1\"\n");
        assert_eq!(errors(&manifest), Vec::<String>::new());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_project_base_url_is_that_of_its_default_profile() {
        let plan = json!({"profiles": {
            "a": {"http": {"baseUrl": "https://a.example"}},
            "b": {"default": true, "http": {"baseUrl": "${host}"}, "variables": {"host": "https://b.example"}},
        }});
        assert_eq!(project_base(&plan).as_deref(), Some("https://b.example"));
        assert_eq!(project_base(&json!({"profiles": {"only": {"http": {"baseUrl": "https://only.example"}}}})).as_deref(), Some("https://only.example"));
        // Several profiles and none is the default: there is no project base URL.
        assert_eq!(project_base(&json!({"profiles": {"a": {"http": {"baseUrl": "x"}}, "b": {}}})), None);
        assert_eq!(project_base(&json!({"version": 3})), None);
    }
}
