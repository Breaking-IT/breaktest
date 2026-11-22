//! The store of recordings as Studio uses it: showing what was recorded for a request, and
//! keeping the store in step with the project (see `docs/RECORDED-STORE.md`).

use bt_import::recorded::{self, Body};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The longest body text handed to the interface; a longer one is cut and marked.
const SHOWN_LIMIT: usize = 2 * 1024 * 1024;

/// A body for the interface: its text when it is text, otherwise what is known about it.
fn shown(body: &Body) -> Value {
    let mut out = json!({ "mimeType": body.mime_type, "size": body.size });
    match body.as_text() {
        Some(text) if text.len() > SHOWN_LIMIT => {
            let mut end = SHOWN_LIMIT;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            out["text"] = text[..end].into();
            out["truncated"] = true.into();
        }
        Some(text) => out["text"] = text.into(),
        None if body.bytes.is_some() => out["binary"] = true.into(),
        None => {
            out["omitted"] = body
                .omitted
                .clone()
                .unwrap_or_else(|| "not stored".into())
                .into()
        }
    }
    out
}

/// What was recorded for the request with this `id` (or old `rec`), for the plan at `plan`.
#[tauri::command]
pub fn recorded_read(plan: String, id: String) -> Result<Value, String> {
    let recording = recorded::load(&recorded::dir_for(Path::new(&plan)), &id)?;
    let mut out = serde_json::to_value(&recording).map_err(|e| e.to_string())?;
    out["request"]["body"] = recording
        .request
        .body
        .as_ref()
        .map(shown)
        .unwrap_or(Value::Null);
    out["response"]["body"] = recording
        .response
        .body
        .as_ref()
        .map(shown)
        .unwrap_or(Value::Null);
    Ok(out)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    #[serde(flatten)]
    store: recorded::Status,
    /// Which recordings the project uses is not known for sure (it cannot be read, or see
    /// `uncertain`): nothing is removed until that is fixed.
    plan_errors: bool,
    /// Requests whose `id` cannot be known without running the project, as
    /// `file:line:column: why`.
    uncertain: Vec<String>,
    /// Why nothing can be removed, when `plan_errors`.
    #[serde(skip)]
    refusal: Option<String>,
}

/// The store as the TypeScript project at `plan` uses it. A project that cannot be read (or
/// that is not a TypeScript project) names no recording for sure: it counts as having errors.
fn status(plan: &str, buffers: HashMap<String, String>) -> Status {
    let buffers = buffers
        .into_iter()
        .map(|(p, t)| (PathBuf::from(p), t))
        .collect();
    let dir = recorded::dir_for(Path::new(plan));
    let unreadable = || Status {
        store: recorded::status(&dir, &[]),
        plan_errors: true,
        uncertain: vec![],
        refusal: Some(
            "The project has errors, so the recordings it uses are not known. Fix them first."
                .into(),
        ),
    };
    if !bt_plan::typescript::is_typescript(Path::new(plan)) {
        return unreadable();
    }
    match bt_plan::typescript::prepare_buffers(Path::new(plan), buffers) {
        Ok(project) => {
            let uses = project.recording_uses();
            let refusal =
                (!uses.certain()).then(|| format!("Nothing was removed: {}.", uses.reason()));
            Status {
                store: recorded::status(&dir, &uses.ids),
                plan_errors: !uses.certain(),
                uncertain: uses.uncertain,
                refusal,
            }
        }
        Err(_) => unreadable(),
    }
}

/// How the store fits the plan as it is in the editor (`buffers`: unsaved text by file).
#[tauri::command]
pub fn recorded_status(plan: String, buffers: HashMap<String, String>) -> Status {
    status(&plan, buffers)
}

/// Removes the recordings no request of the plan names; returns their ids.
#[tauri::command]
pub fn recorded_clean(
    plan: String,
    buffers: HashMap<String, String>,
    only: Option<Vec<String>>,
) -> Result<Vec<String>, String> {
    let mut status = status(&plan, buffers);
    if let Some(refusal) = status.refusal {
        return Err(refusal);
    }
    if let Some(ids) = only {
        status.store.orphaned.retain(|id| ids.contains(id));
    }
    recorded::remove(Path::new(&status.store.dir), &status.store.orphaned)?;
    Ok(status.store.orphaned)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A single-file project whose one flow makes these requests.
    fn flow(requests: &[&str]) -> String {
        let body: String = requests
            .iter()
            .map(|r| format!("    await {r};\n"))
            .collect();
        format!(
            "import {{ flow }} from 'breaktest';\nexport default flow({{}}, async (vu) => {{\n{body}}});\n"
        )
    }

    fn store(name: &str) -> (PathBuf, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("bt-studio-recorded-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let plan = dir.join("shop.ts");
        std::fs::write(
            &plan,
            flow(&[
                "vu.get('http://localhost/a', { id: 'ka1' })",
                "vu.get('http://localhost/b', { id: 'kb2' })",
            ]),
        )
        .unwrap();
        let recording = |id: &str, body: Body| recorded::Recording {
            version: recorded::VERSION,
            id: id.into(),
            request: recorded::Request {
                method: "GET".into(),
                url: format!("http://localhost/{id}"),
                ..Default::default()
            },
            response: recorded::Response {
                status: 200,
                headers: vec!["Content-Type: application/json".into()],
                body: Some(body),
                ..Default::default()
            },
            ..Default::default()
        };
        recorded::save(
            &dir.join("shop.recorded"),
            &[
                recording("ka1", Body::new("application/json", b"{\"a\":1}".to_vec())),
                recording("kb2", Body::new("image/png", vec![0x89, 0, 1])),
                recording("kc3", Body::new("text/plain", vec![b'x'; SHOWN_LIMIT + 10])),
            ],
        )
        .unwrap();
        (dir, plan)
    }

    #[test]
    fn a_recording_is_shown_with_its_body_as_text_or_as_what_is_known() {
        let (dir, plan) = store("read");
        let plan = plan.to_string_lossy().into_owned();
        let text = recorded_read(plan.clone(), "ka1".into()).unwrap();
        assert_eq!(text["response"]["status"], 200);
        assert_eq!(
            text["response"]["body"],
            json!({"mimeType": "application/json", "size": 7, "text": "{\"a\":1}"})
        );
        assert_eq!(text["request"]["body"], Value::Null);
        let binary = recorded_read(plan.clone(), "kb2".into()).unwrap();
        assert_eq!(
            binary["response"]["body"],
            json!({"mimeType": "image/png", "size": 3, "binary": true})
        );
        // A long text from its own file is cut for the interface.
        let long = recorded_read(plan.clone(), "kc3".into()).unwrap();
        assert_eq!(long["response"]["body"]["truncated"], true);
        assert_eq!(
            long["response"]["body"]["text"].as_str().unwrap().len(),
            SHOWN_LIMIT
        );
        assert_eq!(long["response"]["body"]["size"], SHOWN_LIMIT + 10);
        assert!(recorded_read(plan, "nope".into()).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn deleting_a_request_cleans_only_its_unused_recording() {
        let (dir, plan) = store("targeted");
        std::fs::write(&plan, flow(&["vu.get('/', { id: 'kb2' })"])).unwrap();
        let removed = recorded_clean(
            plan.display().to_string(),
            HashMap::new(),
            Some(vec!["ka1".into(), "kb2".into()]),
        )
        .unwrap();
        assert_eq!(removed, ["ka1"]);
        assert!(recorded_read(plan.display().to_string(), "kc3".into()).is_ok());
        assert!(recorded_read(plan.display().to_string(), "kb2".into()).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn orphans_follow_the_editor_text_and_are_not_removed_from_a_plan_with_errors() {
        let (dir, plan) = store("clean");
        let path = plan.to_string_lossy().into_owned();
        let saved = recorded_status(path.clone(), HashMap::new());
        assert_eq!(
            (saved.store.orphaned.clone(), saved.plan_errors),
            (vec!["kc3".to_owned()], false)
        );
        // Unsaved: the second request is deleted and the first one copied with its id.
        let edited = flow(&[
            "vu.get('http://localhost/a', { id: 'ka1' })",
            "vu.get('http://localhost/c', { id: 'ka1' })",
            "vu.get('http://localhost/d', { id: 'kd4' })",
        ]);
        let unsaved = recorded_status(path.clone(), HashMap::from([(path.clone(), edited)]));
        assert_eq!(unsaved.store.orphaned, ["kb2", "kc3"]);
        assert_eq!(unsaved.store.shared, ["ka1"]);
        assert_eq!(unsaved.store.missing, ["kd4"]);
        // A project that cannot be read names no recording: nothing may be removed then.
        let broken = HashMap::from([(path.clone(), "export default flow({".to_owned())]);
        assert!(recorded_status(path.clone(), broken.clone()).plan_errors);
        assert!(recorded_clean(path.clone(), broken, None).is_err());
        assert_eq!(recorded::stored(&dir.join("shop.recorded")).len(), 3);
        assert_eq!(
            recorded_clean(path.clone(), HashMap::new(), None).unwrap(),
            ["kc3"]
        );
        assert_eq!(
            recorded::stored(&dir.join("shop.recorded"))
                .keys()
                .collect::<Vec<_>>(),
            ["ka1", "kb2"]
        );
        assert!(
            recorded_clean(path, HashMap::new(), None)
                .unwrap()
                .is_empty()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_that_is_not_a_typescript_project_names_no_recording() {
        let (dir, _) = store("old");
        let old = dir.join("notes.txt");
        std::fs::write(&old, "version: 3\n").unwrap();
        let status = recorded_status(old.to_string_lossy().into_owned(), HashMap::new());
        assert!(status.plan_errors);
        assert!(recorded_clean(old.to_string_lossy().into_owned(), HashMap::new(), None).is_err());
        assert_eq!(recorded::stored(&dir.join("shop.recorded")).len(), 3);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_typescript_project_names_its_recordings_by_id() {
        let dir =
            std::env::temp_dir().join(format!("bt-studio-recorded-ts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let plan = dir.join("breaktest.config.ts");
        std::fs::write(&plan, "import {flow} from 'breaktest';\nexport default flow({}, async (vu) => {\n    await vu.get('/a', { id: 'ka1', json: { id: 'not-a-recording' } });\n    await vu.get('/b', { id: 'kb2' });\n});\n").unwrap();
        let recording = |id: &str| recorded::Recording {
            version: recorded::VERSION,
            id: id.into(),
            request: recorded::Request {
                method: "GET".into(),
                url: format!("http://localhost/{id}"),
                ..Default::default()
            },
            response: recorded::Response {
                status: 200,
                ..Default::default()
            },
            ..Default::default()
        };
        recorded::save(
            &dir.join("recorded"),
            &[
                recording("ka1"),
                recording("kb2"),
                recording("kc3"),
                recording("not-a-recording"),
            ],
        )
        .unwrap();
        let status = recorded_status(plan.to_string_lossy().into_owned(), HashMap::new());
        assert_eq!(
            (
                status.store.orphaned,
                status.store.missing,
                status.plan_errors
            ),
            (
                vec!["kc3".to_owned(), "not-a-recording".to_owned()],
                vec![],
                false
            )
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// What a HAR import writes: header sets spread into `headers`. They cannot name a
    /// recording, so the orphans are known and removable; a request whose id is not a literal
    /// is named when removal is refused.
    #[test]
    fn orphans_of_an_imported_project_with_header_sets_are_removed() {
        let (dir, plan) = store("imported");
        let path = plan.to_string_lossy().into_owned();
        let imported = "import { flow } from 'breaktest';\nconst browserHeaders = { accept: 'application/json', 'user-agent': 'X' };\nconst apiHeaders = { ...browserHeaders, 'x-api': '1' };\nexport default flow({}, async (vu) => {\n    await vu.get('http://localhost/a', { id: 'ka1', headers: { ...browserHeaders } });\n    await vu.post('http://localhost/b', { id: 'kb2', headers: { ...apiHeaders, 'x-token': vu.vars.token }, json: { ...{ a: 1 } } });\n});\n";
        std::fs::write(&plan, imported).unwrap();
        let status = recorded_status(path.clone(), HashMap::new());
        assert_eq!(
            (
                status.store.orphaned.clone(),
                status.plan_errors,
                status.uncertain.clone()
            ),
            (vec!["kc3".to_owned()], false, vec![])
        );
        assert_eq!(
            recorded_clean(path.clone(), HashMap::new(), None).unwrap(),
            ["kc3"]
        );
        // An id only a run can know: nothing is removed, and the message says where.
        let dynamic = imported.replace("{ id: 'ka1',", "{ id: vu.vars.which,");
        let status = recorded_status(
            path.clone(),
            HashMap::from([(path.clone(), dynamic.clone())]),
        );
        assert!(status.plan_errors);
        assert_eq!(status.uncertain.len(), 1, "{:?}", status.uncertain);
        let refused = recorded_clean(path.clone(), HashMap::from([(path.clone(), dynamic)]), None)
            .unwrap_err();
        assert!(
            refused.contains("shop.ts:5:11") && refused.contains("id: vu.vars.which"),
            "{refused}"
        );
        assert_eq!(recorded::stored(&dir.join("shop.recorded")).len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
