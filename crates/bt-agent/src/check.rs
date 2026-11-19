//! Configuration diagnostics shared by the CLI, agent and Studio.
use bt_plan::{Buffers, Diagnostic, Loaded, Severity};
use std::{collections::BTreeMap, path::Path};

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
    let evaluated =
        bt_engine::script::evaluate_project(&project.evaluation_script_with_inputs(inputs))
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
    let dir = bt_recorder::recorded::dir_for(&project.root.join(&project.entry));
    let status = bt_recorder::recorded::status(&dir, &uses.ids);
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
