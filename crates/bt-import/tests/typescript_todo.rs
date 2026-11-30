//! What TypeScript cannot say as the JMX did never stops an import: it is written as code that
//! runs, or left out, with a `TODO(bt import)` or `REVIEW(bt import)` comment where it stood and
//! an entry in the report. Every result checks clean.

use bt_codegen::Status;
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// A new folder with the fixture and the data files it names, and the project imported from it.
fn import(
    name: &str,
) -> (
    bt_test_support::TestDir,
    PathBuf,
    String,
    bt_import::Imported,
) {
    // Tests run at once and may import the same fixture: each import has a folder of its own.
    static IMPORTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = IMPORTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = bt_test_support::TestDir::new(&format!("import-todo-{n}"));
    std::fs::copy(fixture(name), dir.join(name)).unwrap();
    std::fs::copy(fixture("customers.csv"), dir.join("customers.csv")).unwrap();
    let out = dir.join("project");
    let imported = bt_import::import_typescript(&dir.join(name), &out)
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    let source = project_text(&out);
    (dir, out, source, imported)
}

/// The flow modules of a project, by path, in order.
fn flow_modules(project: &Path) -> Vec<(PathBuf, String)> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(project.join("flows"))
        .map(|dir| dir.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    files.sort();
    files
        .into_iter()
        .filter(|path| path.extension().is_some_and(|e| e == "ts"))
        .map(|path| {
            let text = std::fs::read_to_string(&path).unwrap();
            (path, text)
        })
        .collect()
}

/// The project file and its modules as one text.
fn project_text(project: &Path) -> String {
    let mut text = std::fs::read_to_string(project.join("breaktest.config.ts")).unwrap();
    for (_, module) in flow_modules(project) {
        text.push_str(&module);
    }
    text
}

fn errors(project: &Path) -> Vec<String> {
    bt_plan::check(project)
        .diagnostics
        .iter()
        .filter(|d| d.severity == bt_plan::Severity::Error)
        .map(|d| d.to_string())
        .collect()
}

#[test]
fn script_elements_and_other_jmeter_controls_become_typescript_that_checks_clean() {
    let (_dir, out, source, imported) = import("untranslated.jmx");
    assert_eq!(errors(&out), Vec::<String>::new(), "{source}");

    // The JSR223 sampler keeps its name and place: a transaction that fails, and the flow goes on.
    assert!(source.contains("    // TODO(bt import): translate the JSR223 sampler \"Compute totals\" (groovy, 4 lines) from scripts/compute_totals-"), "{source}");
    assert!(source.contains("    await vu.transaction(\"Compute totals\", async () => {\n        throw new Error(\"not translated: the JSR223 sampler \\\"Compute totals\\\""), "{source}");
    assert!(
        source.contains("    }).catch((error: unknown) => vu.log.warn(String(error)));\n"),
        "{source}"
    );
    // Pre- and post-processor scripts: a comment at their request, the original kept.
    let login = source.find("await vu.post(\"/login\"").unwrap();
    let sign = source.find("// TODO(bt import): translate the JSR223 pre-processor \"Sign\" (groovy, 2 lines) from scripts/sign-").unwrap();
    let keep = source.find("// TODO(bt import): translate the JSR223 post-processor \"Keep token\" (groovy, 1 line) from scripts/keep_token-").unwrap();
    assert!(sign < login && keep < login, "{source}");
    for script in &imported.report.scripts {
        assert!(out.join(&script.file).is_file(), "{} is kept", script.file);
        assert!(
            source.contains(&script.file),
            "{} is named in the TypeScript",
            script.file
        );
    }
    // The plan's stand-ins (`fail("script not translated yet")`) are not written.
    assert!(
        !std::fs::read_dir(out.join("scripts")).unwrap().any(|e| e
            .unwrap()
            .path()
            .extension()
            .is_some_and(|x| x == "js"))
    );

    // What TypeScript can say exactly is written as such.
    assert!(source.contains("const customersRows = csv(\"data/customers.csv\", { variables: [\"email\", \"plan\"], header: true });"), "{source}");
    assert!(
        source.contains("    Object.assign(vu.vars, customersRows.next(vu));"),
        "{source}"
    );
    assert!(out.join("data/customers.csv").is_file());
    assert!(
        source.contains("        const value = last === undefined || last + 1 > 3 ? 1 : last + 1;"),
        "{source}"
    );
    assert!(
        source.contains("        vu.vars.page = String(value).padStart(3, \"0\");"),
        "{source}"
    );
    assert!(
        source.contains("await vu.sleep(\"10ms\");"),
        "the Constant Timer: {source}"
    );
    assert!(
        source.contains(
            "    for (const item of [vu.vars.id ?? []].flat()) {\n        vu.vars.item = item;"
        ),
        "{source}"
    );
    assert!(
        source.contains("    while (String(vu.vars.state) !== \"done\") {"),
        "{source}"
    );
    // Disabled elements are left out, with a comment where they stood.
    assert!(
        source.contains(
            "    // REVIEW(bt import): left out: HTTPSamplerProxy \"Old page\", disabled\n"
        ),
        "{source}"
    );
    assert!(
        source.contains(
            "    // REVIEW(bt import): left out: ConstantTimer \"Old think\", disabled\n"
        ),
        "{source}"
    );
    assert!(
        source
            .lines()
            .any(|l| l.trim_start().starts_with("// await vu.get(") && l.contains("/old")),
        "{source}"
    );
    assert!(source.contains("{ // bt:off"), "{source}");

    // The report lists every marked place, and so does import-report.json.
    let manual: Vec<(&str, Status)> = imported
        .report
        .manual
        .iter()
        .map(|m| (m.element.as_str(), m.status))
        .collect();
    for expected in [
        ("ConstantTimer", Status::LeftOut),
        ("JSR223PreProcessor", Status::Todo),
        ("JSR223PostProcessor", Status::Todo),
        ("JSR223Sampler", Status::Todo),
        ("HTTPSamplerProxy", Status::LeftOut),
    ] {
        assert!(manual.contains(&expected), "{expected:?} in {manual:?}");
    }
    assert_eq!(manual.len(), 5, "{manual:?}");
    assert_eq!(
        source.matches("(bt import)").count(),
        manual.len(),
        "one comment per entry: {source}"
    );
    let sampler = imported
        .report
        .manual
        .iter()
        .find(|m| m.element == "JSR223Sampler")
        .unwrap();
    assert_eq!(sampler.path, "Users");
    assert_eq!(
        imported
            .report
            .manual
            .iter()
            .find(|m| m.element == "JSR223PreProcessor")
            .unwrap()
            .path,
        "Users / Sign in / request \"Login\""
    );
    let written: serde_json::Value =
        serde_json::from_slice(&std::fs::read(out.join("import-report.json")).unwrap()).unwrap();
    assert_eq!(written["manual"].as_array().unwrap().len(), 5);
    assert_eq!(written["manual"][0]["status"], "leftOut");
    assert!(
        imported.report.summary().ends_with(
            "in the TypeScript: 3 TODO, 0 approximated, 2 left out (search for \"(bt import)\")"
        ),
        "{}",
        imported.report.summary()
    );
}

/// Studio finds and replaces the script markers by their exact text (script-translate.ts); its
/// tests run on this import's output, kept as a fixture there.
#[test]
fn studios_translation_fixture_is_this_imports_output() {
    let (_dir, out, _, _) = import("untranslated.jmx");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/studio/tests/fixtures/untranslated.flow.ts");
    let kept = std::fs::read_to_string(&fixture).unwrap_or_default();
    let modules = flow_modules(&out);
    let (path, module) = modules
        .iter()
        .find(|(_, text)| text.contains("TODO(bt import): translate"))
        .expect("the flow with the markers");
    assert!(
        &kept == module,
        "the markers changed: copy {} to {}",
        path.display(),
        fixture.display()
    );
}

/// Every JMX fixture of the importer becomes a project that checks clean.
#[test]
fn every_fixture_imports_into_a_project_without_errors() {
    for name in [
        "assertions.jmx",
        "classic.jmx",
        "controllers.jmx",
        "data.jmx",
        "extractors.jmx",
        "throughput.jmx",
        "workloads.jmx",
        "untranslated.jmx",
        "sample_timing.jmx",
    ] {
        let (_dir, out, source, imported) = import(name);
        assert_eq!(errors(&out), Vec::<String>::new(), "{name}\n{source}");
        assert_eq!(
            source.matches("(bt import)").count(),
            imported.report.manual.len(),
            "{name}: one comment per entry\n{source}"
        );
    }
    // An included plan alone has no thread group: nothing to convert, and the error says so.
    let parent = bt_test_support::TestDir::new("import-todo-included");
    let dir = parent.join("project");
    let error = bt_import::import_typescript(&fixture("included.jmx"), &dir)
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("has no enabled thread group"), "{error}");
    assert!(!dir.exists());
}

/// Controls the converter turns into plan steps the printer writes with TypeScript of its own:
/// each one checks clean, and what differs is marked.
#[test]
fn plan_steps_without_a_typescript_call_are_written_or_marked() {
    let plan = serde_json::json!({"version": 3, "name": "Steps",
        "shared": {"transactions": {
            "a": {"steps": [{"call": "b"}]},
            "b": {"steps": [{"call": "a"}, {"request": {"path": "/b"}}]},
        }},
        "flows": {"main": {"steps": [
            {"counter": {"variable": "n", "start": 1, "step": 2, "perUser": false}},
            {"counter": {"variable": "m", "start": 0, "step": 1, "perUser": true, "resetEachIteration": true}},
            {"random": {"variable": "r", "min": 1, "max": 6, "format": "00", "seed": 7}},
            {"forEach": {"in": ["x", "y"], "as": "v", "steps": [{"stop": "next"}, {"request": {"path": "/v/${v}"}}]}},
            {"repeat": {"count": 2, "steps": [{"transaction": {"name": "T", "steps": [{"stop": "loop"}]}}]}},
            {"stop": "next"},
            {"timeBox": {"for": "2s", "steps": [{"request": {"path": "/tick"}}]}},
            {"choose": {"by": "roundRobin", "options": [{"steps": [{"request": {"path": "/one"}}]}, {"steps": [{"request": {"path": "/two"}}]}]}},
            {"choose": {"by": "switch", "value": "${which}", "options": [{"when": "a", "steps": []}, {"when": "default", "default": true, "steps": [{"request": {"path": "/d"}}]}]}},
            {"percent": {"of": 25, "steps": [{"request": {"path": "/sometimes"}}]}},
            {"once": [{"request": {"path": "/first"}}]},
            {"throttle": {"rate": "30/min", "scope": "user"}},
            {"throttle": "120/min"},
            {"recordSample": {"name": "Fake", "status": 500, "responseTimeMs": 20, "successful": false}},
            {"background": {"name": "Poll", "onIterationEnd": "cancel", "steps": [{"request": {"path": "/poll"}}]}},
            {"retry": {"times": 2, "wait": "1s", "steps": [{"request": {"path": "/flaky"}}]}},
            {"transaction": {"name": "Paced", "pacing": "3s", "steps": [{"request": {"path": "/paced"}}]}},
            {"endIfFailed": "iteration"},
            {"if": {"condition": "${__groovy(foo.bar())}", "then": [{"request": {"path": "/never"}}]}},
            {"set": {"id": "${uuid()}", "when": "${time()}", "odd": "${nope(1)}", "day": "${time(yyyy-MM-dd)}", "code": "${randomString(4,ab)}", "sep": "a${char(30)}"}},
            {"call": "a"},
        ]}},
    });
    let emitted =
        bt_codegen::emit_project(&bt_codegen::ir::decode(&plan).unwrap(), &Default::default())
            .unwrap();
    let source = &emitted.source;
    let dir = bt_test_support::TestDir::new("import-todo-steps");
    std::fs::write(dir.join("breaktest.config.ts"), source).unwrap();
    assert_eq!(errors(&dir), Vec::<String>::new(), "{source}");
    for expected in [
        "const nCounter: { value?: number } = {};",
        "const kept = vu.state[\"counter m 1\"] as [number, number] | undefined;",
        "vu.vars.r = String(1 + Math.floor(Math.random() * 6)).padStart(2, \"0\");",
        "for (const item of [\"x\", \"y\"]) {",
        "        continue;\n",
        "for (const until = Date.now() + 2000; Date.now() < until; ) {",
        "% 2;",
        "const value = String(vu.vars.which);",
        "const choice = found < 0 ? 1 : found;",
        "if (Math.random() * 100 < 25) {",
        "if (vu.state[\"once 3\"] === undefined) {",
        "if (wait > 0) await vu.sleep(`${Math.ceil(wait)}ms`);",
        "vu.sample(\"Fake\", 20, false, { status: 500 });",
        "await vu.background({ key: \"Poll\", onIterationEnd: \"cancel\" }, async (vu) => {",
        "await vu.retry({ times: 2, wait: \"1s\" }, async () => {",
        "const rest = 3000 - (Date.now() - started);",
        "if (false) {",
        "vu.vars.id = crypto.randomUUID();",
        "vu.vars.when = String(Date.now());",
        "vu.vars.day = format(undefined, \"yyyy-MM-dd\");",
        "vu.vars.sep = `a${String.fromCharCode(30)}`;",
        "vu.vars.code = Array.from({ length: 4 }, () => \"ab\".charAt(Math.floor(Math.random() * \"ab\".length))).join(\"\");",
        "vu.vars.odd = untranslated(\"${nope(1)}\");",
        "function untranslated(what: string): string {",
        "    vu.stop(\"iteration\");\n",
    ] {
        assert!(source.contains(expected), "{expected}\n{source}");
    }
    let marked = |element: &str, status: Status| {
        emitted
            .manual
            .iter()
            .filter(|m| m.element == element && m.status == status)
            .count()
    };
    assert_eq!(
        marked("counter", Status::Approximated),
        1,
        "a shared counter is shared per runtime"
    );
    assert_eq!(marked("random", Status::Approximated), 1, "the seed");
    assert_eq!(
        marked("stop", Status::Todo),
        1,
        "a break cannot leave the transaction's callback"
    );
    assert_eq!(marked("timeBox", Status::Approximated), 1);
    assert_eq!(marked("throttle", Status::LeftOut), 1, "a shared rate");
    assert_eq!(marked("recordSample", Status::Approximated), 0);
    assert_eq!(marked("endIfFailed", Status::Todo), 1);
    assert_eq!(marked("if", Status::Todo), 1);
    assert_eq!(marked("function", Status::Todo), 1);
    assert_eq!(marked("call", Status::LeftOut), 1, "b calls back to a");
    assert_eq!(emitted.manual.len(), 9, "{:#?}", emitted.manual);
    assert!(
        source.contains("// TODO(bt import): translate `${nope(1)}`"),
        "the place that uses it says so: {source}"
    );
}

/// A post-processor that only sets its sample's response time, latency and status code becomes
/// the request's `after` with `sample.setDuration`, `setLatency` and `setStatus`; one that does
/// more is left to translate by hand, and the report says which setters to use.
#[test]
fn a_post_processor_that_sets_the_sample_timing_becomes_after_setters() {
    let (_dir, out, source, imported) = import("sample_timing.jmx");
    assert_eq!(errors(&out), Vec::<String>::new(), "{source}");

    let report = source.find("await vu.get(\"/report\"").unwrap();
    let export = source.find("await vu.get(\"/export\"").unwrap();
    let translated = &source[report..export];
    for line in [
        "// The JSR223PostProcessor \"Server timing\" (groovy), translated by the import.",
        "let server = Number(vars.get(\"serverMs\"));",
        "sample.setDuration(server);",
        "sample.setLatency(Math.min(received.latency, server));",
        "sample.setStatus(203);",
    ] {
        assert!(translated.contains(line), "{line}\n{translated}");
    }
    assert!(
        translated.contains("after(received, sample) {"),
        "{translated}"
    );
    assert!(
        !source.contains("\"Server timing\" (groovy, "),
        "no TODO: {source}"
    );

    // The other one: the usual TODO, and the original kept.
    assert!(source.contains("// TODO(bt import): translate the JSR223 post-processor \"Queue time\" (groovy, 3 lines) from scripts/queue_time-"), "{source}");
    assert_eq!(imported.report.scripts.len(), 1);
    let queue = imported
        .report
        .review
        .iter()
        .find(|note| note.path.ends_with("Queue time"))
        .unwrap();
    assert!(
        queue
            .reason
            .contains("`sample.setDuration`, `setLatency` and `setStatus` do in `after`"),
        "{}",
        queue.reason
    );
    assert!(
        !imported
            .report
            .review
            .iter()
            .any(|note| note.path.ends_with("Server timing")),
        "{:?}",
        imported.report.review
    );
}
