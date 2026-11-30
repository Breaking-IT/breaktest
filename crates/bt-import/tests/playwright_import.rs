//! Playwright tests converted into bt projects: specs and a project folder against their
//! expected output and report (`tests/fixtures/playwright`; `BT_UPDATE_GOLDEN=1` rewrites
//! them), each project written and checked as `bt check` does, and one mapping per test.
use bt_import::playwright;
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/playwright")
}

/// The project written and evaluated as `bt check` does: its configuration, offline.
fn check(project: &playwright::Project) {
    let dir = bt_test_support::TestDir::new("playwright");
    let out = dir.join("project");
    for (relative, source) in &project.files {
        let path = out.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, source).unwrap();
    }
    let all = || {
        project
            .files
            .iter()
            .map(|(p, s)| format!("// ==> {}\n{s}", p.display()))
            .collect::<String>()
    };
    let manifest = out.join("breaktest.config.ts");
    let prepared =
        bt_plan::typescript::prepare(&manifest).unwrap_or_else(|e| panic!("{e:?}\n{}", all()));
    let script = format!(
        "process.stdout.write(eval({}));",
        serde_json::to_string(&prepared.evaluation_script()).unwrap()
    );
    let output = std::process::Command::new("node")
        .arg("-e")
        .arg(script)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stderr),
        all()
    );
    let resolved = prepared
        .resolve(&String::from_utf8(output.stdout).unwrap())
        .unwrap();
    assert!(
        !resolved.has_errors(),
        "{:?}\n{}",
        resolved.diagnostics,
        all()
    );
}

fn golden(name: &str, input: &Path) -> playwright::Project {
    let project = playwright::convert_path(input).unwrap_or_else(|e| panic!("{name}: {e}"));
    let dir = fixtures();
    let expected_ts = dir.join(format!("{name}.expected.ts"));
    let expected_report = dir.join(format!("{name}.expected.txt"));
    let files: String = project
        .files
        .iter()
        .map(|(p, s)| format!("// ==> {}\n{s}", p.display()))
        .collect::<Vec<_>>()
        .join("\n");
    let report: String = project.notes().iter().map(|n| format!("{n}\n")).collect();
    if std::env::var("BT_UPDATE_GOLDEN").as_deref() == Ok("1") {
        std::fs::write(&expected_ts, &files).unwrap();
        std::fs::write(&expected_report, &report).unwrap();
    }
    assert_eq!(
        files,
        std::fs::read_to_string(&expected_ts).unwrap(),
        "{name}: the output differs from {}",
        expected_ts.display()
    );
    assert_eq!(
        report,
        std::fs::read_to_string(&expected_report).unwrap(),
        "{name}: the report differs from {}",
        expected_report.display()
    );
    check(&project);
    project
}

fn module<'p>(project: &'p playwright::Project, suffix: &str) -> &'p str {
    &project
        .files
        .iter()
        .find(|(p, _)| p.to_string_lossy().ends_with(suffix))
        .unwrap_or_else(|| panic!("no {suffix}"))
        .1
}

#[test]
fn a_shop_spec_with_describe_hooks_steps_and_expects() {
    let project = golden("shop", &fixtures().join("shop.spec.ts"));
    let flows = module(&project, "shop.spec.ts");
    for part in [
        "export const checkout = flow({",
        "name: \"Shop › checkout\",",
        "const page = await vu.page();",
        // beforeEach first, test.step as a transaction.
        "await page.goto(`${BASE_URL}/`);\n  await page.waitForFunction(() => /Shop/.test(document.title));",
        "await vu.transaction('Login', async () => {",
        "await page.waitForURL(/\\/account/);",
        "await page.getByRole('heading', { name: 'Your account' }).waitFor();",
        "await page.locator('#cart-count').filter({ hasText: /^\\s*1\\s*$/ }).waitFor();",
        "filter({ hasText: /\\$42\\.00/ }).waitFor({ timeout: 10000 });",
        "await page.locator('.spinner').waitFor({ state: \"hidden\" });",
        "if (!/ORD-\\d+/.test(await page.getByTestId('order-id').inputValue())) throw new Error(",
        "await page.locator('.order-line').nth(1).waitFor({ state: \"attached\" });",
        "if (!title.includes('Order')) throw new Error(",
        "timeout: \"15s\",",
        "locale: 'nl-NL',",
    ] {
        assert!(flows.contains(part), "{part}\n{flows}");
    }
    assert!(
        !flows.contains("page.close()") && !flows.contains("@playwright/test"),
        "{flows}"
    );
    // The skipped test is a flow no test runs.
    let config = module(&project, "breaktest.config.ts");
    assert!(
        config.contains("{ flow: checkout,") && !config.contains("{ flow: wishlist,"),
        "{config}"
    );
    assert!(
        project
            .flows
            .iter()
            .any(|f| f.flow.export == "wishlist" && !f.flow.run)
    );
}

#[test]
fn an_api_login_is_a_bt_request_and_a_cookie_copy() {
    let project = golden("api-login", &fixtures().join("api-login.spec.ts"));
    let flows = module(&project, "api-login.spec.ts");
    for part in [
        "const login = await vu.post('https://shop.example.test/api/login', {\n    json: { user: 'alice@example.test', password: 'not-a-real-secret' },\n  });\n  await vu.cookiesToBrowser();",
        "if (!login.ok) throw new Error(",
        "await vu.get('https://shop.example.test/api/health', { query: { verbose: 'true' } });",
        "if (!health.ok) throw new Error(",
        "if (health.status !== 200) throw new Error(",
        "await page.goto(env(\"BASE_URL\", 'https://shop.example.test/account'));",
        "import { flow, env } from \"breaktest\";",
    ] {
        assert!(flows.contains(part), "{part}\n{flows}");
    }
    assert!(!flows.contains("context.close()"), "{flows}");
}

#[test]
fn a_project_with_page_objects_projects_and_a_setup() {
    let project = golden("project", &fixtures().join("project"));
    let config = module(&project, "breaktest.config.ts");
    for part in [
        "import { defineProject, env } from \"breaktest\";",
        "import { list, detail } from \"./flows/tests/orders.spec\";",
        "import { authenticate } from \"./flows/tests/auth.setup\";",
        "http: { baseUrl: env(\"BASE_URL\", 'https://shop.example.test') },",
        "chromium: {\n      default: true,",
        "isMobile: true,",
        "setup: [authenticate],",
        "profile: \"mobile\",",
    ] {
        assert!(config.contains(part), "{part}\n{config}");
    }
    let page = module(&project, "flows/pages/login-page.ts");
    assert!(
        page.contains("type Page = Playwright.Page;")
            && page.contains(
                "await this.page.getByRole('heading', { name: 'Your account' }).waitFor();"
            ),
        "{page}"
    );
    let orders = module(&project, "orders.spec.ts");
    assert!(
        orders.contains("const baseURL = env(\"BASE_URL\", 'https://shop.example.test');")
            && orders
                .contains("await page.getByRole('button', { name: 'Sign out' }).click();\n});"),
        "{orders}"
    );
    // A single spec of the folder takes the configuration above it.
    let one = playwright::convert_path(&fixtures().join("project/tests/orders.spec.ts")).unwrap();
    assert!(module(&one, "breaktest.config.ts").contains("baseUrl"));
    check(&one);
}

#[test]
fn what_has_no_counterpart_is_a_todo() {
    let project = golden("unsupported", &fixtures().join("unsupported.spec.ts"));
    let flows = module(&project, "unsupported.spec.ts");
    assert!(flows.matches("TODO(bt import)").count() >= 6, "{flows}");
    assert!(
        project
            .report
            .iter()
            .any(|f| f.level == playwright::Level::Warning)
    );
}

#[test]
fn a_pasted_script_is_one_module() {
    let module = playwright::convert_script(
        "import { test, expect } from '@playwright/test';\ntest('home', async ({ page }) => {\n  await page.goto('https://shop.example.test/');\n  await expect(page.getByText('Welcome')).toBeVisible();\n});\n",
        &["home".to_owned()].into(),
    )
    .unwrap();
    assert_eq!(module.flows[0].export, "home2");
    assert!(
        module
            .source
            .contains("await page.getByText('Welcome').waitFor();"),
        "{}",
        module.source
    );
    assert!(playwright::convert_script("const a = 1;", &Default::default()).is_err());
}

#[test]
fn an_existing_folder_is_not_replaced() {
    let dir = bt_test_support::TestDir::new("playwright-out");
    std::fs::create_dir_all(dir.join("out")).unwrap();
    assert!(playwright::import(&fixtures().join("shop.spec.ts"), &dir.join("out")).is_err());
    let (config, project) =
        playwright::import(&fixtures().join("shop.spec.ts"), &dir.join("new")).unwrap();
    assert!(config.is_file() && dir.join("new/flows/shop.spec.ts").is_file());
    assert_eq!(project.flows.len(), 3);
}
