use bt_codegen::config::{Config, Edits};
use bt_plan::ts_syntax::{property, quote};
use serde::Serialize;
use std::{fs, io::Write, path::PathBuf, sync::Mutex};

#[derive(Serialize)]
pub struct Imported {
    path: PathBuf,
    notes: Vec<String>,
    tests: Vec<String>,
}

#[tauri::command(async)]
pub fn k6_import(
    checker: tauri::State<crate::check::Checker>,
    path: Option<PathBuf>,
    text: Option<String>,
    manifest: PathBuf,
    progress: crate::ImportChannel,
) -> Result<Imported, String> {
    let notify = crate::import_notifier(progress);
    let progress = bt_import::ImportProgress(&notify);
    let engine = crate::engine();
    import(path, text, manifest, progress, |plan, buffers| {
        checker.test_names(&engine, plan, buffers)
    })
}

/// `test_names` gives the names of the tests a configuration resolves to
/// (`bt_check::test_names`); Studio asks the engine for them.
fn import(
    path: Option<PathBuf>,
    text: Option<String>,
    manifest: PathBuf,
    progress: bt_import::ImportProgress<'_>,
    test_names: impl Fn(&std::path::Path, bt_plan::Buffers) -> Result<Vec<String>, String>,
) -> Result<Imported, String> {
    // Imports from different Studio windows can target the same manifest.
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = manifest.parent().ok_or("Missing project directory")?;
    let read =
        |p: &std::path::Path| fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()));
    let original = read(&manifest)?;
    let script = match (&path, text) {
        (Some(path), None) => read(path)?,
        (None, Some(text)) if !text.trim().is_empty() => text,
        _ => return Err("Choose a k6 script or paste one".into()),
    };
    let config = Config::read(&original)?;
    let tests = config.tests.as_ref().map_err(Clone::clone)?;
    let stem = path
        .as_deref()
        .and_then(std::path::Path::file_stem)
        .and_then(|s| s.to_str())
        .unwrap_or("script");
    let base = bt_codegen::identifier(&format!("k6-{stem}"), &Default::default());
    let folder = root.join("flows");
    if folder.exists()
        && !folder
            .canonicalize()
            .map_err(|e| e.to_string())?
            .starts_with(root.canonicalize().map_err(|e| e.to_string())?)
    {
        return Err("The flows directory is outside the project".into());
    }
    let mut taken = config.names.clone();
    taken.extend(
        script
            .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$')
            .map(str::to_owned),
    );
    let export = loop {
        let name = bt_codegen::identifier(&base, &taken);
        taken.insert(name.clone());
        if !folder
            .join(format!("{name}.ts"))
            .try_exists()
            .map_err(|e| e.to_string())?
        {
            break name;
        }
    };
    let module = folder.join(format!("{export}.ts"));
    progress.stage("Converting k6 script");
    let mut converted =
        bt_import::k6::convert_project_with_traces(&script, &export, crate::ask_traceparent)
            .map_err(|e| e.join("\n"))?;
    let preview_config = converted.config.take().expect("project entry");
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let entry = scratch.path().join("breaktest.config.ts");
    let preview = bt_plan::Buffers::from([
        (
            scratch.path().join(format!("flows/{export}.ts")),
            converted.source.clone(),
        ),
        (entry.clone(), preview_config.clone()),
    ]);
    progress.stage("Checking k6 scenarios");
    let scenarios = test_names(&entry, preview)?;
    if scenarios.is_empty() {
        return Err("The k6 script defines no scenarios".into());
    }
    // Literal workloads are editable in the project's tests. Keep parameterized
    // tests in their module when copying them would freeze their current values.
    let generated = Config::read(&preview_config)?;
    let mut edits = Edits::default();
    let workloads = bt_codegen::identifier(&format!("{export}Workloads"), &taken);
    let literal = if let Ok(tests) = generated.tests
        && let Some(import) = generated
            .imports
            .iter()
            .find(|i| i.source.starts_with("./flows/"))
        && generated
            .names
            .iter()
            .all(|n| n == "defineProject" || !config.names.contains(n))
        && scenarios.iter().all(|name| tests.value(name).is_some())
    {
        edits.insert(config.add_import(&preview_config[import.span.clone()]));
        Some(tests)
    } else {
        converted = bt_import::k6::convert_module(&script, &export).map_err(|e| e.join("\n"))?;
        edits.insert(config.add_import(&format!(
            "import {{ k6Workloads as {workloads} }} from \"./flows/{export}\";"
        )));
        None
    };
    let indent = tests.indent.as_deref().unwrap_or("    ");
    let mut members = Vec::new();
    let mut added = Vec::new();
    let mut names = tests
        .members
        .iter()
        .map(|m| m.key.clone())
        .collect::<std::collections::BTreeSet<_>>();
    progress.count("Adding k6 scenarios", 0, scenarios.len());
    for scenario in &scenarios {
        let base = if scenario == "default" {
            export.clone()
        } else {
            format!("{export}-{scenario}")
        };
        let mut name = base.clone();
        for n in 2.. {
            if names.insert(name.clone()) {
                break;
            }
            name = format!("{base}-{n}");
        }
        let value = match &literal {
            Some(tests) => tests
                .value(scenario)
                .unwrap()
                .replace("\n    ", &format!("\n{indent}")),
            None => format!("{workloads}[{}]", quote(scenario)),
        };
        members.push(format!("{}: {value}", property(&name)));
        added.push(name);
        progress.count("Adding k6 scenarios", added.len(), scenarios.len());
    }
    edits.insert(tests.add(&members.join(&format!(",\n{indent}"))));
    let updated = edits.apply(&original)?;
    let buffers = bt_plan::Buffers::from([
        (manifest.clone(), updated.clone()),
        (module.clone(), converted.source.clone()),
    ]);
    progress.stage("Validating the project");
    bt_plan::typescript::prepare_buffers(&manifest, buffers).map_err(|issues| {
        issues
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    progress.stage("Writing project files");
    let mut staged = tempfile::NamedTempFile::new_in(root).map_err(|e| e.to_string())?;
    staged
        .as_file()
        .set_permissions(
            fs::metadata(&manifest)
                .map_err(|e| e.to_string())?
                .permissions(),
        )
        .map_err(|e| e.to_string())?;
    staged
        .write_all(updated.as_bytes())
        .map_err(|e| e.to_string())?;
    let written =
        bt_import::har_project::write_all(&[(module.clone(), converted.source.into_bytes())])
            .map_err(|e| e.to_string())?;
    let commit = || {
        if read(&manifest)? != original {
            return Err("The project changed during import".into());
        }
        staged.persist(&manifest).map_err(|e| e.to_string())?;
        Ok(())
    };
    if let Err(error) = commit() {
        written.undo();
        return Err(error);
    }
    Ok(Imported {
        path: module,
        tests: added,
        notes: converted.notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imports_pasted_scripts_without_a_source_file() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = bt_codegen::starter::create(dir.path(), "sample").unwrap();
        let events = std::cell::RefCell::new(Vec::new());
        let paste = |text: &str| {
            import(
                None,
                Some(text.to_owned()),
                manifest.clone(),
                bt_import::ImportProgress(&|stage, done, total| {
                    events.borrow_mut().push((stage, done, total))
                }),
                bt_check::test_names,
            )
        };
        let original = fs::read_to_string(&manifest).unwrap();
        assert!(paste("  \n ").is_err());
        assert!(paste("export default function(").is_err());
        assert_eq!(fs::read_to_string(&manifest).unwrap(), original);
        let script = "import http from 'k6/http'; export default function () { http.get('https://example.test/'); }";
        let first = paste(script).unwrap();
        assert_eq!(first.tests, ["k6Script"]);
        assert!(events.borrow().contains(&("Adding k6 scenarios", 1, 1)));
        assert!(
            fs::read_to_string(&first.path)
                .unwrap()
                .contains("https://example.test/")
        );
        let second = paste(script).unwrap();
        assert_ne!(first.path, second.path);
        assert_ne!(first.tests, second.tests);
    }

    #[test]
    fn imports_single_iteration_with_shared_headers_and_parallel_requests() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = bt_codegen::starter::create(dir.path(), "example").unwrap();
        let script = dir.path().join("benchmark.js");
        fs::write(&script, "import http from 'k6/http'; export let options={vus:1,iterations:1,batch:100,batchPerHost:100}; const headers={Accept:'text/plain'}; export default function(){http.batch([{method:'GET',url:'/a',params:{headers}},{method:'POST',url:'/b',body:'data'}]);}").unwrap();
        let imported = import(
            Some(script),
            None,
            manifest.clone(),
            bt_import::ImportProgress::SILENT,
            bt_check::test_names,
        )
        .unwrap();
        let code = fs::read_to_string(imported.path).unwrap();
        assert!(code.contains(r#""Accept":'text/plain'"#));
        assert!(code.contains("await vu.parallel("));
        assert!(code.contains("concurrency: 100"));
        assert!(
            !code.contains("k6Workloads") && !code.contains("__tests"),
            "{code}"
        );
        let config = fs::read_to_string(&manifest).unwrap();
        assert!(
            config.contains("flow: k6Benchmark") && config.contains("loops: 1"),
            "{config}"
        );
        let (_, resolved) = bt_check::project(&manifest, Default::default(), &Default::default());
        let plan = resolved.unwrap().plan.unwrap();
        let run = &plan.tests["k6Benchmark"].flows[0];
        assert_eq!(run.loops, Some(1));
        assert_eq!(run.stages[0].users, Some(1));
    }

    #[test]
    fn computed_settings_stay_live_and_invalid_workloads_leave_the_project_alone() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = bt_codegen::starter::create(dir.path(), "sample").unwrap();
        let path = dir.path().join("shop.js");
        fs::write(&path, "export const options = {vus: Number(__ENV.USERS || 1), duration: '5m'}; export default function() {}").unwrap();
        import(
            Some(path.clone()),
            None,
            manifest.clone(),
            bt_import::ImportProgress::SILENT,
            bt_check::test_names,
        )
        .unwrap();
        let inputs = std::collections::BTreeMap::from([("USERS".into(), "7".into())]);
        let (_, resolved) = bt_check::project(&manifest, Default::default(), &inputs);
        let plan = resolved.unwrap().plan.unwrap();
        assert_eq!(plan.tests["k6Shop"].flows[0].stages[0].users, Some(7));
        let original = fs::read_to_string(&manifest).unwrap();
        fs::write(
            &path,
            "export const options = {vus: 3, iterations: 2}; export default function() {}",
        )
        .unwrap();
        let error = import(
            Some(path),
            None,
            manifest.clone(),
            bt_import::ImportProgress::SILENT,
            bt_check::test_names,
        )
        .err()
        .unwrap();
        assert!(error.contains("iterations"), "{error}");
        assert_eq!(fs::read_to_string(&manifest).unwrap(), original);
    }

    #[test]
    fn adds_scenarios_and_reimports_without_replacing_files() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = dir.path().join("breaktest.config.ts");
        fs::write(&manifest, "import { defineProject } from 'breaktest';\nexport default defineProject({name:'Open project', tests:{}});").unwrap();
        let path = dir.path().join("load.js");
        fs::write(&path,"import http from 'k6/http'; export const options={scenarios:{browse:{executor:'constant-vus',vus:3,duration:'5m'}}}; export default function(){http.get('https://example.test');}").unwrap();
        let import = || {
            import(
                Some(path.clone()),
                None,
                manifest.clone(),
                bt_import::ImportProgress::SILENT,
                bt_check::test_names,
            )
        };
        let first = import().unwrap();
        let second = import().unwrap();
        assert_ne!(first.path, second.path);
        let (_, resolved) = bt_check::project(&manifest, Default::default(), &Default::default());
        let plan = resolved.unwrap().plan.unwrap();
        assert_eq!(plan.name, "Open project");
        assert_eq!(plan.tests.len(), 2);
        assert_eq!(plan.flows.len(), 2);
        let original = fs::read_to_string(&manifest).unwrap();
        fs::write(&path, "import ws from 'k6/ws'; export default function(){}").unwrap();
        assert!(import().is_err());
        assert_eq!(fs::read_to_string(&manifest).unwrap(), original);
    }

    #[test]
    fn imports_a_browser_script_as_a_browser_flow_with_its_report() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = bt_codegen::starter::create(dir.path(), "example").unwrap();
        let script = dir.path().join("journey.js");
        fs::write(
            &script,
            "import { browser } from 'k6/browser';\nimport { group, sleep } from 'k6';\nexport const options = { scenarios: { ui: { executor: 'per-vu-iterations', vus: 2, iterations: 3, options: { browser: { type: 'chromium' } } } }, blockHostnames: ['*.tracker.example.test'] };\nexport default async function () {\n  const page = await browser.newPage();\n  await group('Home', async () => { await page.goto('https://shop.example.test/'); });\n  sleep(1);\n  await page.screenshot({ path: 'home.png' });\n  await page.close();\n}\n",
        )
        .unwrap();
        let imported = import(
            Some(script),
            None,
            manifest.clone(),
            bt_import::ImportProgress::SILENT,
            bt_check::test_names,
        )
        .unwrap();
        assert_eq!(imported.tests, ["k6Journey-ui"]);
        let code = fs::read_to_string(&imported.path).unwrap();
        assert!(
            code.contains("await vu.page()") && code.contains("await vu.transaction('Home'"),
            "{code}"
        );
        assert!(
            imported
                .notes
                .iter()
                .any(|n| n.starts_with("warning (line 8): screenshot()")),
            "{:?}",
            imported.notes
        );
        assert!(
            imported.notes.iter().any(|n| n.starts_with("info")),
            "{:?}",
            imported.notes
        );
        let (_, resolved) = bt_check::project(&manifest, Default::default(), &Default::default());
        let plan = resolved.unwrap().plan.unwrap();
        let run = &plan.tests["k6Journey-ui"].flows[0];
        assert_eq!(run.loops, Some(3));
        assert_eq!(run.stages[0].users, Some(2));
        let flow = &plan.flows[&run.flow];
        assert_eq!(flow.browser, Some(true));
        let block = flow
            .overrides
            .as_ref()
            .and_then(|o| o.browser.block.clone())
            .unwrap();
        assert_eq!(block, vec!["*.tracker.example.test".to_owned()]);
    }

    #[test]
    fn imports_a_browser_script_whose_init_code_makes_custom_metrics() {
        // k6's init code runs where Studio evaluates the module for its test names: a
        // module-level `new Trend(...)` and data made at load must not stop the import.
        let dir = tempfile::tempdir().unwrap();
        let manifest = bt_codegen::starter::create(dir.path(), "example").unwrap();
        let script = dir.path().join("timers.js");
        fs::write(
            &script,
            "import { browser } from 'k6/browser';\nimport { Trend } from 'k6/metrics';\nimport { SharedArray } from 'k6/data';\nconst rows = new SharedArray('rows', () => []);\nconst startTimes = {};\nexport const pages = new Trend('pages', true);\nexport function start(name) { startTimes[name] = Date.now(); }\nexport function end(name) { pages.add(Date.now() - startTimes[name], { page: name }); }\nexport const options = { scenarios: { portal: { executor: 'per-vu-iterations', vus: 1, iterations: 1, options: { browser: { type: 'chromium' } } } } };\nexport default async function () {\n  const page = await browser.newPage();\n  start('home');\n  await page.goto('https://portal.example.test/');\n  end('home');\n  console.log(rows.length);\n}\n",
        )
        .unwrap();
        let imported = import(
            Some(script),
            None,
            manifest.clone(),
            bt_import::ImportProgress::SILENT,
            bt_check::test_names,
        )
        .unwrap();
        let code = fs::read_to_string(&imported.path).unwrap();
        assert!(code.contains("pages.add(vu, "), "{code}");
        assert!(code.contains("vu.state.startTimes[name]"), "{code}");
        let (_, resolved) = bt_check::project(&manifest, Default::default(), &Default::default());
        let plan = resolved.unwrap().plan.unwrap();
        assert!(
            plan.tests.contains_key("k6Timers-portal"),
            "{:?}",
            plan.tests.keys()
        );
    }
}
