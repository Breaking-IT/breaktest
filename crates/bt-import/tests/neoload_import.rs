//! A NeoLoad project becomes a TypeScript project: each User Path a flow, by way of the
//! BreakTest JMX the JMX import converts.

use std::io::Write;
use std::path::{Path, PathBuf};

const REPOSITORY: &str = r#"<?xml version="1.1" encoding="UTF-8"?>
<!DOCTYPE repository [
  <!ELEMENT repository ANY>
]>
<repository>
<http-server uid="s" hostname="example.test" ssl="true" port="443"/>
<virtual-user uid="Shop" name="Shop flow" errorPolicy="GO_TO_NEXT_ITERATION">
  <thinktime-policy thinkTimeMode="MODE_RANGE_THINK_TIME" thinktimeRangeValue="25"/>
  <init-container><embedded-action>r1</embedded-action></init-container>
  <actions-container pacingMode="MODE_PACING_RANGE" pacingStart="10" pacingEnd="25">
    <weighted-embedded-action uid="t"/>
    <weighted-embedded-action uid="cart"/>
    <weighted-embedded-action uid="loop"/>
    <weighted-embedded-action uid="if"/>
    <weighted-embedded-action uid="while"/>
    <weighted-embedded-action uid="delay"/>
    <weighted-embedded-action uid="ws"/>
    <weighted-embedded-action uid="wsHello"/>
    <weighted-embedded-action uid="wsBye"/>
  </actions-container>
  <end-container><embedded-action>r3</embedded-action></end-container>
</virtual-user>
<virtual-user uid="Other" errorPolicy="STOP_AND_START">
  <actions-container pacingMode="MODE_PACING_SIMPLE" pacingValue="2.5"><weighted-embedded-action uid="cart"/><weighted-embedded-action uid="r3"/><weighted-embedded-action uid="sw"/><weighted-embedded-action uid="fork"/><weighted-embedded-action uid="try"/><weighted-embedded-action uid="upload"/><weighted-embedded-action uid="blob"/><weighted-embedded-action uid="api"/></actions-container>
</virtual-user>
<basic-logical-action-container uid="t" name="Browse"><weighted-embedded-action uid="p"/><weighted-embedded-action uid="js"/></basic-logical-action-container>
<basic-logical-action-container uid="cart" name="Cart"><weighted-embedded-action uid="r2"/></basic-logical-action-container>
<shared-element>cart</shared-element>
<http-page uid="p" name="Page" thinkTime="400"><embedded-action>r1</embedded-action><embedded-action>r2</embedded-action><embedded-action>r3</embedded-action></http-page>
<http-action uid="r1" serverUid="s" method="GET" path="/search/${term}" followRedirects="true">
  <parameter name="q" value="hello world"/>
  <variable-extractor name="token" regExp="token=(\w+)" extractType="5" defaultValue="none"/>
  <variable-extractor name="session" startsWithSimple="sid=&quot;" endsWithSimple="&quot;" extractType="0"/>
  <assertions><assertion-content name="OK" pattern="success"/><assertion-plugin-content name="Done" byXPath="false" pattern="done"/></assertions>
  <header name="Accept-Encoding" value="gzip, zstd, deflate"/><header name="X-Test" value="same"/><header name="Cookie" value="a=b"/>
</http-action>
<http-action uid="r2" serverUid="s" method="POST" path="/submit?pad=${200spaces}"><parameter name="name" value="a%20b" encodeValue="false"/><urlPostParameter name="lang" value="en us"/><header name="X-Test" value="same"/></http-action>
<http-action uid="r3" serverUid="s" method="POST" path="/json" recordedResponseCode="404"><binaryPostContentBase64>eyJoZWxsbyI6IndvcmxkIn0=</binaryPostContentBase64><header name="Content-Type" value="application/json"/><header name="X-Test" value="same"/></http-action>
<js-action uid="js" name="Script" filename="scripts/custom.js"/>
<loop-action uid="loop" name="Repeat" loop="2"><embedded-action>r4</embedded-action></loop-action>
<http-action uid="r4" serverUid="s" method="GET" path="/item/${Repeat_counter}"><header name="X-Test" value="same"/></http-action>
<if-action uid="if" name="Known"><conditions match-type="0"><condition operand1="${term}" operator="GREATER_THAN" operand2="4"/><condition operand1="${dice}" operator="LESSER_EQUAL" operand2="6"/></conditions><then-container><embedded-action>r1</embedded-action></then-container><else-container><embedded-action>r2</embedded-action></else-container></if-action>
<while-action uid="while" name="Spin"><conditions match-type="1"><condition operand1="" operand2="" operator="EQUALS"/></conditions></while-action>
<delay-action uid="delay" name="Wait" duration="1500"/>
<websocket-channel-action uid="ws" name="socket" serverUid="s" path="/ws" pushType="WEBSOCKET"><parameter name="hub" value="lobby"/><header name="Connection" value="Upgrade"/><header name="Upgrade" value="websocket"/><header name="Sec-WebSocket-Key" value="abc"/><header name="Origin" value="https://example.test"/></websocket-channel-action>
<websocket-action uid="wsHello" name="hello" websocket-channel-uid="ws" websocket-body-type="TEXT" synchronous-type="ASYNCHRONOUS"><binaryPostContentBase64>eyJoZWxsbyI6IiR7dGVybX0ifR4=</binaryPostContentBase64></websocket-action>
<websocket-action uid="wsBye" name="bye" websocket-channel-uid="ws" websocket-body-type="CLOSE" synchronous-type="ASYNCHRONOUS" status-code="1000"/>
<variable-constant name="term" constantValue="test"/>
<variable-constant name="200spaces" constantValue="  "/>
<variable-file name="users" filename="users.csv" useFirstLine="true"><column name="username" number="0"/></variable-file>
<variable-random-string name="rnd" min-lenght="5" max-lenght="5" policy="1"/>
<variable-random-number name="dice" min-value="1" max-value="6" policy="2"/>
<variable-random-uuid name="trace" isUpperCase="false" policy="1"/>
<variable-currentdate name="today" pattern="yyyy-MM-dd" inc-type="0" inc-value="0" policy="1"/>
<variable-currentdate name="nextWeek" pattern="yyyy-MM-dd" inc-type="3" inc-value="7" policy="1"/>
<variable-currentdate name="stamp" pattern="milliseconds since the UNIX epoch" inc-type="0" inc-value="0" policy="1"/>
<variable-currentdate name="earlier" pattern="milliseconds since the UNIX epoch" inc-type="2" inc-value="-2" policy="1"/>
<variable-currentdate name="quarter" pattern="yyyy-MM-01" inc-type="4" inc-value="3" policy="4"/>
<variable-currentdate name="zoned" pattern="yyyy-MM-dd'T'hh:mm:ssX':00'" inc-type="0" inc-value="0" policy="3"/>
<variable-password name="secret" password-value="IXmHtqkyq7fUBmWecmvRcg==" policy="1"/>
<variable-list name="address" policy="3"><column name="City" number="0"/><column name="State" number="1"/><column name="Zip" number="2"/><values>rO0ABXVyABRbW0xqYXZhLmxhbmcuU3RyaW5nOzJNCa2EMuRXAgAAeHAAAAAEdXIAE1tMamF2YS5sYW5nLlN0cmluZzut0lbn6R17RwIAAHhwAAAAA3QABkJvc3RvbnQAAk1BdAAFMDIxMzR1cQB+AAIAAAADdAALUmFuZG9tIExha2V0AAJXSXQABTUzMDc1dXEAfgACAAAAA3QADUJldmVybHkgSGlsbHN0AAJDQXQABTkwMjEwdXEAfgACAAAAA3QABEVjaG90AAJPUnQABTk3ODI2</values></variable-list>
<variable-shared-queue name="orders" policy="1"/>
<lg-host uid="s" name="a load generator that shares the server's uid"/>
<switch-container uid="sw" name="Size" condition="${dice}"><case-statement case-value="1" case-break="true"><weighted-embedded-action uid="r4"/></case-statement><case-statement case-value="2" case-break="true"><weighted-embedded-action uid="r2"/></case-statement><default-statement><weighted-embedded-action uid="delay"/></default-statement></switch-container>
<fork-action uid="fork" name="Background" copyVariables="false"><embedded-action>r4</embedded-action></fork-action>
<try-action uid="try" name="Attempt"><try-container><weighted-embedded-action uid="r2"/></try-container><catch-container><weighted-embedded-action uid="r3"/></catch-container></try-action>
<http-action uid="upload" serverUid="s" method="POST" path="/upload"><multiparts><multipart-string name="title" value="${today}"/><multipart-string name="at" value="${stamp}"/><multipart-string name="from" value="${earlier}"/><multipart-file name="doc" filename="report.docx" attachedFilename="variables/report.docx" contentType="application/octet-stream"/></multiparts></http-action>
<http-action uid="blob" serverUid="s" method="PUT" path="/blob"><binaryPostContentBase64>/wD+</binaryPostContentBase64><header name="Content-Type" value="application/octet-stream"/></http-action>
<http-action uid="api" serverUid="s" method="GET" path="/api/items">
  <variable-extractor name="firstId" extractType="4" jsonpath="$.items[0].id" regExp="(.*)" matchNumber="1" setDefaultValue="false" defaultValue="unused"/>
  <variable-extractor name="segment" extractType="3" xpath="MPD/S" regExp="&lt;S d=&quot;(\d+)&quot;" matchNumber="-1"/>
</http-action>
</repository>"#;

/// A ZIP of these files, in memory.
fn zipped(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (file, bytes) in files {
        zip.start_file(*file, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn write_zip(path: &Path, files: &[(&str, &[u8])]) {
    std::fs::write(path, zipped(files)).unwrap();
}

/// The configuration NeoLoad keeps in a project's `config.zip`.
fn config(repository: &str) -> Vec<u8> {
    zipped(&[
        ("repository.xml", repository.as_bytes()),
        (
            "scenario.xml",
            br#"<scenario><runtime-policy thinktimePolicy="0" thinktimeValue="250"/></scenario>"#,
        ),
    ])
}

const SCRIPT: &str = "var t = context.variableManager.getValue(\"token\");\nlogger.info(\"token \" + t);\ncontext.variableManager.setValue(\"seen\", t);\n";

/// A project as NeoLoad exports it: `Shop/Shop.nlp` with its `config.zip` (and an older copy
/// beside it), its scripts and its data.
fn zip(dir: &Path, name: &str, repository: &str) -> PathBuf {
    let path = dir.join(name);
    let config = config(repository);
    let stale = config_of_nothing();
    write_zip(
        &path,
        &[
            ("ARCHIVE-README.txt", b"exported"),
            (
                "Shop/Shop.nlp",
                b"project.name=Shop\nproject.config.path=config.zip\n",
            ),
            ("Shop/config.zip", &config),
            ("Shop/config.zip.2021-01-01.bak", &stale),
            ("Shop/scripts/custom.js", SCRIPT.as_bytes()),
            ("Shop/users.csv", b"username\nann\nbob\n"),
            ("Shop/variables/report.docx", b"DOCX"),
            ("Shop/recorded-responses/1.txt", b"<html/>"),
        ],
    );
    path
}

fn config_of_nothing() -> Vec<u8> {
    config("<repository/>")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The TypeScript files of a project in `dir`, by path relative to it.
fn sources(dir: &Path) -> Vec<(String, String)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().collect();
        entries.sort_by_key(|e| e.path());
        for entry in entries {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else if path.extension().is_some_and(|e| e == "ts")
                && !path.ends_with("breaktest.d.ts")
                && !path.ends_with("playwright.d.ts")
            {
                let relative = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                out.push((relative, read(&path)));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out
}

/// The project's TypeScript as one text, the project file first.
fn project_text(dir: &Path) -> String {
    let mut files = sources(dir);
    files.sort_by_key(|(path, _)| path != "breaktest.config.ts");
    files
        .into_iter()
        .map(|(path, text)| format!("// ---- {path}\n{text}"))
        .collect()
}

#[test]
fn a_neoload_project_becomes_a_typescript_project_that_checks() {
    let dir = bt_test_support::TestDir::new("neoload-import");
    let source = zip(&dir, "shop.zip", REPOSITORY);
    assert!(bt_import::neoload::is_project(&source));
    let out = dir.join("shop-plan");
    let imported =
        bt_import::import_neoload(&source, &out, &bt_import::neoload::Options::default()).unwrap();
    let config = out.join("breaktest.config.ts");
    bt_plan::typescript::prepare(&config).unwrap_or_else(|e| panic!("{e:?}"));
    let ts = project_text(&out);

    // Each flow a module of its own; what they share in one module; the project file imports
    // the flows and holds no flow.
    let files: Vec<String> = sources(&out).into_iter().map(|(path, _)| path).collect();
    for file in ["flows/shop-flow.ts", "flows/other.ts", "flows/shared.ts"] {
        assert!(files.iter().any(|f| f == file), "{file} in {files:?}");
    }
    let project = read(&config);
    assert!(!project.contains("flow("), "{project}");
    assert!(
        project.contains(r#"from "./flows/shop-flow";"#),
        "{project}"
    );
    let other = read(&out.join("flows/other.ts"));
    assert!(
        other.starts_with("import { flow } from \"breaktest\";\nimport { "),
        "{other}"
    );
    assert!(other.contains(r#"from "./shared";"#), "{other}");
    let shared = read(&out.join("flows/shared.ts"));
    assert!(shared.contains("export async function"), "{shared}");
    // Where a marker is, the report says.
    assert!(
        imported
            .report
            .manual
            .iter()
            .any(|n| n.file.as_deref() == Some("flows/shop-flow.ts")),
        "{:#?}",
        imported.report.manual
    );

    // Each User Path a flow, the error policy carried over.
    assert!(ts.contains(r#"flow({ name: "Shop flow""#), "{ts}");
    assert!(ts.contains(r#"flow({ name: "Other""#), "{ts}");
    assert_eq!(imported.report.flows, 2);
    // A container is a transaction; a page's resources after the first load side by side.
    assert!(ts.contains(r#"vu.transaction("Browse""#), "{ts}");
    assert!(ts.contains("vu.parallel("), "{ts}");
    // The shared container is one function, which both flows call.
    assert_eq!(ts.matches("async function").count(), 1, "{ts}");
    let function = ts
        .split("async function ")
        .nth(1)
        .and_then(|rest| rest.split('(').next())
        .unwrap()
        .to_owned();
    assert_eq!(
        ts.matches(&format!("await {function}(vu)")).count(),
        2,
        "{ts}"
    );
    // Extractors: "headers and body" reads the body, the simple mode is a regex.
    assert!(
        ts.contains(r#"token: { regex: "token=(\\w+)", default: "none" }"#),
        "{ts}"
    );
    assert!(!ts.contains(r#"from: "headers""#), "{ts}");
    assert!(ts.contains(r#"sid=\"(.*?)\""#), "{ts}");
    // The recorded 404 does not fail the request; the content assertion stays.
    assert!(ts.contains(r#""4xx""#), "{ts}");
    assert!(ts.contains(r#"regex: "success""#), "{ts}");
    assert!(ts.contains(r#"regex: "done""#), "{ts}");
    // Headers: Accept-Encoding without zstd, the cookie the engine's own.
    assert!(ts.contains("gzip, deflate"), "{ts}");
    assert!(!ts.contains("zstd"), "{ts}");
    assert!(!ts.to_lowercase().contains(r#""cookie""#), "{ts}");
    // Query parameters encoded, a form value decoded as NeoLoad sends it.
    assert!(ts.contains("en%20us"), "{ts}");
    assert!(ts.contains(r#""a b""#), "{ts}");
    // The JSON body from base64.
    assert!(ts.contains(r#"hello"#), "{ts}");
    // Loop, its counter, the condition and its else.
    assert!(ts.contains("for (let"), "{ts}");
    assert!(ts.contains("__idx"), "{ts}");
    assert!(ts.contains(r#"Number(vu.vars.term) > Number("4")"#), "{ts}");
    assert!(
        ts.contains(r#"Number(vu.vars.dice) <= Number("6")"#),
        "{ts}"
    );
    // The else: not (a and b) is (not a) or (not b).
    assert!(
        ts.contains(r#"Number(vu.vars.term) <= Number("4")"#),
        "{ts}"
    );
    assert!(ts.contains(r#"Number(vu.vars.dice) > Number("6")"#), "{ts}");
    // Think time: recorded, ± 25%; the delay action as it is; pacing per iteration.
    assert!(ts.contains(r#"min: "300ms", max: "500ms""#), "{ts}");
    assert!(ts.contains(r#"vu.sleep("1500ms")"#), "{ts}");
    assert!(ts.contains(r#"pacing: { min: "10s", max: "25s" }"#), "{ts}");
    // The init container once per user.
    assert!(ts.contains("once"), "{ts}");
    // The empty while is left out rather than spinning.
    assert!(!ts.contains("while (true)"), "{ts}");
    // A name no plan can have is renamed, where it is defined and where it is read.
    assert!(ts.contains(r#"_200spaces: "  ""#), "{ts}");
    assert!(ts.contains("vu.vars._200spaces"), "{ts}");
    assert!(!ts.contains("${200spaces}"), "{ts}");
    // A WebSocket channel and its messages; the record separator SignalR ends a message with
    // survives.
    assert!(
        ts.contains(r#"url: "wss://example.test/ws?hub=lobby""#),
        "{ts}"
    );
    assert!(
        ts.contains(r#"headers: { "Origin": "https://example.test" }"#),
        "{ts}"
    );
    assert!(
        ts.contains(r#"payload: `{"hello":"${vu.vars.term}"}${String.fromCharCode(30)}`"#),
        "{ts}"
    );
    assert!(
        ts.contains(r#"await vu.wsClose({ name: "bye", socketId: "socket" });"#),
        "{ts}"
    );
    // Dates: milliseconds since the epoch, with an offset in hours; an offset in months; a
    // zone offset in hours written as the runtime can. What NeoLoad computes at each request
    // is computed where it is used.
    assert!(ts.contains("at: String(Date.now())"), "{ts}");
    assert!(ts.contains(r#"from: timeShift("", "PT-2H""#), "{ts}");
    assert!(
        ts.contains(r#"vu.vars.quarter = timeShift("yyyy-MM-01", "P3M""#),
        "{ts}"
    );
    assert!(
        ts.contains(r#"vu.vars.zoned = format(undefined, "yyyy-MM-dd'T'hh:mm:ssXXX")"#),
        "{ts}"
    );
    assert!(!ts.contains("milliseconds since"), "{ts}");
    // Computed variables: each iteration, as the runtime computes them.
    assert!(
        ts.contains("vu.vars.rnd = Array.from({ length: 5 }"),
        "{ts}"
    );
    assert!(ts.contains("vu.vars.trace = crypto.randomUUID()"), "{ts}");
    assert!(
        ts.contains(r#"vu.vars.today = format(undefined, "yyyy-MM-dd")"#),
        "{ts}"
    );
    assert!(
        ts.contains(r#"vu.vars.nextWeek = timeShift("yyyy-MM-dd", "P7D""#),
        "{ts}"
    );
    assert!(ts.contains(r#"secret: """#), "{ts}");
    // A list variable is a data file of its values.
    assert_eq!(
        read(&out.join("data/neoload-list-address.csv")),
        "Boston,MA,02134\nRandom Lake,WI,53075\nBeverly Hills,CA,90210\nEcho,OR,97826\n"
    );
    assert!(ts.contains("address.City"), "{ts}");
    // The multipart upload with its file, JSONPath and XPath extractors, fixed pacing.
    assert!(
        ts.contains(r#"title: format(undefined, "yyyy-MM-dd")"#),
        "{ts}"
    );
    assert_eq!(read(&out.join("files/report.docx")), "DOCX");
    // A body that is not text is sent from a file, byte for byte.
    assert!(
        ts.contains(r#"body: { file: "files/neoload-body-blob.bin" }"#),
        "{ts}"
    );
    assert_eq!(
        std::fs::read(out.join("files/neoload-body-blob.bin")).unwrap(),
        [0xff, 0x00, 0xfe]
    );
    assert!(ts.contains("$.items[0].id"), "{ts}");
    assert!(ts.contains("segment"), "{ts}");
    // Variables: the constant in the profile, the file as data.
    assert!(ts.contains(r#"term: "test""#), "{ts}");
    assert_eq!(read(&out.join("data/users.csv")), "username\nann\nbob\n");
    assert!(ts.contains("users.username"), "{ts}");

    // The script is kept, with the NeoLoad API written as the JMeter one, to translate.
    let script = imported
        .report
        .scripts
        .first()
        .expect("the JavaScript action");
    assert_eq!(script.language, "javascript");
    let original = read(&out.join(&script.file));
    assert!(original.contains(r#"vars.get("token")"#), "{original}");
    assert!(original.contains(r#"vars.put("seen", t)"#), "{original}");
    assert!(original.contains("log.info("), "{original}");
    assert!(ts.contains("TODO(bt import)"), "{ts}");

    // What NeoLoad holds that the project has no place for is reported, not dropped.
    let unsupported: Vec<String> = imported
        .report
        .unsupported
        .iter()
        .map(|n| format!("{}: {}", n.element, n.reason))
        .collect();
    assert!(
        imported
            .report
            .review
            .iter()
            .any(|n| n.reason.contains("headers and the body")),
        "{:#?}",
        imported.report.review
    );
    let review: Vec<String> = imported
        .report
        .review
        .iter()
        .map(|n| format!("{}: {}", n.element, n.reason))
        .collect();
    for expected in [
        "neoload:variable-password: the password `secret` is encrypted",
        "neoload:variable-currentdate: NeoLoad changes `zoned` by its own policy (3)",
        "neoload:variable-currentdate: the date pattern `yyyy-MM-dd'T'hh:mm:ssX':00'` of `zoned` is written `yyyy-MM-dd'T'hh:mm:ssXXX`",
        "neoload:fork-action: NeoLoad gave the fork its own variables",
        "neoload:variable-extractor: NeoLoad took `segment` from the XPath",
    ] {
        assert!(
            review.iter().any(|n| n.starts_with(expected)),
            "{expected} in {review:#?}"
        );
    }
    for expected in [
        "neoload:variable-shared-queue",
        "neoload:try-action: the catch container",
        "neoload:http-action: the end container",
        "neoload:while-action",
    ] {
        assert!(
            unsupported.iter().any(|n| n.starts_with(expected)),
            "{expected} in {unsupported:#?}"
        );
    }
}

#[test]
fn user_paths_are_listed_and_chosen() {
    let dir = bt_test_support::TestDir::new("neoload-user-paths");
    let source = zip(&dir, "shop.zip", REPOSITORY);
    let paths = bt_import::neoload::user_paths(&source, None).unwrap();
    let uids: Vec<&str> = paths.iter().map(|p| p.uid.as_str()).collect();
    assert_eq!(uids, ["Shop", "Other"]);
    assert_eq!(paths[0].name, "Shop flow");
    assert_eq!(paths[0].scripts, ["Script"]);
    assert_eq!(paths[0].transactions, 2);

    let options = bt_import::neoload::Options {
        user_paths: vec!["Other".into()],
        ..Default::default()
    };
    let imported = bt_import::import_neoload(&source, &dir.join("other"), &options).unwrap();
    assert_eq!(imported.report.flows, 1);
    let ts = project_text(&dir.join("other"));
    assert!(
        ts.contains(r#"name: "Other""#) && !ts.contains("Shop flow"),
        "{ts}"
    );

    let missing = bt_import::neoload::Options {
        user_paths: vec!["Nope".into()],
        ..Default::default()
    };
    let error = bt_import::import_neoload(&source, &dir.join("nope"), &missing)
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("no User Path `Nope`"), "{error}");
}

#[test]
fn the_project_is_found_as_a_folder_its_nlp_or_a_zip_and_imports_like_a_jmx() {
    let dir = bt_test_support::TestDir::new("neoload-sources");
    let folder = dir.join("shop");
    std::fs::create_dir_all(folder.join("scripts")).unwrap();
    std::fs::write(folder.join("config.zip"), config(REPOSITORY)).unwrap();
    std::fs::write(folder.join("scripts/custom.js"), "logger.info('x');").unwrap();
    std::fs::write(folder.join("users.csv"), "username\nann\n").unwrap();
    std::fs::write(folder.join("shop.nlp"), "project.name=shop\n").unwrap();
    assert!(bt_import::neoload::is_project(&folder));
    assert!(bt_import::neoload::is_project(&folder.join("shop.nlp")));
    assert!(!bt_import::neoload::is_project(&folder.join("users.csv")));

    // Studio opens the .nlp like a JMX: a new project beside it.
    let (config, imported) = bt_import::import_typescript_beside(&folder.join("shop.nlp")).unwrap();
    assert_eq!(config, folder.join("shop-plan/breaktest.config.ts"));
    assert_eq!(imported.report.flows, 2);
    assert_eq!(
        read(&folder.join("shop-plan/data/users.csv")),
        "username\nann\n"
    );

    // Into an open project: the flows get a folder of their own, a module each.
    let updates = std::cell::RefCell::new(Vec::new());
    let (module, report) = bt_import::import_typescript_into_with_progress(
        &folder.join("shop.nlp"),
        &config,
        bt_import::Traceparent::default,
        bt_import::ImportProgress(&|label, done, total| {
            updates.borrow_mut().push((label, done, total))
        }),
    )
    .unwrap();
    let updates = updates.into_inner();
    assert!(updates.contains(&("Converting User Paths", 2, 2)));
    assert!(
        updates
            .iter()
            .any(|&(stage, done, total)| stage == "Writing project files"
                && done == total
                && total > 0)
    );
    assert_eq!(updates.last().unwrap().0, "Validating the updated project");
    assert!(
        module.ends_with("flows/neoload-shop"),
        "{}",
        module.display()
    );
    for file in ["shop-flow.ts", "other.ts", "shared.ts"] {
        assert!(module.join(file).is_file(), "{file}");
    }
    assert!(
        read(&config).contains(r#"from "./flows/neoload-shop/shop-flow";"#),
        "{}",
        read(&config)
    );
    assert!(
        report
            .manual
            .iter()
            .any(|n| n.file.as_deref() == Some("flows/neoload-shop/shop-flow.ts")),
        "{:#?}",
        report.manual
    );
    bt_plan::typescript::prepare(&config).unwrap_or_else(|e| panic!("{e:?}"));

    // A ZIP of several projects is refused rather than guessed.
    let several = dir.join("several.zip");
    let packed = crate::config(REPOSITORY);
    write_zip(
        &several,
        &[
            ("a/a.nlp", b""),
            ("a/config.zip", &packed),
            ("b/b.nlp", b""),
            ("b/config.zip", &packed),
        ],
    );
    let error = bt_import::neoload::user_paths(&several, None)
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("holds 2 NeoLoad projects"), "{error}");
    assert_eq!(
        bt_import::neoload::user_paths(&several, Some("b"))
            .unwrap()
            .len(),
        2
    );

    // A ZIP that is not a NeoLoad project stays a JMX archive.
    let other = dir.join("other.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&other).unwrap());
    zip.start_file("readme.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"hi").unwrap();
    zip.finish().unwrap();
    assert!(!bt_import::neoload::is_project(&other));
}

#[test]
fn a_script_left_out_of_a_configuration_zip_is_read_from_beside_it() {
    let dir = bt_test_support::TestDir::new("neoload-script-beside");
    let path = dir.join("config.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    zip.start_file("repository.xml", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(REPOSITORY.as_bytes()).unwrap();
    zip.finish().unwrap();
    std::fs::write(dir.join("custom.js"), "logger.warn('beside');").unwrap();
    let read = bt_import::neoload::read(&path, &Default::default()).unwrap();
    assert!(
        read.jmx.contains("log.warn(&apos;beside&apos;)"),
        "{}",
        read.jmx
    );
    // The data file is missing: noted, for review.
    assert!(
        read.notes
            .iter()
            .any(|n| n.element == "neoload:variable-file" && n.review),
        "{:?}",
        read.notes
    );
}

const RECORDED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<repository>
<http-server uid="s" hostname="example.test" ssl="true" port="443"/>
<virtual-user uid="U" name="Shop" errorPolicy="GO_TO_NEXT_ITERATION">
  <actions-container><weighted-embedded-action uid="home"/><weighted-embedded-action uid="login"/><weighted-embedded-action uid="plain"/></actions-container>
</virtual-user>
<http-action uid="home" serverUid="s" method="GET" path="/home" recordedResponseCode="200">
  <requestContentFileDescription>recorded-requests/req_home.txt</requestContentFileDescription>
  <responsePageFileDescription>recorded-responses/res_home.html</responsePageFileDescription>
  <responseHeaders>HTTP/1.1 200 OK&#xd;
content-type: text/html; charset=utf-8&#xd;
set-cookie: sid=1&#xd;
</responseHeaders>
</http-action>
<http-action uid="login" serverUid="s" method="POST" path="/login"><textPostContent>user=ann</textPostContent>
  <requestContentFileDescription>recorded-requests/req_login.txt</requestContentFileDescription>
  <responseHeaders>HTTP/2.0 302&#xd;
location: /home&#xd;
</responseHeaders>
</http-action>
<http-action uid="plain" serverUid="s" method="GET" path="/plain"/>
</repository>"#;

#[test]
fn what_neoload_recorded_becomes_the_requests_recordings() {
    let dir = bt_test_support::TestDir::new("neoload-recorded");
    let config = config(RECORDED);
    let files: [(&str, &[u8]); 5] = [
        ("Shop.nlp", b"project.name=Shop\nproject.config.path=config.zip\n"),
        ("config.zip", &config),
        (
            "recorded-requests/req_home.txt",
            b"GET https://example.test/home HTTP/1.1\r\nuser-agent: NeoLoad\r\naccept: */*\r\n\r\n",
        ),
        // The body is not in the file: the project's own copy of it is taken.
        (
            "recorded-requests/req_login.txt",
            b"POST https://example.test/login\r\ncontent-type: application/x-www-form-urlencoded\r\n\r\n",
        ),
        ("recorded-responses/res_home.html", b"<html>home</html>"),
    ];
    // A project folder (whose listing leaves the recordings out) and its ZIP export.
    let folder = dir.join("Shop");
    for (name, bytes) in &files {
        let path = folder.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    let zipped: Vec<(String, &[u8])> = files
        .iter()
        .map(|(n, b)| (format!("Shop/{n}"), *b))
        .collect();
    let archive = dir.join("shop.zip");
    write_zip(
        &archive,
        &zipped
            .iter()
            .map(|(n, b)| (n.as_str(), *b))
            .collect::<Vec<_>>(),
    );

    for (case, source) in [("folder", folder), ("zip", archive)] {
        let out = dir.join(format!("plan-{case}"));
        let imported = bt_import::import_neoload(&source, &out, &Default::default()).unwrap();
        bt_plan::typescript::prepare(&out.join("breaktest.config.ts"))
            .unwrap_or_else(|e| panic!("{e:?}"));
        assert!(
            imported.report.correlations.is_empty(),
            "{case}: {:?}",
            imported.report.correlations
        );
        let store = out.join("recorded");
        let mut recordings: Vec<_> = std::fs::read_dir(store.join("history"))
            .unwrap()
            .flatten()
            .filter_map(|e| {
                e.file_name()
                    .to_string_lossy()
                    .strip_suffix(".json")
                    .map(str::to_owned)
            })
            .map(|id| bt_import::recorded::load(&store, &id).unwrap())
            .collect();
        recordings.sort_by(|a, b| a.request.url.cmp(&b.request.url));
        // Only the requests NeoLoad recorded have one.
        assert_eq!(recordings.len(), 2, "{case}: {recordings:?}");
        let ts = project_text(&out);
        for recording in &recordings {
            assert!(recording.id.starts_with("nl-"), "{}", recording.id);
            assert!(
                ts.contains(&format!("id: \"{}\"", recording.id)),
                "{case}: {} in {ts}",
                recording.id
            );
        }

        let home = &recordings[0];
        assert_eq!(
            (home.request.method.as_str(), home.request.url.as_str()),
            ("GET", "https://example.test/home")
        );
        assert_eq!(home.request.http_version, "HTTP/1.1");
        assert_eq!(home.request.headers, ["user-agent: NeoLoad", "accept: */*"]);
        assert_eq!(
            (home.response.status, home.response.status_text.as_str()),
            (200, "OK")
        );
        assert_eq!(
            home.response.headers,
            [
                "content-type: text/html; charset=utf-8",
                "set-cookie: sid=1"
            ]
        );
        let body = home.response.body.as_ref().unwrap();
        assert_eq!(
            (body.mime_type.as_str(), body.as_text()),
            ("text/html", Some("<html>home</html>"))
        );
        assert_eq!(home.source, source.file_name().unwrap().to_string_lossy());

        let login = &recordings[1];
        assert_eq!(login.request.method, "POST");
        assert_eq!(
            login.request.body.as_ref().and_then(|b| b.as_text()),
            Some("user=ann")
        );
        assert_eq!(login.response.status, 302);
        assert_eq!(login.response.headers, ["location: /home"]);
        assert!(login.response.body.is_none());
    }
}

#[test]
fn archived_results_are_sealed_separately_and_bad_runs_are_reported() {
    check_results("2026.2.0", 1);
}

#[test]
fn legacy_runs_support_descriptions_and_both_interval_flags() {
    check_results("9.0.1", 0);
    check_results("9.0.1", 1);
}

fn check_results(version: &str, flag: u8) {
    fn string(out: &mut Vec<u8>, s: &str) {
        out.extend((s.encode_utf16().count() as u32).to_be_bytes());
        for c in s.encode_utf16() {
            out.extend(c.to_be_bytes())
        }
    }
    fn ints(out: &mut Vec<u8>, values: &[u32]) {
        for n in values {
            out.extend(n.to_be_bytes())
        }
    }
    fn stats(out: &mut Vec<u8>, count: u32, sum: f64, min: f64, max: f64) {
        ints(out, &[count]);
        for v in [
            sum,
            min,
            max,
            sum / count as f64,
            sum,
            min,
            max,
            sum / count as f64,
            0.,
        ] {
            out.extend(v.to_be_bytes());
        }
        out.push(0);
    }
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("archive.zip");
    let snapshot=zipped(&[
        ("project.xml",br#"<project><objectids-table>
        <objectids-entry objectid="6" type="BASIC_LOGICAL_CONTAINER" value="t"/>
        <objectids-entry objectid="8" type="ACTION" value="r"/>
        <objectids-entry objectid="15" type="THIRD_PARTY_DATA" value="Queue depth"/>
        <objectids-entry objectid="12" type="MONITOR" value="NeoLoad$NeoLoad$UserLoad"/>
        <objectids-entry objectid="22" type="MONITOR" value="NeoLoad$NeoLoad$cpu"/>
        <objectids-entry objectid="32" type="MONITOR" value="NeoLoad$NeoLoad$memoryos"/>
        <objectids-entry objectid="42" type="MONITOR" value="LG localhost:7100$NeoLoad$lgmemory.localhost:7100"/>
        </objectids-table><aggregation-period value="1000"/></project>"#),
        ("repository.xml",br#"<repository><basic-logical-action-container uid="t" name="Buy"><weighted-embedded-action uid="r"/></basic-logical-action-container><http-action uid="r" name="http_request_" path="/"/></repository>"#)
    ]);
    let mut header = Vec::new();
    string(&mut header, version);
    let mut summary = header.clone();
    string(&mut summary, "id");
    summary.extend([0; 28]);
    let start = 1_700_000_000_000u64;
    summary.extend(start.to_be_bytes());
    summary.extend(start.to_be_bytes());
    string(
        &mut summary,
        if version == "9.0.1" {
            "Older run with a description"
        } else {
            ""
        },
    );
    summary.extend((start + 3000).to_be_bytes());
    summary.extend((start + 4000).to_be_bytes());
    for s in ["Friday", "Project", "Scenario"] {
        string(&mut summary, s)
    }
    let mut users = header.clone();
    ints(&mut users, &[12, 50]);
    users.push(2);
    ints(&mut users, &[7]);
    for (id, value) in [(22, 39), (32, 82), (42, 0)] {
        ints(&mut users, &[id, 2100]);
        users.push(2);
        ints(&mut users, &[value]);
    }
    let mut raw = header.clone();
    ints(&mut raw, &[6, 1, 3, 1800, 30, 90, 300, 1]);
    string(&mut raw, "trace");
    ints(&mut raw, &[6, 2, 3, 2000, 50, 100, 0, 65536]);
    let mut metric = header.clone();
    // A generator clock behind the controller must not discard adjacent
    // observations, whether their times are absolute or relative.
    for (time, value, failed) in [
        (start + 1100, 8.5_f64, false),
        (start - 1000, 99., true),
        (2100, -2.75, true),
    ] {
        ints(&mut metric, &[15]);
        metric.extend(time.to_be_bytes());
        metric.push(1);
        metric.extend(value.to_be_bytes());
        metric.push(u8::from(failed));
        for s in ["threshold", "low", "/queue", "node"] {
            string(&mut metric, s);
        }
    }

    let mut interval = header.clone();
    ints(&mut interval, &[8, 1000]);
    interval.push(flag);
    ints(&mut interval, &[0]);
    stats(&mut interval, 1, 15., 15., 15.);
    stats(&mut interval, 4, 80., 10., 30.);
    if version == "9.0.1" {
        // An invalid TTFB should not discard a valid elapsed time.
        let ttfb = interval.len() - 1 - 5 * 8;
        interval[ttfb..ttfb + 8].copy_from_slice(&(-1000_f64).to_be_bytes());
        ints(&mut raw, &[6, 1, 3, u32::MAX, 0, 10, 0, 0]);
    }
    let mut errors = header.clone();
    ints(&mut errors, &[8, 1, 1100, 1, 1, 1]);
    errors.push(1);
    for s in [
        "NL-NETWORK-01",
        "POST /pay HTTP/1.1",
        "order=42",
        "Accept: */*",
        "HTTP/1.1 504 Timeout",
        "Timeout",
    ] {
        string(&mut errors, s)
    }
    string(&mut errors, "Content-Type: text/plain");
    errors.extend([0; 36]);
    string(&mut errors, "Population");
    string(&mut errors, "Shop");
    ints(&mut errors, &[u32::MAX, 6, 15, 10, 7]);
    errors.push(1);
    string(&mut errors, "Missing value");
    errors.extend([0, 1]);
    string(&mut errors, "price");
    ints(&mut errors, &[0]);
    if version == "9.0.1" {
        let mut unmatched = errors[header.len()..].to_vec();
        unmatched[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
        errors.extend(unmatched);
    }
    let mut truncated = errors.clone();
    truncated.extend([0, 1]);
    let mut entries = vec![
        ("shop/shop.nlp".to_string(), &header),
        ("shop/results/result_bad/summary.db".to_string(), &header),
    ];
    for dir in ["one", "two", "damaged"] {
        let prefix = format!("shop/results/result_{dir}");
        for (file, bytes) in [
            ("summary.db", &summary),
            ("project.zip", &snapshot),
            ("monitors_db/monitors_db2.db", &users),
            (
                "errors.db",
                if dir == "damaged" {
                    &truncated
                } else {
                    &errors
                },
            ),
            ("thirdpartydata_db/thirdpartydata_db5.db", &metric),
        ] {
            entries.push((format!("{prefix}/{file}"), bytes));
        }
        for i in 0..10 {
            entries.push((
                format!("{prefix}/results_db/results_db{i}.db"),
                if i == 8 { &interval } else { &header },
            ));
            entries.push((
                format!("{prefix}/rawresults_db/rawresults_db{i}.db"),
                if i == 6 { &raw } else { &header },
            ));
        }
    }
    write_zip(
        &source,
        &entries
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_slice()))
            .collect::<Vec<_>>(),
    );
    let mut progress = Vec::new();
    let preview = bt_import::neoload::results::preview_with_progress(&source, |done, total| {
        progress.push((done, total))
    })
    .unwrap();
    assert_eq!(progress, [(0, 4), (1, 4), (2, 4), (3, 4), (4, 4)]);
    assert_eq!((preview.available, preview.skipped), (3, 1));
    assert!(!bt_results::directory(tmp.path()).exists());
    let mut saved = Vec::new();
    let report =
        bt_import::neoload::results::import_with_progress(&source, tmp.path(), |done, total| {
            saved.push((done, total))
        })
        .unwrap();
    assert_eq!(saved, progress);
    assert_eq!(report.contains("negative times"), version == "9.0.1");
    assert_eq!(report.contains("1 unmatched request"), version == "9.0.1");
    assert!(report.contains("Imported 3"), "{report}");
    assert!(report.contains("result_bad"));
    assert!(report.contains("Could not decode details"));
    assert!(report.contains("Skipped 1 metric record"), "{report}");
    assert!(!report.contains("saved without decoding"), "{report}");
    let root = bt_results::directory(tmp.path());
    let records = bt_results::list(&root).unwrap();
    assert_eq!(records.len(), 3);
    let mut fallback_count = 0;
    for record in records {
        assert_eq!(record.started_ms(), Some(start as i64));
        assert_eq!(record.max_users(), Some(7));
        let v = serde_json::to_value(&record).unwrap();
        assert_eq!(v["status"], "finished");
        assert_eq!(v["totals"]["requests"]["count"], 5);
        assert_eq!(v["totals"]["requests"]["errors"], 1);
        assert_eq!(v["totals"]["transactions"]["count"], 2);
        assert_eq!(v["totals"]["transactions"]["errors"], 1);
        let saved = std::fs::read(root.join(record.id()).join("neoload-errors.db")).unwrap();
        if saved == truncated {
            fallback_count += 1;
            assert!(
                bt_results::window_errors(&root, record.id(), [1., 2.], &[])
                    .unwrap()
                    .is_empty()
            );
            continue;
        }
        assert_eq!(saved, errors);
        let original = root.join(record.id()).join("neoload-thirdpartydata_db5.db");
        assert_eq!(std::fs::read(original).unwrap(), metric);
        let window = bt_results::chart_window(&root, record.id(), [0., 3.], 1.)
            .unwrap()
            .0;
        assert_eq!(window["ticks"][1]["resources"]["neoload/Queue depth"], 8.5);
        assert_eq!(
            window["ticks"][2]["resources"]["neoload/Queue depth"],
            -2.75
        );
        let resources = &window["ticks"][2]["resources"];
        assert_eq!(
            resources["neoload-monitor/cpu/Controller"].as_f64(),
            Some(39.)
        );
        assert_eq!(
            resources["neoload-monitor/os/Controller"].as_f64(),
            Some(82.)
        );
        assert_eq!(
            resources["neoload-monitor/jvm/Load generator localhost:7100"].as_f64(),
            Some(0.)
        );
        let stats = bt_results::statistics(&root, record.id()).unwrap();
        assert_eq!(stats.requests[0].name, "/");
        assert_eq!(stats.requests[0].avg, Some(19.));
        assert_eq!(stats.transactions[0].avg, Some(95.));
        assert_eq!(stats.transactions[0].max, Some(100.));
        let tx = bt_results::window_errors(
            &root,
            record.id(),
            [1.9, 3.],
            &["NeoLoad transaction".into()],
        )
        .unwrap();
        assert_eq!(tx[0]["kind"], "transaction");
        assert_eq!(tx[0]["ms"], 100);
        let gauge =
            bt_results::window_errors(&root, record.id(), [2., 3.], &["NeoLoad metric".into()])
                .unwrap();
        assert_eq!(gauge[0]["name"], "Queue depth");
        let dashboard =
            serde_json::to_value(bt_results::dashboard(&root, record.id()).unwrap()).unwrap();
        assert_eq!(dashboard["summary"]["rows"][0]["perSecond"], 1.25);
        let failures = bt_results::window_errors(&root, record.id(), [1., 2.], &[]).unwrap();
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0]["transaction"], "Buy");
        assert_eq!(failures[0]["name"], "/");
        assert!(
            failures[0]["error"]
                .as_str()
                .unwrap()
                .contains("Missing value price")
        );
        assert_eq!(failures[0]["requestBody"], "order=42");
        assert_eq!(failures[0]["responseBody"], "Timeout");
        assert!(
            failures[0]["responseHeaders"]
                .as_str()
                .unwrap()
                .contains("504 Timeout")
        );
        assert_eq!(failures[0]["ms"], 15);
    }
    assert_eq!(fallback_count, 1);
}
