//! Project checks shared by `bt check`, the MCP server and Studio: the static diagnostics of
//! a project's files, then its configuration evaluated (in V8, by `bt-engine`) and resolved to
//! plan data. Flow bodies never run.
use bt_plan::{Buffers, Diagnostic, Loaded, Severity};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// Checks the project at `path` with unsaved editor `buffers` and the configuration `inputs`
/// (`--param`). Gives the static check, and the resolved project when the configuration
/// evaluated; its diagnostics are not yet in the first.
pub fn project(
    path: &Path,
    buffers: Buffers,
    inputs: &BTreeMap<String, String>,
) -> (Loaded, Option<Loaded>) {
    if !bt_plan::typescript::is_typescript(path) {
        return (bt_plan::check_buffers(path, buffers), None);
    }
    static CACHE: std::sync::LazyLock<std::sync::Mutex<bt_plan::typescript::ModuleCache>> =
        std::sync::LazyLock::new(Default::default);
    let prepared = {
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        bt_plan::typescript::prepare_cached(path, buffers, Some(&mut cache))
    };
    let project = match prepared {
        Ok(project) => project,
        Err(diagnostics) => {
            let mut loaded = Loaded::empty_for(path);
            loaded.diagnostics = diagnostics;
            return (loaded, None);
        }
    };
    let mut checked = project.static_loaded();
    checked.diagnostics.extend(orphaned_recordings(&project));
    let evaluated = bt_engine::evaluate_project(&project.evaluation_script_with_inputs(inputs))
        .map_err(|error| {
            let mut d = Diagnostic {
                severity: Severity::Error,
                code: "ts-config",
                message: format!("configuration evaluation failed: {error}"),
                file: project.root.join(&project.entry),
                line: 0,
                column: 0,
                path: String::new(),
            };
            project.locate(&mut d);
            vec![d]
        });
    match evaluated.and_then(|json| project.resolve(&json)) {
        Ok(resolved) => {
            checked
                .diagnostics
                .extend(project.source_diagnostics(&resolved));
            (checked, Some(resolved))
        }
        Err(ds) => {
            checked.diagnostics.extend(ds);
            (checked, None)
        }
    }
}

/// Every diagnostic of the project at `path`, static and of its evaluated configuration.
pub fn diagnostics(path: &Path, buffers: Buffers) -> Vec<Diagnostic> {
    let (mut checked, resolved) = project(path, buffers, &BTreeMap::new());
    if let Some(resolved) = resolved {
        checked.diagnostics.extend(resolved.diagnostics);
    }
    checked.diagnostics
}

/// A warning for every recording in the project's store that no request names, when which
/// recordings the requests name is known without running the project. An id without a
/// recording is no problem: ids are also plain identities.
fn orphaned_recordings(project: &bt_plan::typescript::Project) -> Vec<bt_plan::Diagnostic> {
    let uses = project.recording_uses();
    if !uses.certain() {
        return vec![];
    }
    let dir = bt_import::recorded::dir_for(&project.root.join(&project.entry));
    let status = bt_import::recorded::status(&dir, &uses.ids);
    status
        .orphaned
        .iter()
        .map(|id| bt_plan::Diagnostic {
            severity: Severity::Warning,
            code: "orphaned-recording",
            message: format!("no request has the id `{id}`, so this recording is not used; delete it (Studio: Remove orphaned recordings) or give a request this id"),
            file: dir.join(format!("{id}.json")),
            line: 0,
            column: 0,
            path: String::new(),
        })
        .collect()
}

/// The parameter names `${param(...)}` reads in the plan data. Flow scripts are code, not
/// templates, and runtime secret bindings (`secret(name)`) are not parameters: they come from
/// `--secret` and are listed in [`Loaded::required_secrets`].
pub fn parameters(loaded: &Loaded) -> Vec<String> {
    use bt_plan::template::{Segment, parse};
    fn segments(items: &[Segment], out: &mut BTreeSet<String>) {
        for s in items {
            if let Segment::Call { name, arguments } = s {
                if name == "param"
                    && let Some(a) = arguments.first()
                {
                    out.insert(match a.as_slice() {
                        [Segment::Text(s)] => s.clone(),
                        _ => "<computed name>".into(),
                    });
                }
                for a in arguments {
                    segments(a, out);
                }
            }
        }
    }
    fn walk(v: &serde_json::Value, out: &mut BTreeSet<String>) {
        match v {
            serde_json::Value::String(s) => {
                if let Ok(parts) = parse(s) {
                    segments(&parts, out);
                }
            }
            serde_json::Value::Array(a) => {
                for v in a {
                    walk(v, out)
                }
            }
            serde_json::Value::Object(m) => {
                for v in m.values() {
                    walk(v, out)
                }
            }
            _ => {}
        }
    }
    let mut out = BTreeSet::new();
    let Some(mut plan) = loaded
        .plan
        .as_ref()
        .and_then(|plan| serde_json::to_value(plan).ok())
    else {
        return Vec::new();
    };
    // An inline script is the whole bundle, prelude included: code, not plan data.
    for flow in plan["flows"]
        .as_object_mut()
        .into_iter()
        .flat_map(|f| f.values_mut())
    {
        if let Some(flow) = flow.as_object_mut() {
            flow.remove("script");
        }
    }
    walk(&plan, &mut out);
    out.retain(|name| !name.starts_with(SECRET_PREFIX));
    out.into_iter().collect()
}

/// The parameter name a runtime secret binding is passed to the engine under.
pub const SECRET_PREFIX: &str = "__bt_secret_";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameters_leave_out_scripts_and_secret_bindings() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(bt_plan::typescript::MANIFEST),
            r#"import { defineProject, flow, secret } from 'breaktest';
export const main = flow({ name: 'Main' }, async vu => {
  // A template in code is not a parameter: ${param(inCode)}
  await vu.get('/');
});
export default defineProject({
  name: 'Parameters',
  secrets: ['TOKEN'],
  profiles: { local: { default: true, http: { baseUrl: 'http://localhost:1' },
    headers: { Authorization: 'Bearer ' + secret('TOKEN'), Region: '${param(region)}' } } },
  tests: { smoke: { duration: '1s', flows: [{ flow: main, loops: 1 }] } },
});
"#,
        )
        .unwrap();
        let (mut loaded, resolved) = project(dir.path(), Default::default(), &Default::default());
        let resolved = resolved.unwrap_or_else(|| panic!("{:?}", loaded.diagnostics));
        loaded.plan = resolved.plan;
        assert_eq!(parameters(&loaded), ["region"]);
        assert_eq!(resolved.required_secrets, ["TOKEN"]);
    }
}
