//! A Playwright test, chosen as a file or pasted, as browser flows of the open project: a
//! module `flows/<id>.ts` with a flow per test, and a test in the configuration that runs each
//! of them once with one user.
use bt_codegen::config::{Config, Edits};
use bt_plan::ts_syntax::property;
use serde::Serialize;
use std::{fs, io::Write, path::PathBuf, sync::Mutex};

#[derive(Serialize)]
pub struct Imported {
    path: PathBuf,
    notes: Vec<String>,
}

/// `path` is a spec file, or `text` a pasted script; `manifest` the open project.
#[tauri::command(async)]
pub fn playwright_import(
    path: Option<PathBuf>,
    text: Option<String>,
    manifest: PathBuf,
    progress: crate::ImportChannel,
) -> Result<Imported, String> {
    let notify = crate::import_notifier(progress);
    let progress = bt_import::ImportProgress(&notify);
    let (script, stem) = match (path, text) {
        (Some(path), _) => {
            let script =
                fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("script");
            let stem = name.split('.').next().unwrap_or("script").to_owned();
            (script, stem)
        }
        (None, Some(text)) if !text.trim().is_empty() => (text, String::new()),
        _ => return Err("Choose a Playwright test or paste one".into()),
    };
    import(&script, &stem, manifest, progress)
}

fn import(
    script: &str,
    stem: &str,
    manifest: PathBuf,
    progress: bt_import::ImportProgress<'_>,
) -> Result<Imported, String> {
    // Imports from different Studio windows can target the same manifest.
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = manifest.parent().ok_or("Missing project directory")?;
    let read =
        |p: &std::path::Path| fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()));
    let original = read(&manifest)?;
    let config = Config::read(&original)?;
    let tests = config.tests.as_ref().map_err(Clone::clone)?;
    let base = if stem.is_empty() {
        "playwright".to_owned()
    } else {
        format!("playwright-{stem}")
    };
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
    let id = loop {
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
    let module = folder.join(format!("{id}.ts"));
    progress.stage("Converting Playwright tests");
    let converted =
        bt_import::playwright::convert_script_with_traces(script, &taken, crate::ask_traceparent)
            .map_err(|e| e.join("\n"))?;
    let exports: Vec<&str> = converted.flows.iter().map(|f| f.export.as_str()).collect();
    let mut edits = Edits::default();
    edits.insert(config.add_import(&format!(
        "import {{ {} }} from \"./flows/{id}\";",
        exports.join(", ")
    )));
    let total = converted.flows.len();
    progress.count("Preparing browser flows", 0, total);
    let mut runs = Vec::new();
    for (i, flow) in converted.flows.iter().enumerate() {
        if flow.run {
            runs.push(format!(
                "{{ flow: {}, loops: 1, stages: [{{ users: 1 }}] }}",
                flow.export
            ));
        }
        progress.count("Preparing browser flows", i + 1, total);
    }
    if !runs.is_empty() {
        let names: std::collections::BTreeSet<_> =
            tests.members.iter().map(|m| m.key.clone()).collect();
        let mut name = id.clone();
        for n in 2.. {
            if !names.contains(&name) {
                break;
            }
            name = format!("{id}-{n}");
        }
        edits.insert(tests.add(&format!(
            "{}: {{ duration: \"10m\", flows: [{}] }}",
            property(&name),
            runs.join(", ")
        )));
    }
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
    let written = bt_import::har_project::write_all(&[(
        module.clone(),
        converted.source.clone().into_bytes(),
    )])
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
        notes: converted.notes(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: &str = "import { test, expect } from '@playwright/test';\n\ntest.describe('Shop', () => {\n  test('checkout', async ({ page }) => {\n    await page.goto('https://shop.example.test/');\n    await test.step('Cart', async () => {\n      await page.getByRole('button', { name: 'Add to cart' }).click();\n      await expect(page.locator('#cart-count')).toHaveText('1');\n    });\n    await page.screenshot({ path: 'cart.png' });\n  });\n  test.skip('later', async ({ page }) => {});\n});\n";

    #[test]
    fn a_file_and_a_pasted_script_become_flows_and_a_test_of_the_project() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = bt_codegen::starter::create(dir.path(), "example").unwrap();
        let spec = dir.path().join("shop.spec.ts");
        fs::write(&spec, SPEC).unwrap();
        let file = playwright_import(
            Some(spec),
            None,
            manifest.clone(),
            tauri::ipc::Channel::new(|_| Ok(())),
        )
        .unwrap();
        assert!(
            file.path.ends_with("flows/playwrightShop.ts"),
            "{:?}",
            file.path
        );
        let code = fs::read_to_string(&file.path).unwrap();
        assert!(
            code.contains("const page = await vu.page();")
                && code.contains("await vu.transaction('Cart'")
                && code.contains("await expect(page.locator('#cart-count')).toHaveText('1');"),
            "{code}"
        );
        assert!(
            file.notes
                .iter()
                .any(|n| n.starts_with("warning (line 10): screenshot()")),
            "{:?}",
            file.notes
        );
        // The same script pasted: a module of its own, with names of its own.
        let pasted = playwright_import(
            None,
            Some(SPEC.into()),
            manifest.clone(),
            tauri::ipc::Channel::new(|_| Ok(())),
        )
        .unwrap();
        assert!(
            pasted.path.ends_with("flows/playwright.ts"),
            "{:?}",
            pasted.path
        );
        let (_, resolved) = bt_check::project(&manifest, Default::default(), &Default::default());
        let plan = resolved.unwrap().plan.unwrap();
        let run = &plan.tests["playwrightShop"].flows;
        assert_eq!(run.len(), 1, "the skipped test runs in no test");
        assert_eq!(run[0].loops, Some(1));
        assert_eq!(plan.flows[&run[0].flow].browser, Some(true));
        assert_eq!(plan.tests["playwright"].flows.len(), 1);
    }

    #[test]
    fn a_script_without_tests_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = bt_codegen::starter::create(dir.path(), "example").unwrap();
        let original = fs::read_to_string(&manifest).unwrap();
        assert!(
            playwright_import(
                None,
                Some("const a = 1;".into()),
                manifest.clone(),
                tauri::ipc::Channel::new(|_| Ok(()))
            )
            .is_err()
        );
        assert!(
            playwright_import(
                None,
                Some("  ".into()),
                manifest.clone(),
                tauri::ipc::Channel::new(|_| Ok(()))
            )
            .is_err()
        );
        assert_eq!(fs::read_to_string(&manifest).unwrap(), original);
    }
}
