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
        "import { flow, expect } from \"breaktest\";",
        // beforeEach first, test.step as a transaction, expect as it was.
        "await page.goto(`${BASE_URL}/`);\n  await expect(page).toHaveTitle(/Shop/);",
        "await vu.transaction('Login', async () => {",
        "await expect(page.locator('#cart-count')).toHaveText('1');",
        "await expect(page.getByTestId('total')).toContainText('$42.00', { timeout: 10000 });",
        "await expect(page.locator('.spinner')).not.toBeVisible();",
        "expect(title).toContain('Order');",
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
        "expect(login.ok).toBeTruthy();",
        "await vu.get('https://shop.example.test/api/health', { query: { verbose: 'true' } });",
        "await expect(health).toBeOK();",
        "expect(health.status).toBe(200);",
        "await page.goto(env(\"BASE_URL\", 'https://shop.example.test/account'));",
        "import { flow, expect, env } from \"breaktest\";",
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
            && page.contains("import { expect } from \"breaktest\";")
            && page.contains(
                "await expect(this.page.getByRole('heading', { name: 'Your account' })).toBeVisible();"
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
            .contains("await expect(page.getByText('Welcome')).toBeVisible();"),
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

const SPEC: &str = "import { test, expect } from '@playwright/test';\nimport { home } from '../shared-pages/home';\ntest('opens', async ({ page }) => {\n  await home(page);\n  await expect(page).toHaveTitle(/Shop/);\n});\n";

/// A configuration whose `testDir` is outside its folder, given relatively or absolutely: the
/// specs and the modules they import are converted into `flows/` and the originals stay as they
/// were.
#[test]
fn a_shared_test_directory_is_converted_inside_the_project_and_left_alone() {
    for absolute in [false, true] {
        let dir = bt_test_support::TestDir::new("playwright-shared");
        let repo = dir.join("repo");
        for folder in ["pw", "shared-tests", "shared-pages"] {
            std::fs::create_dir_all(repo.join(folder)).unwrap();
        }
        let test_dir = if absolute {
            repo.join("shared-tests").display().to_string()
        } else {
            "../shared-tests".into()
        };
        std::fs::write(
            repo.join("pw/playwright.config.ts"),
            format!("export default {{ testDir: {test_dir:?} }};\n"),
        )
        .unwrap();
        std::fs::write(repo.join("shared-tests/a.spec.ts"), SPEC).unwrap();
        let page = "import type { Page } from '@playwright/test';\nexport async function home(page: Page) { await page.goto('/'); }\n";
        std::fs::write(repo.join("shared-pages/home.ts"), page).unwrap();
        let (_, project) = playwright::import(&repo.join("pw"), &dir.join("out")).unwrap();
        let files: Vec<String> = project
            .files
            .iter()
            .map(|(p, _)| p.display().to_string())
            .collect();
        assert_eq!(
            files,
            [
                "breaktest.config.ts",
                "flows/shared-tests/a.spec.ts",
                "flows/shared-pages/home.ts"
            ],
            "absolute: {absolute}"
        );
        assert!(dir.join("out/flows/shared-tests/a.spec.ts").is_file());
        assert!(dir.join("out/flows/shared-pages/home.ts").is_file());
        assert_eq!(
            std::fs::read_to_string(repo.join("shared-tests/a.spec.ts")).unwrap(),
            SPEC
        );
        assert_eq!(
            std::fs::read_to_string(repo.join("shared-pages/home.ts")).unwrap(),
            page
        );
        check(&project);
    }
}

/// Two sources that would be one file of the project: nothing is written.
#[test]
fn sources_that_convert_to_the_same_file_are_refused_before_writing() {
    let dir = bt_test_support::TestDir::new("playwright-collision");
    let tests = dir.join("tests");
    std::fs::create_dir_all(&tests).unwrap();
    let body = "import { test } from '@playwright/test';\ntest('t', async ({ page }) => { await page.goto('/'); });\n";
    std::fs::write(tests.join("a.spec.js"), body).unwrap();
    std::fs::write(tests.join("a.spec.ts"), body.replace("'t'", "'u'")).unwrap();
    let error = playwright::import(&tests, &dir.join("out")).unwrap_err();
    assert!(error.contains("flows/a.spec.ts"), "{error}");
    assert!(!dir.join("out").exists());
}

/// A project with a test directory of its own finds its tests there, with its own matcher.
#[test]
fn each_project_finds_its_tests_in_its_own_directory() {
    let dir = bt_test_support::TestDir::new("playwright-projects");
    let root = dir.join("pw");
    for folder in ["tests", "mobile"] {
        std::fs::create_dir_all(root.join(folder)).unwrap();
    }
    std::fs::write(
        root.join("playwright.config.ts"),
        "export default {\n  testDir: './tests',\n  projects: [\n    { name: 'desktop' },\n    { name: 'mobile', testDir: './mobile', testMatch: '**/*.mobile.ts', use: { isMobile: true } },\n  ],\n};\n",
    )
    .unwrap();
    let spec = |title: &str| {
        format!(
            "import {{ test }} from '@playwright/test';\ntest('{title}', async ({{ page }}) => {{ await page.goto('/'); }});\n"
        )
    };
    std::fs::write(root.join("tests/home.spec.ts"), spec("home")).unwrap();
    std::fs::write(root.join("mobile/menu.mobile.ts"), spec("menu")).unwrap();
    // Not a mobile test by the project's matcher.
    std::fs::write(root.join("mobile/other.spec.ts"), spec("other")).unwrap();
    let project = playwright::convert_path(&root).unwrap();
    let config = module(&project, "breaktest.config.ts");
    let test = |name: &str| {
        let start = config
            .find(&format!("    {name}: {{\n      duration"))
            .unwrap_or_else(|| panic!("no test {name}\n{config}"));
        let end = config[start..].find("\n    },").unwrap() + start;
        config[start..end].to_owned()
    };
    assert!(
        test("desktop").contains("{ flow: home,") && !test("desktop").contains("menu"),
        "{config}"
    );
    assert!(
        test("mobile").contains("{ flow: menu,") && !test("mobile").contains("home"),
        "{config}"
    );
    assert!(!config.contains("other"), "{config}");
    check(&project);
}

/// `test.only` and `test.describe.only`: as in Playwright, only the focused tests run, and the
/// report says so.
#[test]
fn focused_tests_alone_run() {
    let dir = bt_test_support::TestDir::new("playwright-only");
    std::fs::write(
        dir.join("focus.spec.ts"),
        "import { test } from '@playwright/test';\n\
         test('plain', async ({ page }) => { await page.goto('/a'); });\n\
         test.only('chosen', async ({ page }) => { await page.goto('/b'); });\n\
         test.describe.only('Group', () => {\n\
           test('first', async ({ page }) => { await page.goto('/c'); });\n\
           test('second', async ({ page }) => { await page.goto('/d'); });\n\
         });\n\
         test.describe('Other', () => {\n\
           test('third', async ({ page }) => { await page.goto('/e'); });\n\
         });\n\
         test.describe.only('Narrowed', () => {\n\
           test('left out', async ({ page }) => { await page.goto('/f'); });\n\
           test.only('kept', async ({ page }) => { await page.goto('/g'); });\n\
         });\n",
    )
    .unwrap();
    let project = playwright::convert_path(&dir.join("focus.spec.ts")).unwrap();
    let runs: Vec<(&str, bool)> = project
        .flows
        .iter()
        .map(|f| (f.flow.name.as_str(), f.flow.run))
        .collect();
    assert_eq!(
        runs,
        [
            ("plain", false),
            ("chosen", true),
            ("Group › first", true),
            ("Group › second", true),
            ("Other › third", false),
            ("Narrowed › left out", false),
            ("Narrowed › kept", true),
        ]
    );
    assert!(
        project
            .notes()
            .iter()
            .any(|n| n.starts_with("warning: test.only") && n.contains("3 other test(s)")),
        "{:?}",
        project.notes()
    );
    let config = module(&project, "breaktest.config.ts");
    assert!(
        !config.contains("{ flow: plain,") && config.contains("{ flow: chosen,"),
        "{config}"
    );
    check(&project);
    // A pasted script keeps its focus too.
    let pasted = playwright::convert_script(
        "import { test } from '@playwright/test';\ntest('a', async ({ page }) => {});\ntest.only('b', async ({ page }) => {});\n",
        &Default::default(),
    )
    .unwrap();
    assert_eq!(
        pasted.flows.iter().map(|f| f.run).collect::<Vec<_>>(),
        [false, true]
    );
}

/// Playwright 1.65's description-only `test.skip('why')`, `test.fixme('why')` and
/// `test.fail('why')`: a description is no condition, and no test is declared. In a test,
/// skip and fixme end the iteration; in a file or describe block, they skip every test there.
#[test]
fn a_description_alone_skips_and_is_no_condition() {
    let dir = bt_test_support::TestDir::new("playwright-describe-skip");
    std::fs::write(
        dir.join("skips.spec.ts"),
        "import { test } from '@playwright/test';\n\
         test('plain', async ({ page }) => {\n\
           test.skip('not ready');\n\
           await page.goto('/a');\n\
         });\n\
         test('later', async ({ page }) => {\n\
           test.fixme(`broken on staging`);\n\
           test.fail('known bug');\n\
           test.slow('big page');\n\
           await page.goto('/b');\n\
         });\n\
         test('checked', async ({ page, browserName }) => {\n\
           test.skip(browserName === 'webkit', 'not on webkit');\n\
           await page.goto('/c');\n\
         });\n\
         test.describe('Parked', () => {\n\
           test.skip('waiting for the new checkout');\n\
           test('pay', async ({ page }) => { await page.goto('/pay'); });\n\
         });\n",
    )
    .unwrap();
    let project = playwright::convert_path(&dir.join("skips.spec.ts")).unwrap();
    let flows = module(&project, "skips.spec.ts");
    for line in [
        "  vu.stop(\"iteration\");\n  await page.goto('/a');",
        "  vu.stop(\"iteration\");\n  await page.goto('/b');",
        "if (browserName === 'webkit') vu.stop(\"iteration\");",
    ] {
        assert!(flows.contains(line), "{line}\n{flows}");
    }
    for gone in ["test.fail", "test.slow", "test.skip('waiting", "TODO"] {
        assert!(!flows.contains(gone), "{gone}\n{flows}");
    }
    let runs: Vec<(&str, bool)> = project
        .flows
        .iter()
        .map(|f| (f.flow.name.as_str(), f.flow.run))
        .collect();
    assert_eq!(
        runs,
        [
            ("plain", true),
            ("later", true),
            ("checked", true),
            ("Parked › pay", false)
        ]
    );
    let notes = project.notes();
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("warning") && n.contains("test.fail() in a test")),
        "{notes:?}"
    );
    assert!(
        notes
            .iter()
            .any(|n| n.contains("test.skip('…') skips every test of its scope")),
        "{notes:?}"
    );
    check(&project);
}

#[test]
fn traceparent_is_removed_only_from_playwright_request_headers() {
    let source = r#"import { test } from '@playwright/test';
test('traced', async ({ request }) => {
    await request.post('/login', {headers: {traceparent: 'recorded', Accept: '*/*'}, data: {traceparent: 'body'}});
});"#;
    let code = playwright::convert_script_with_traces(source, &Default::default(), || {
        bt_import::Traceparent::Remove
    })
    .unwrap()
    .source;
    assert!(
        !code.contains("'recorded'") && code.contains("'body'") && code.contains("Accept"),
        "{code}"
    );
}
