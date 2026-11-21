//! Merge the generated JMX flows, profiles and workloads into a TypeScript project.

use super::write_all;
use crate::Report;
use bt_codegen::config::{Config, Edits, Member, Object, inner};
use bt_plan::ts_syntax::property;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

fn asset_path(namespace: &str, relative: &str) -> String {
    match relative.split_once('/') {
        Some((folder @ ("data" | "files" | "scripts"), file)) => {
            format!("{folder}/{namespace}/{file}")
        }
        _ => relative.to_owned(),
    }
}

fn relocate_files(value: &mut Value, namespace: &str) {
    match value {
        Value::Object(fields) => {
            for (name, value) in fields {
                if let (true, Some(file)) = (name == "file", value.as_str()) {
                    *value = asset_path(namespace, file).into();
                } else {
                    relocate_files(value, namespace);
                }
            }
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| relocate_files(item, namespace)),
        _ => {}
    }
}

fn append_members(target: &Object, additions: &[Member]) -> (usize, String) {
    let indent = target.indent.as_deref().unwrap_or("        ");
    let members = additions
        .iter()
        .map(|m| format!("{}: {}", property(&m.key), m.value))
        .collect::<Vec<_>>();
    target.add(&members.join(&format!(",\n{indent}")))
}

fn keep_within(root: &Path, path: &Path) -> Result<(), String> {
    let relative = path.strip_prefix(root).map_err(|e| e.to_string())?;
    if relative
        .components()
        .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(format!("invalid imported path {}", path.display()));
    }
    let ancestor = path
        .ancestors()
        .find(|parent| parent.symlink_metadata().is_ok())
        .ok_or("missing project folder")?;
    if !ancestor
        .canonicalize()
        .map_err(|e| e.to_string())?
        .starts_with(root)
    {
        return Err(format!("{} is outside the project", path.display()));
    }
    Ok(())
}

/// Add the JMX's tests and its own profile to an existing manifest, with a separate flow module.
/// Returns that module and the conversion report.
pub fn import_typescript_into(source: &Path, manifest: &Path) -> Result<(PathBuf, Report), String> {
    let config_path = manifest
        .canonicalize()
        .map_err(|e| format!("cannot open {}: {e}", manifest.display()))?;
    let root = config_path.parent().ok_or("the project has no folder")?;
    let original = fs::read_to_string(&config_path).map_err(|e| e.to_string())?;
    let target = Config::read(&original)?;
    let tests = target.tests.as_ref().map_err(Clone::clone)?;
    let profiles = target.profiles.as_ref().map_err(Clone::clone)?;
    let fields = target.project.as_ref().map_err(Clone::clone)?;
    let mut imported = crate::read_jmx(source)?;
    let stem = source
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("import");
    let stem: String = stem
        .chars()
        .take(48)
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let stem = stem.trim_matches('-');
    let base = format!("jmx-{}", if stem.is_empty() { "import" } else { stem });
    let imported_tests = imported.plan["tests"]
        .as_object()
        .ok_or("the JMX has no runnable test")?;
    let namespace = (1..)
        .map(|n| {
            if n == 1 {
                base.clone()
            } else {
                format!("{base}-{n}")
            }
        })
        .find(|name| {
            !root.join(format!("flows/{name}.ts")).exists()
                && !root.join(format!("imports/{name}")).exists()
                && !profiles
                    .as_ref()
                    .is_some_and(|profiles| profiles.value(name).is_some())
                && imported_tests
                    .keys()
                    .all(|id| tests.value(&format!("{name}-{id}")).is_none())
        })
        .expect("a free import name");

    let plan = &mut imported.plan;
    let flows = std::mem::take(plan["flows"].as_object_mut().expect("converted flows"));
    let mut taken = target.names.clone();
    let mut names = BTreeMap::new();
    let mut renamed = Map::new();
    for (index, (id, mut flow)) in flows.into_iter().enumerate() {
        let name = bt_codegen::identifier(&format!("{namespace}-flow-{}", index + 1), &taken);
        taken.insert(name.clone());
        if flow.get("name").is_none() {
            flow["name"] = id.clone().into();
        }
        flow["profile"] = namespace.clone().into();
        names.insert(id, name.clone());
        renamed.insert(name, flow);
    }
    plan["flows"] = renamed.into();
    let mut profile = plan["profiles"]["default"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    profile.shift_remove("default");
    let mut profiles_map = Map::new();
    profiles_map.insert(namespace.clone(), profile.into());
    plan["profiles"] = profiles_map.into();
    let rename_flow = |id: &mut Value| {
        if let Some(name) = id.as_str().and_then(|id| names.get(id)) {
            *id = name.clone().into();
        }
    };
    let workloads = std::mem::take(plan["tests"].as_object_mut().expect("converted tests"));
    let mut renamed = Map::new();
    for (id, mut test) in workloads {
        test["profile"] = namespace.clone().into();
        for workload in test["flows"].as_array_mut().into_iter().flatten() {
            rename_flow(&mut workload["flow"]);
        }
        for phase in ["setup", "teardown"] {
            for flow in test
                .get_mut(phase)
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                rename_flow(flow);
            }
        }
        renamed.insert(format!("{namespace}-{id}"), test);
    }
    plan["tests"] = renamed.into();
    relocate_files(plan, &namespace);

    // Keep report and translation markers in sync with the namespaced script files.
    for script in &mut imported.report.scripts {
        let relative = asset_path(&namespace, &script.file);
        for note in &mut imported.report.review {
            note.reason = note.reason.replace(&script.file, &relative);
        }
        script.file = relative;
    }
    let hints = crate::hints(&imported);
    let emitted = bt_codegen::emit_project(&bt_codegen::ir::decode(&imported.plan)?, &hints)?;
    imported.report.manual = emitted.manual;
    let generated = Config::read(&emitted.source)?;
    let generated_tests = generated.tests?;
    let mut generated_profiles = generated
        .profiles?
        .ok_or("the import did not generate a profile")?
        .members;
    if profiles
        .as_ref()
        .is_none_or(|profiles| profiles.members.is_empty())
    {
        generated_profiles.insert(
            0,
            Member {
                key: "local".into(),
                value: "{ default: true }".into(),
                value_start: 0,
                start: 0,
                end: 0,
                comma: None,
            },
        );
    }
    let module = emitted
        .source
        .rsplit_once("\nexport default defineProject(")
        .ok_or("the import did not generate a project")?
        .0
        .replacen("import { defineProject, ", "import { ", 1);
    let module_path = root.join(format!("flows/{namespace}.ts"));
    let exports = emitted.flow_names.into_values().collect::<Vec<_>>();
    if exports.iter().any(|name| target.names.contains(name)) {
        return Err("the generated flow names conflict with this project's bindings".into());
    }
    let mut edits = Edits::default();
    edits.insert(target.add_import(&format!(
        "import {{ {} }} from \"./flows/{namespace}\";",
        exports.join(", ")
    )));
    edits.insert(append_members(tests, &generated_tests.members));
    if let Some(profiles) = profiles {
        edits.insert(append_members(profiles, &generated_profiles));
        // Adding a second profile must preserve the previously implicit default.
        if let [only] = profiles.members.as_slice() {
            let implicit = inner(&only.value, "the existing profile")?.shifted(only.value_start);
            match (implicit.value("default"), implicit.value_start("default")) {
                (Some("true"), _) => {}
                (Some(current), Some(at)) => edits.replace(at..at + current.len(), "true"),
                _ => edits.insert(implicit.add("default: true")),
            }
        }
    } else {
        let entries = generated_profiles
            .iter()
            .map(|m| format!("{}: {}", property(&m.key), m.value))
            .collect::<Vec<_>>();
        edits.insert(fields.add(&format!("profiles: {{ {} }}", entries.join(", "))));
    }
    let updated = edits.apply(&original)?;

    let report_path = root.join(format!("imports/{namespace}/import-report.json"));
    let staged_config = root.join(format!(".{namespace}-manifest.tmp"));
    let mut writes = vec![
        (module_path.clone(), format!("{module}\n").into_bytes()),
        (
            report_path,
            serde_json::to_vec_pretty(&imported.report).map_err(|e| e.to_string())?,
        ),
        (staged_config.clone(), updated.as_bytes().to_vec()),
    ];
    for (relative, bytes) in imported.files {
        let relative = asset_path(&namespace, &relative);
        if !hints.scripts.contains_key(&relative) {
            writes.push((root.join(relative), bytes));
        }
    }
    for (path, _) in &writes {
        keep_within(root, path)?;
    }
    let written = write_all(&writes)?;
    let finish = (|| {
        let buffers = bt_plan::load::Buffers::from([(config_path.clone(), updated)]);
        bt_plan::typescript::prepare_buffers(&config_path, buffers).map_err(|issues| {
            issues
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        })?;
        if fs::read_to_string(&config_path).map_err(|e| e.to_string())? != original {
            return Err("the project configuration changed during the import".into());
        }
        fs::set_permissions(
            &staged_config,
            fs::metadata(&config_path)
                .map_err(|e| e.to_string())?
                .permissions(),
        )
        .map_err(|e| e.to_string())?;
        fs::rename(&staged_config, &config_path).map_err(|e| e.to_string())
    })();
    if let Err(error) = finish {
        written.undo();
        return Err(format!("the JMX was not added: {error}"));
    }
    if let Err(error) = bt_plan::editor_support::enable_for_plan(&config_path) {
        imported.report.record(
            "Editor support",
            "Project",
            crate::report::Outcome::Review(error),
        );
    }
    Ok((module_path, imported.report))
}
