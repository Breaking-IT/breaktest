//! A HAR recording added to an open project: its flow becomes `flows/<id>.yaml`, its shared
//! header groups are added to the project's `headerProfiles` (renamed `<id>-…` so they cannot
//! clash), and upload files go to `files/<id>/`. The project's settings, profiles and tests are
//! left as they are; the import works on the converted plan as data, so it follows whatever the
//! recorder writes.

use serde_json::{Map, Value};
use std::path::Path;

#[derive(serde::Serialize)]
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

/// The base URL a project's requests go to: `defaults.http.baseUrl`, with a `${name}` taken
/// from the default profile (or the first).
fn project_base(manifest: &Value) -> Option<String> {
    let base = manifest["defaults"]["http"]["baseUrl"].as_str()?;
    let Some(name) = base.strip_prefix("${").and_then(|b| b.strip_suffix('}')) else { return Some(base.to_owned()) };
    let profiles = manifest["profiles"].as_object()?;
    let profile = profiles.values().find(|p| p["default"] == Value::Bool(true)).or_else(|| profiles.values().next())?;
    profile["variables"][name].as_str().map(str::to_owned)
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

/// The manifest text with header profiles added under `headerProfiles:`, keeping everything
/// else (comments too) as written.
pub fn add_header_profiles(text: &str, profiles: &Map<String, Value>) -> Result<String, String> {
    if profiles.is_empty() {
        return Ok(text.to_owned());
    }
    let block = |indent: usize| -> String {
        bt_plan::write::yaml(&Value::Object(profiles.clone())).lines().map(|line| format!("{}{line}\n", " ".repeat(indent))).collect()
    };
    let lines: Vec<&str> = text.lines().collect();
    let header = lines.iter().position(|l| l.starts_with("headerProfiles:"));
    let mut out = String::new();
    match header {
        None => {
            out.push_str(text);
            if !text.ends_with('\n') && !text.is_empty() {
                out.push('\n');
            }
            out.push_str("\nheaderProfiles:\n");
            out.push_str(&block(2));
        }
        Some(at) => {
            let rest = lines[at]["headerProfiles:".len()..].split(" #").next().unwrap_or("").trim();
            if !(rest.is_empty() || rest == "{}") {
                return Err("the project's headerProfiles are written inline; write them as a block to add the recording's".into());
            }
            // The indentation of the existing entries, when there are any.
            let indent = lines[at + 1..].iter().find(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#')).map(|l| l.len() - l.trim_start().len()).filter(|n| *n > 0).unwrap_or(2);
            for line in &lines[..at] {
                out.push_str(line);
                out.push('\n');
            }
            out.push_str(if rest.is_empty() { lines[at] } else { "headerProfiles:" });
            out.push('\n');
            out.push_str(&block(indent));
            for line in &lines[at + 1..] {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    let check = parse(&out, "the changed project file")?;
    if profiles.keys().any(|name| check["headerProfiles"].get(name).is_none()) {
        return Err("the header profiles could not be added to the project file".into());
    }
    Ok(out)
}

/// Converts a HAR recording and adds it to the project whose manifest is `manifest` as the flow
/// `flow`.
#[tauri::command]
pub fn har_import_project(path: String, manifest: String, flow: String, options: bt_recorder::har::Options) -> Result<ProjectImported, String> {
    let flow = flow.trim().to_owned();
    if !valid_id(&flow) {
        return Err(format!("`{flow}` cannot be a flow id: use letters, digits, - and _"));
    }
    let manifest_path = Path::new(&manifest);
    let root = manifest_path.parent().ok_or("the project has no folder")?;
    let flow_file = root.join("flows").join(format!("{flow}.yaml"));
    let manifest_text = std::fs::read_to_string(manifest_path).map_err(|e| format!("cannot read {manifest}: {e}"))?;
    let project = parse(&manifest_text, "breaktest.yaml")?;
    if flow_file.exists() || project["flows"].get(&flow).is_some() {
        return Err(format!("the project already has a flow `{flow}`; choose another id"));
    }

    let json = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let converted = bt_recorder::har::convert(&bt_recorder::har::parse(&json)?, &options);
    let plan = parse(&converted.yaml, "the converted recording")?;
    let mut notes = converted.notes.clone();

    // Header profiles, renamed so they cannot clash with the project's.
    let taken = project["headerProfiles"].as_object().cloned().unwrap_or_default();
    let mut renamed: Vec<(String, String)> = Vec::new();
    let mut profiles = Map::new();
    for (name, headers) in plan["headerProfiles"].as_object().into_iter().flatten() {
        let mut new = format!("{flow}-{name}");
        let mut n = 2;
        while taken.contains_key(&new) || profiles.contains_key(&new) {
            new = format!("{flow}-{name}-{n}");
            n += 1;
        }
        profiles.insert(new.clone(), headers.clone());
        renamed.push((name.clone(), new));
    }

    let flows = plan["flows"].as_object().ok_or("the converted recording has no flow")?;
    let (_, recorded) = flows.iter().next().ok_or("the converted recording has no flow")?;
    let mut body = recorded.clone();

    // Requests to the recorded base URL keep a path when the project goes to the same place;
    // otherwise they keep the recorded address.
    let recorded_base = plan["profiles"].as_object().and_then(|p| p.values().find_map(|p| p["variables"]["baseUrl"].as_str().map(str::to_owned))).unwrap_or_default();
    let same_base = project_base(&project).is_some_and(|b| b.trim_end_matches('/') == recorded_base.trim_end_matches('/'));
    let recorded_redirects = plan["defaults"]["http"]["followRedirects"].as_bool().unwrap_or(false);
    let project_redirects = project["defaults"]["http"]["followRedirects"].as_bool().unwrap_or(false);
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

    // Upload files go to files/<flow>/ so they cannot overwrite another recording's.
    let mut moved = Vec::new();
    for (relative, bytes) in &converted.files {
        let name = relative.strip_prefix("files/").unwrap_or(relative);
        let target = format!("files/{flow}/{name}");
        let full = root.join(&target);
        if let Some(dir) = full.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        }
        std::fs::write(&full, bytes).map_err(|e| format!("cannot write {}: {e}", full.display()))?;
        moved.push((relative.clone(), target));
    }
    move_files(&mut body, &moved);

    let new_manifest = add_header_profiles(&manifest_text, &profiles)?;
    let source = Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let text = format!("# Imported from the HAR recording {source}.\n{}", bt_plan::write::yaml(&body));
    std::fs::create_dir_all(root.join("flows")).map_err(|e| format!("cannot create the flows folder: {e}"))?;
    std::fs::write(&flow_file, text).map_err(|e| format!("cannot write {}: {e}", flow_file.display()))?;
    if new_manifest != manifest_text {
        std::fs::write(manifest_path, new_manifest).map_err(|e| format!("cannot write {manifest}: {e}"))?;
        let list: Vec<String> = profiles.keys().map(|k| format!("`{k}`")).collect();
        notes.push(format!("header profiles {} added to breaktest.yaml", list.join(", ")));
    }
    notes.push(format!("added as flow `{flow}` (flows/{flow}.yaml); Validate runs it once, and a test's workloads can name it to run it under load"));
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
            "response": {"status": 200, "headers": [], "content": {"mimeType": "application/json"}},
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
    fn a_recording_becomes_a_new_flow_of_the_project() {
        let dir = project("add");
        let har = dir.join("shop.har");
        std::fs::write(&har, recording("https://shop.recorded.example")).unwrap();
        let manifest = dir.join("breaktest.yaml");
        let before = std::fs::read_to_string(&manifest).unwrap();
        let options = bt_recorder::har::Options { include_sec_fetch: false, ..Default::default() };
        let imported = har_import_project(har.to_string_lossy().into(), manifest.to_string_lossy().into(), "recorded-shop".into(), options.clone()).unwrap();
        assert_eq!(Path::new(&imported.path), dir.join("flows/recorded-shop.yaml"));
        assert_eq!(imported.requests, 2);
        let flow = std::fs::read_to_string(&imported.path).unwrap();
        // The project's base URL differs: the requests keep their address.
        assert!(flow.contains("url: https://shop.recorded.example/api/home"), "{flow}");
        assert!(!flow.to_ascii_lowercase().contains("sec-fetch"), "{flow}");
        assert!(flow.contains("- recorded-shop-recorded-common"), "{flow}");
        let after = std::fs::read_to_string(&manifest).unwrap();
        assert!(after.starts_with(&before[..before.find("headerProfiles:").unwrap()]), "the text before is kept");
        assert!(after.contains("  recorded-shop-recorded-common:\n    Accept: application/json"), "{after}");
        assert!(after.contains("# Tests: how many users run which flow"), "comments are kept");
        assert_eq!(errors(&manifest), Vec::<String>::new());
        let loaded = bt_plan::check(&manifest);
        assert!(loaded.plan.unwrap().flows.contains_key("recorded-shop"));
        // The id is taken now.
        assert!(har_import_project(har.to_string_lossy().into(), manifest.to_string_lossy().into(), "recorded-shop".into(), options.clone()).is_err());
        assert!(har_import_project(har.to_string_lossy().into(), manifest.to_string_lossy().into(), "bad id".into(), options).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn requests_use_paths_when_the_project_goes_to_the_recorded_host() {
        // A new project, as Studio creates it: no header profiles yet, so the section is added.
        let dir = std::env::temp_dir().join(format!("bt-studio-har-project-same-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("flows")).unwrap();
        std::fs::write(dir.join("flows/main.yaml"), "name: Main\nsteps:\n  - request: {name: Home, path: /}\n").unwrap();
        let manifest = dir.join("breaktest.yaml");
        std::fs::write(&manifest, "version: 2\nname: New\n\nprofiles:\n  local:\n    default: true\n    variables:\n      baseUrl: http://localhost\n\ndefaults:\n  http:\n    baseUrl: ${baseUrl}\n\ntests:\n  load:\n    workloads:\n      - {flow: main, users: 1, iterations: 1}").unwrap();
        let har = dir.join("local.har");
        std::fs::write(&har, recording("http://localhost")).unwrap();
        let imported = har_import_project(har.to_string_lossy().into(), manifest.to_string_lossy().into(), "local".into(), Default::default()).unwrap();
        let flow = std::fs::read_to_string(&imported.path).unwrap();
        assert!(flow.contains("path: /api/home") && !flow.contains("url:"), "{flow}");
        assert!(std::fs::read_to_string(&manifest).unwrap().contains("\nheaderProfiles:\n  local-recorded-common:\n"));
        assert_eq!(errors(&manifest), Vec::<String>::new());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn header_profiles_go_under_an_existing_block_with_its_indentation() {
        let profiles = json!({"rec-common": {"Accept": "*/*"}}).as_object().unwrap().clone();
        let text = "version: 2\nheaderProfiles:   # shared\n    api:\n        Accept: application/json\nflows: {}\n";
        let out = add_header_profiles(text, &profiles).unwrap();
        assert_eq!(out, "version: 2\nheaderProfiles:   # shared\n    rec-common:\n      Accept: \"*/*\"\n    api:\n        Accept: application/json\nflows: {}\n");
        assert!(add_header_profiles("headerProfiles: {a: {X: y}}\n", &profiles).is_err());
        assert_eq!(add_header_profiles("headerProfiles: {}\n", &profiles).unwrap(), "headerProfiles:\n  rec-common:\n    Accept: \"*/*\"\n");
    }
}
