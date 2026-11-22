//! Correlation rules beyond the built-in ones: the user's own (`~/.bt/correlation-rules.json`,
//! for every project) and a project's (`correlation-rules.json` in the project folder, shared
//! with it). Both are in the built-in file's format, plus `disabledRules` (built-in rules
//! switched off) and `enabled: false` on a rule. A HAR import reads built-in, then user, then
//! project rules; a later rule with the same id replaces an earlier one.

use serde::Serialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

use bt_import::correlate::{project_file, user_file};

#[derive(Serialize)]
pub struct RuleFile {
    path: String,
    /// The file's content; `null` when it does not exist yet.
    data: Value,
    /// Why the file could not be read as rules (the editor shows it and saving replaces the file).
    error: Option<String>,
}

#[derive(Serialize)]
pub struct RuleSet {
    builtin: Value,
    user: RuleFile,
    project: Option<RuleFile>,
}

fn read(path: PathBuf) -> Result<RuleFile, String> {
    let shown = path.to_string_lossy().into_owned();
    let (data, error) = match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(data) => (data, None),
            Err(e) => (
                Value::Null,
                Some(format!(
                    "{} is not a rule file: {e}. Saving writes a new file over it.",
                    path.display()
                )),
            ),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Value::Null, None),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    Ok(RuleFile {
        path: shown,
        data,
        error,
    })
}

/// The built-in rules and the user's and project's rule files, for the rules editor.
#[tauri::command]
pub fn rules_load(project: Option<String>) -> Result<RuleSet, String> {
    let builtin =
        serde_json::from_str(bt_import::correlate::BUILTIN_RULES).map_err(|e| e.to_string())?;
    Ok(RuleSet {
        builtin,
        user: read(user_file())?,
        project: project
            .map(|root| read(project_file(Path::new(&root))))
            .transpose()?,
    })
}

/// Removes `enabled` from every rule of a file in any accepted form: `groups`, `rules` or a plain list.
fn strip_enabled(data: &mut Value) {
    let strip = |rules: &mut Vec<Value>| {
        for rule in rules {
            if let Some(rule) = rule.as_object_mut() {
                rule.remove("enabled");
            }
        }
    };
    if let Some(groups) = data.get_mut("groups").and_then(Value::as_array_mut) {
        for group in groups {
            if let Some(rules) = group.get_mut("rules").and_then(Value::as_array_mut) {
                strip(rules);
            }
        }
    } else if let Some(rules) = data.get_mut("rules").and_then(Value::as_array_mut) {
        strip(rules);
    } else if let Some(rules) = data.as_array_mut() {
        strip(rules);
    }
}

/// Checks every rule of a file, the ones switched off included.
fn validate(data: &Value) -> Result<(), String> {
    let mut all = data.clone();
    strip_enabled(&mut all);
    bt_import::correlate::parse_rules(&all.to_string())
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Writes the user's (`scope` = `user`) or the project's rule file, after checking it.
#[tauri::command]
pub fn rules_save(scope: String, project: Option<String>, data: Value) -> Result<String, String> {
    let path = match (scope.as_str(), project) {
        ("user", _) => user_file(),
        ("project", Some(root)) => project_file(Path::new(&root)),
        _ => return Err(format!("no rule file for `{scope}`")),
    };
    validate(&data)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(&data).map_err(|e| e.to_string())?;
    std::fs::write(&path, text + "\n")
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(path.to_string_lossy().into_owned())
}

/// The values one rule finds in a sample response (body, or headers as `Name: value` lines).
#[tauri::command]
pub fn rules_test(rule: Value, sample: String) -> Result<Vec<String>, String> {
    let mut rule = rule;
    if let Some(map) = rule.as_object_mut() {
        map.remove("enabled");
    }
    let parsed = bt_import::correlate::parse_rules(&json!({ "rules": [rule] }).to_string())?;
    Ok(parsed
        .first()
        .map(|r| bt_import::correlate::sample_values(r, &sample))
        .unwrap_or_default())
}

/// The rule files a HAR import reads after the built-in rules: the user's, then the project's,
/// those that exist.
#[tauri::command]
pub fn rules_files(project: Option<String>) -> Vec<String> {
    let mut files = vec![user_file()];
    files.extend(project.map(|root| project_file(Path::new(&root))));
    files
        .into_iter()
        .filter(|f| f.is_file())
        .map(|f| f.to_string_lossy().into_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_rules_are_checked_saved_listed_and_tried() {
        let root = std::env::temp_dir().join(format!("bt-studio-rules-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let project = Some(root.to_string_lossy().into_owned());
        assert!(
            rules_load(project.clone())
                .unwrap()
                .project
                .unwrap()
                .data
                .is_null()
        );
        let bad = json!({"groups": [{"name": "Shop", "rules": [{"id": "x", "variableName": "not ok", "expression": "a(b)", "enabled": false}]}]});
        assert!(
            rules_save("project".into(), project.clone(), bad).is_err(),
            "a switched-off rule is checked too"
        );
        let good = json!({"disabledRules": ["aspnet-viewstate"], "groups": [{"name": "Shop", "rules": [{"id": "cart", "variableName": "cart", "expression": "cart=(\\w+)"}]}]});
        let written = rules_save("project".into(), project.clone(), good.clone()).unwrap();
        assert_eq!(Path::new(&written), root.join("correlation-rules.json"));
        assert_eq!(
            rules_load(project.clone()).unwrap().project.unwrap().data,
            good
        );
        assert!(rules_files(project).contains(&written));
        let rule = json!({"id": "t", "variableName": "cart", "expression": "cart=(\\w+)", "maxMatches": 3});
        assert_eq!(
            rules_test(rule, "cart=AB12345 and cart=CD67890".into()).unwrap(),
            vec!["AB12345", "CD67890"]
        );
        assert!(
            rules_test(
                json!({"id": "t", "variableName": "v", "expression": "("}),
                String::new()
            )
            .is_err()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_broken_file_opens_with_its_error_and_can_be_saved_over() {
        let root =
            std::env::temp_dir().join(format!("bt-studio-rules-broken-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("correlation-rules.json"), "{ not json").unwrap();
        let project = Some(root.to_string_lossy().into_owned());
        let file = rules_load(project.clone()).unwrap().project.unwrap();
        assert!(file.data.is_null() && file.error.as_deref().unwrap().contains("not a rule file"));
        rules_save("project".into(), project.clone(), json!({"groups": []})).unwrap();
        assert!(
            rules_load(project)
                .unwrap()
                .project
                .unwrap()
                .error
                .is_none()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn switched_off_rules_are_checked_in_every_file_form() {
        let off =
            json!({"id": "x", "variableName": "not ok", "expression": "a(b)", "enabled": false});
        let ok =
            json!({"id": "y", "variableName": "fine", "expression": "a=(\\w+)", "enabled": false});
        assert!(validate(&json!({"rules": [off.clone()]})).is_err());
        assert!(validate(&json!([off])).is_err());
        assert!(validate(&json!({"rules": [ok.clone()]})).is_ok());
        assert!(validate(&json!([ok])).is_ok());
    }
}
