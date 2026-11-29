//! A recording added to a TypeScript project: the flow becomes the module `flows/<id>.ts`
//! (with its own header-set constants and shared functions), and `breaktest.config.ts` gets
//! `import { <name> } from "./flows/<id>";` after its last import and a test named after the
//! flow that runs it once per loop. A TypeScript plan has the flows its tests name, so the new
//! test is what puts the flow in the plan: Validate runs it, and the other tests are left as
//! they are. A new project starts from a configuration with the recording's profile and no
//! tests, and gets the flow the same way.
//!
//! The configuration is changed with `bt_codegen::config`: as text at positions the parser
//! gives, so its comments and layout stay. When a part is computed, the import says what to add
//! by hand instead of guessing. The default profile's base URL and redirects are read the same
//! way.

use super::{ProjectImported, Recording, Source, record, write_all};
use crate::Error;
use bt_codegen::config::{Config, Edits, Object, inner, literal};
use bt_plan::ts_syntax::{property, quote};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub(super) mod jmx;

/// The base URL and redirects of the default profile, as far as they are written out.
fn profile_http(profile: &Object) -> (Option<String>, bool) {
    let Some(http) = profile
        .value("http")
        .and_then(|code| inner(code, "http").ok())
    else {
        return (None, false);
    };
    let redirects = http
        .value("followRedirects")
        .is_some_and(|v| v.trim() == "true");
    let base = http.value("baseUrl").and_then(literal).and_then(|base| {
        let Some(name) = base.strip_prefix("${").and_then(|b| b.strip_suffix('}')) else {
            return Some(base);
        };
        profile
            .value("variables")
            .and_then(|code| inner(code, "variables").ok())?
            .value(name)
            .and_then(literal)
    });
    (base, redirects)
}

/// Request ids written in the project's TypeScript and JavaScript files, `id`, as
/// the loader finds them and as text (a file the loader cannot read can still name one).
fn project_ids(config: &Path, root: &Path) -> BTreeSet<String> {
    let mut ids: BTreeSet<String> = bt_plan::typescript::prepare(config)
        .map(|p| p.recording_uses().ids.into_iter().collect())
        .unwrap_or_default();
    let pattern = regex::Regex::new(r#"\bid["']?\s*:\s*["'`]([^"'`$\\]+)["'`]"#).unwrap();
    fn visit(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if !name.starts_with('.')
                    && !["node_modules", "recorded", "target"].contains(&name.as_str())
                {
                    visit(&path, found);
                }
            } else if path.extension().is_some_and(|x| {
                ["ts", "mts", "cts", "js", "mjs"].contains(&x.to_string_lossy().as_ref())
            }) {
                found.push(path);
            }
        }
    }
    let mut files = Vec::new();
    visit(root, &mut files);
    for file in files {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        ids.extend(pattern.captures_iter(&text).map(|c| c[1].to_owned()));
    }
    ids
}

/// Install an imported profile and keep the old default for existing flows and tests.
fn add_profile(config: &Config, edits: &mut Edits, name: &str, value: &str) -> Result<(), String> {
    let profiles = config.profiles.as_ref().map_err(Clone::clone)?.as_ref();
    let member = format!("{}: {value}", property(name));
    let member = if profiles.is_none_or(|p| p.members.is_empty()) {
        format!("local: {{ default: true }}, {member}")
    } else {
        member
    };
    if let Some(profiles) = profiles {
        if let [only] = profiles.members.as_slice() {
            let implicit = inner(&only.value, "the existing profile")?.shifted(only.value_start);
            match (implicit.value("default"), implicit.value_start("default")) {
                (Some("true"), _) => {}
                (Some(current), Some(at)) => edits.replace(at..at + current.len(), "true"),
                _ => edits.insert(implicit.add("default: true")),
            }
        }
        edits.insert(profiles.add(&member));
    } else {
        let project = config.project.as_ref().map_err(Clone::clone)?;
        edits.insert(project.add(&format!("profiles: {{ {member} }}")));
    }
    Ok(())
}

fn add_curl_profile(
    config: &Config,
    edits: &mut Edits,
    flow: &str,
    profile: &serde_json::Value,
) -> Result<String, String> {
    // The generated test and flow must both select the transport profile.
    config.tests.as_ref().map_err(Clone::clone)?;
    let profiles = config.profiles.as_ref().map_err(Clone::clone)?;
    let base = format!("curl-{flow}");
    let mut name = base.clone();
    for n in 2.. {
        if profiles.as_ref().is_none_or(|p| p.value(&name).is_none()) {
            break;
        }
        name = format!("{base}-{n}");
    }
    let mut settings = profile
        .as_object()
        .ok_or("missing recorded profile")?
        .clone();
    settings.shift_remove("default");
    let value = serde_json::to_string(&settings).map_err(|e| e.to_string())?;
    add_profile(config, edits, &name, &value)?;
    Ok(name)
}

/// The configuration of a new project for a recording: its name and profile, no tests. The
/// think time variables are left out: the import adds them as it does to an open project.
fn new_config(plan: &serde_json::Value) -> Result<String, Error> {
    let mut plan = plan.clone();
    for profile in plan["profiles"]
        .as_object_mut()
        .into_iter()
        .flat_map(|p| p.values_mut())
    {
        if let Some(profile) = profile.as_object_mut() {
            profile.shift_remove("variables");
        }
    }
    Ok(bt_codegen::project_config(&bt_codegen::ir::decode(&plan)?)?)
}

/// Checks the flow ID and its module before the recorder starts listening.
pub fn recording_flow_id(root: &Path, flow: &str) -> Result<String, Error> {
    let flow = super::flow_id(flow)?;
    if root
        .join(format!("flows/{flow}.ts"))
        .symlink_metadata()
        .is_ok()
    {
        let starter = std::fs::read_to_string(root.join(bt_plan::typescript::MANIFEST))
            .is_ok_and(|text| bt_codegen::starter::untouched(root, &text));
        check_module(root, &flow, starter)?;
    }
    Ok(flow)
}

fn check_module(root: &Path, flow: &str, starter: bool) -> Result<(), String> {
    let relative = format!("flows/{flow}.ts");
    if root.join(&relative).symlink_metadata().is_ok()
        && !(starter && relative == bt_codegen::starter::FLOW_FILE)
    {
        return Err(format!(
            "the project already has {relative}; choose another flow id"
        ));
    }
    Ok(())
}

/// Adds a recording to the TypeScript project of `config_path` as the module
/// `flows/<flow>.ts`; with `new`, to a new project whose configuration is not there yet.
pub fn import(
    source: Source,
    config_path: &Path,
    flow: &str,
    new: bool,
) -> Result<ProjectImported, Error> {
    let config_name = config_path.display().to_string();
    let root = config_path.parent().ok_or("the project has no folder")?;
    let relative = format!("flows/{flow}.ts");
    let module_file = root.join(&relative);
    let manifest = bt_plan::typescript::MANIFEST;
    // An open project: its configuration, and whether it is the untouched starter, whose
    // example the recording replaces.
    let original = if new {
        None
    } else {
        Some(
            std::fs::read_to_string(config_path)
                .map_err(|e| format!("cannot read {config_name}: {e}"))?,
        )
    };
    let starter = original
        .as_deref()
        .is_some_and(|text| bt_codegen::starter::untouched(root, text));
    let starter_path = root.join(bt_codegen::starter::FLOW_FILE);
    check_module(root, flow, starter)?;
    let text = match &original {
        Some(text) if starter => Some(bt_codegen::starter::without_example(text)?),
        Some(text) => Some(text.clone()),
        None => None,
    };
    // Read before the recording, so a configuration that does not parse fails first.
    let read = text.as_deref().map(Config::read).transpose()?;
    let store = crate::recorded::dir_for(config_path);
    let selected_base =
        matches!(&source, Source::Har { options, .. } if options.base_url.is_some());
    let curl_into = !new && matches!(source, Source::Curl { .. });
    let mut recording: Recording = record(source, &store, project_ids(config_path, root))?;
    let (text, config) = match (text, read) {
        (Some(text), Some(read)) => (text, read),
        _ => {
            let text = new_config(&recording.plan)?;
            let read = Config::read(&text)?;
            (text, read)
        }
    };
    let (mut base, mut redirects) = config
        .profile
        .as_ref()
        .map(|p| profile_http(&p.object))
        .unwrap_or((None, false));
    // A profile without HTTP settings (a new, empty project) takes the recording's address,
    // so the flow's requests keep their paths.
    let mut edits = Edits::default();
    let recorded_base = super::default_profile(&recording.plan)
        .and_then(|p| p["http"]["baseUrl"].as_str())
        .unwrap_or_default()
        .to_owned();
    let mut test_profile = None;
    if curl_into
        && let Some(profile) = super::default_profile(&recording.plan)
        && profile["http"].as_object().is_some_and(|http| {
            http.keys()
                .any(|k| !matches!(k.as_str(), "baseUrl" | "followRedirects"))
        })
    {
        let name = add_curl_profile(&config, &mut edits, flow, profile).map_err(|e| {
            format!(
                "cannot add the curl transport profile: {e}; import with --out to keep its settings"
            )
        })?;
        recording.body["profile"] = name.clone().into();
        test_profile = Some(name);
        base = Some(recorded_base.clone());
        redirects = super::follows_redirects(&recording.plan);
    } else if let Ok(profile) = &config.profile
        && profile.object.value("http").is_none()
        && !recorded_base.is_empty()
    {
        redirects = super::follows_redirects(&recording.plan);
        let follow = if redirects {
            ", followRedirects: true"
        } else {
            ""
        };
        edits.insert(profile.object.add(&format!(
            "http: {{ baseUrl: {}{follow} }}",
            quote(&recorded_base)
        )));
        recording.notes.push(format!(
            "the profile `{}` had no address; it now sends to {recorded_base}",
            profile.name
        ));
        base = Some(recorded_base.clone());
    }
    if selected_base
        && !recorded_base.is_empty()
        && base.as_deref().map(|url| url.trim_end_matches('/')) != Some(&recorded_base)
    {
        recording.body["overrides"]["http"]["baseUrl"] = serde_json::json!(recorded_base);
        base = Some(recorded_base);
    }
    recording.adapt(base, redirects);

    let export = bt_codegen::identifier(flow, &config.names);
    let mut writes: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    recording.uploads(root, flow, &mut writes)?;
    let mut plan = recording.plan.clone();
    plan["flows"] = serde_json::json!({ flow: recording.body });
    let module = bt_codegen::flow_module(&bt_codegen::ir::decode(&plan)?, &export)?;
    let mut notes = std::mem::take(&mut recording.notes);
    recording.recordings(&store, &mut writes)?;
    writes.push((
        module_file.clone(),
        format!(
            "// Imported from {}.\n{module}",
            bt_codegen::comment_text(&recording.origin)
        )
        .into_bytes(),
    ));

    // The edits of the configuration, each at a position of `text`.
    edits.insert(config.add_import(&format!("import {{ {export} }} from \"./flows/{flow}\";")));
    let mut test = None;
    match &config.tests {
        Ok(tests) => {
            let mut name = flow.to_owned();
            for n in 2.. {
                if tests.value(&name).is_none() {
                    break;
                }
                name = format!("{flow}-{n}");
            }
            edits.insert(tests.add_test(&text, &name, &export, test_profile.as_deref()));
            test = Some(name);
        }
        Err(why) => notes.push(format!("{manifest} was not changed to run the flow: {why}. Add a test that runs it to `tests` in `defineProject`, for example `{}: {{ duration: \"1m\", flows: [{{ flow: {export}, loops: 1 }}] }}`; until then Validate does not run it", property(flow))),
    }
    let variables = &recording.converted.variables;
    if !variables.is_empty() {
        let list = || {
            variables
                .iter()
                .map(|(n, v)| format!("{}: {}", property(n), quote(v)))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let added = config.profile.as_ref().map_err(Clone::clone).and_then(|profile| {
            let name = &profile.name;
            match (profile.object.value("variables"), profile.object.value_start("variables")) {
                (Some(code), Some(start)) => {
                    let existing = inner(code, "the profile's `variables`")?.shifted(start);
                    let fresh: Vec<&(String, String)> = variables.iter().filter(|(n, _)| existing.value(n).is_none()).collect();
                    for (n, _) in variables.iter().filter(|(n, _)| existing.value(n).is_some()) {
                        notes.push(format!("the profile `{name}` already defines `{n}` ({}); it was kept, so the recorded think time is not used for it", existing.value(n).unwrap_or_default().trim()));
                    }
                    for (n, v) in &fresh {
                        edits.insert(existing.add(&format!("{}: {}", property(n), quote(v))));
                    }
                    Ok((name, profile.count, fresh.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>()))
                }
                _ => {
                    edits.insert(profile.object.add(&format!("variables: {{ {} }}", list())));
                    Ok((name, profile.count, variables.iter().map(|(n, _)| n.clone()).collect()))
                }
            }
        });
        match added {
            // A new project's profile is the recording's: the converter's note says it all.
            Ok(_) if new => {}
            Ok((name, count, added)) if !added.is_empty() => {
                let list: Vec<String> = added.iter().map(|n| format!("`{n}`")).collect();
                notes.push(format!("think time variables {} added to the variables of profile `{name}`{}", list.join(", "), if count > 1 { "; the project's other profiles do not define them, add them there to run with those" } else { "" }));
            }
            Ok(_) => {}
            Err(why) => notes.push(format!("the flow uses think time variables, but {manifest} was not changed for them: {why}. Add `variables: {{ {} }}` to the profile you run with", list())),
        }
    }
    let edited = edits.apply(&text)?;
    if new {
        // The configuration last: when a file before it cannot be written, there is no project.
        writes.push((config_path.to_path_buf(), edited.clone().into_bytes()));
    }

    let starter_code = bt_codegen::starter::flow()?;
    if starter {
        if std::fs::read_to_string(&starter_path).ok().as_deref() != Some(starter_code)
            || std::fs::read_to_string(config_path).ok() != original
        {
            return Err("starter project changed during import".into());
        }
        std::fs::remove_file(&starter_path).map_err(|e| e.to_string())?;
    }
    let restore_starter = || {
        if starter {
            let _ = write_all(&[(starter_path.clone(), starter_code.as_bytes().to_vec())]);
        }
    };
    let written = write_all(&writes).inspect_err(|_| restore_starter())?;
    // An open project's configuration last; when it cannot be written, or the project no
    // longer reads, the project is put back as it was.
    let undo = |written: super::Written, why: String| {
        if let Some(original) = &original {
            let _ = std::fs::write(config_path, original);
        }
        written.undo();
        restore_starter();
        Err(why.into())
    };
    if !new && let Err(e) = std::fs::write(config_path, &edited) {
        return undo(
            written,
            format!("cannot write {config_name}: {e}; nothing was imported"),
        );
    }
    if let Err(diagnostics) = bt_plan::typescript::prepare(config_path) {
        let list: Vec<String> = diagnostics.iter().map(ToString::to_string).collect();
        return undo(
            written,
            format!(
                "the project would not read after the import ({}); nothing was imported",
                list.join("; ")
            ),
        );
    }
    notes.push(match (test, new) {
        (Some(test), true) => format!("a new project with the flow `{export}` ({relative}), run by the test `{test}`; Validate runs it once"),
        (Some(test), false) => format!("added as flow `{export}` ({relative}), imported in {manifest} and run by the new test `{test}`; Validate runs it once"),
        (None, _) => format!("added as flow `{export}` ({relative}) and imported in {manifest}"),
    });
    let converted = &recording.converted;
    Ok(ProjectImported {
        path: module_file.to_string_lossy().into_owned(),
        flow: flow.to_owned(),
        requests: converted.requests,
        transactions: converted.transactions,
        notes,
    })
}
