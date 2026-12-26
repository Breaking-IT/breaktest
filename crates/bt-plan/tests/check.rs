//! Static checks of plan data, given as JSON (what a TypeScript project's configuration
//! resolves to and what the importers build).

use bt_plan::Severity;
use bt_plan::json::{from_json, from_json_text};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn plan(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/plans")
        .join(name)
}

/// Checks a plan given as JSON, standing at `path`: relative files are found from its folder.
fn check_at(path: &Path, text: &str) -> bt_plan::Loaded {
    from_json_text(path, text)
}

fn check(name: &str) -> bt_plan::Loaded {
    let path = plan(name);
    check_at(&path, &std::fs::read_to_string(&path).unwrap())
}

fn codes(name: &str) -> Vec<(&'static str, String)> {
    check(name)
        .diagnostics
        .iter()
        .map(|d| (d.code, d.path.clone()))
        .collect()
}

#[test]
fn broken_plan_reports_every_problem_with_its_place() {
    let found = codes("broken.json");
    for (code, path) in [
        ("several-default-profiles", "profiles.b.default"),
        ("unknown-profile", "flows.main.profile"),
        (
            "flow-override",
            "flows.main.overrides.http.maxConnectionsPerHost",
        ),
        (
            "flow-override",
            "flows.main.overrides.http.verifyCertificates",
        ),
        ("out-of-range", "tests.one.duration"),
        ("unknown-profile", "tests.one.profile"),
        ("unknown-flow", "tests.one.flows[0].flow"),
        ("unknown-profile", "tests.one.flows[1].profile"),
        ("duplicate-workload-name", "tests.one.flows[2]"),
        ("workload", "tests.one.flows[2].arrivals"),
        ("rate", "tests.one.flows[3].stages[0].rate"),
        ("workload", "tests.one.flows[3].loops"),
        ("duplicate-workload-name", "tests.one.flows[4]"),
    ] {
        assert!(
            found.iter().any(|(c, p)| *c == code && p == path),
            "missing {code} at {path}: {found:?}"
        );
    }
    assert!(check("broken.json").has_errors());
}

#[test]
fn unknown_key_points_at_the_key() {
    let found = codes("unknown_key.json");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "schema");
    assert!(found[0].1.ends_with("local.headrs"), "{found:?}");
    let message = &check("unknown_key.json").diagnostics[0].message;
    assert!(
        message.contains("unknown key `headrs`") && message.contains("headers"),
        "{message}"
    );
}

#[test]
fn json_syntax_error_has_a_line() {
    let loaded = check_at(&plan("bad.json"), "{\n  \"version\": 3,\n  \"name\": [\n");
    assert_eq!(loaded.diagnostics.len(), 1);
    assert_eq!(loaded.diagnostics[0].code, "json-syntax");
    assert!(loaded.diagnostics[0].line >= 3);
}

#[test]
fn schema_describes_the_plan() {
    let schema = bt_plan::schema();
    let text = schema.to_string();
    for key in [
        "flows",
        "tests",
        "shared",
        "useHeaders",
        "rampTo",
        "overrides",
        "onError",
        "script",
        "id",
    ] {
        assert!(text.contains(key), "schema lacks {key}");
    }
    // The YAML-era step tree is no part of a plan.
    for gone in ["\"Step\"", "\"transactions\"", "\"forEach\"", "\"steps\""] {
        assert!(!text.contains(gone), "schema has {gone}");
    }
}

/// The schema file Studio's forms use must match the model. Regenerate with `bt schema`.
#[test]
fn committed_schema_is_current() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let committed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("plan.schema.json")).unwrap())
            .unwrap();
    assert_eq!(
        committed,
        bt_plan::schema(),
        "schemas/plan.schema.json is out of date"
    );
}

/// A folder with the files a plan names; the plan stands in it as `plan.json`.
fn folder(name: &str, files: &[(&str, &str)]) -> bt_test_support::TestDir {
    let dir = bt_test_support::TestDir::new(&format!("check-{name}"));
    for (file, contents) in files {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    dir
}

/// A plan with these profiles and one flow.
fn profile_plan(profiles: Value) -> Value {
    json!({
        "version": 3, "name": "Files", "profiles": profiles,
        "flows": {"main": bt_plan::json::script_flow(&bt_plan::json::flow_script("await vu.get('/');"))},
        "tests": {"run": {"duration": "1m", "flows": [{"flow": "main", "loops": 1}]}},
    })
}

#[test]
fn threshold_selectors_must_fit_metric_tag_limits() {
    let check = |tags: Value| {
        let mut input = profile_plan(json!({}));
        input["tests"]["run"]["thresholds"] = json!([{
            "scope": "request", "metric": "avgMs", "condition": "<=", "limit": 1, "tags": tags
        }]);
        from_json(&plan("threshold.json"), &input)
    };
    let mut tags = json!({"_test.x-y": "é".repeat(512)});
    for i in 1..64 {
        tags[format!("key{i}")] = json!("");
    }
    let valid = check(tags.clone());
    assert!(!valid.has_errors(), "{:?}", valid.diagnostics);
    tags["extra"] = json!("value");
    for invalid in [
        tags,
        json!({"status": "200"}),
        json!({"a b": "x"}),
        json!({"name": "é".repeat(513)}),
    ] {
        let checked = check(invalid);
        assert!(
            checked
                .diagnostics
                .iter()
                .any(|d| d.code == "invalid-threshold"
                    && d.path == "tests.run.thresholds[0].tags"
                    && d.severity == Severity::Error),
            "{:?}",
            checked.diagnostics
        );
    }
}

#[test]
fn profile_files_define_their_variables() {
    let dir = folder(
        "profile-files",
        &[
            (
                "env/acceptance.json",
                r#"{"baseUrl": "https://acc.example.com", "db": {"host": "db1"}}"#,
            ),
            ("env/more.json", r#"{"timeout": 30}"#),
            ("env/region.xml", "<env><region>eu</region></env>"),
            ("data/users.csv", "name,password\nann,secret\n"),
            ("data/orders.txt", "order\no1\n"),
        ],
    );
    let plan = dir.join("plan.json");
    let profiles = json!({"acceptance": {
        "default": true, "http": {"baseUrl": "${baseUrl}"}, "variables": {"key": "k-${region}"},
        "files": ["env/acceptance.json", "env/more.json", "env/region.xml", "data/users.csv", {"file": "data/orders.txt", "sharing": "user", "onEnd": "stopUser", "advance": "user"}],
    }});
    let loaded = from_json(&plan, &profile_plan(profiles));
    let text: Vec<String> = loaded.diagnostics.iter().map(|d| d.to_string()).collect();
    assert!(text.is_empty(), "{}", text.join("\n"));
    // `bt pack` packs what the checker found.
    let mut named: Vec<&str> = loaded
        .references
        .iter()
        .map(|r| r.relative.as_str())
        .collect();
    named.sort_unstable();
    assert_eq!(
        named,
        [
            "data/orders.txt",
            "data/users.csv",
            "env/acceptance.json",
            "env/more.json",
            "env/region.xml"
        ]
    );
}

/// `advance` says when a user takes a row: `iteration` or `user`, nothing else.
#[test]
fn csv_advance_is_iteration_or_user() {
    let dir = folder(
        "csv-advance",
        &[
            ("data/users.csv", "name\nann\n"),
            ("data/people.json", r#"[{"name":"ann"}]"#),
        ],
    );
    let plan = dir.join("plan.json");
    for advance in ["iteration", "user"] {
        let profiles = json!({"local": {"default": true, "files": [
            {"file": "data/users.csv", "advance": advance},
            {"records": "data/people.json", "advance": advance},
        ]}});
        let loaded = from_json(&plan, &profile_plan(profiles));
        assert!(!loaded.has_errors(), "{advance}: {:?}", loaded.diagnostics);
    }
    let profiles = json!({"local": {"default": true, "files": [{"file": "data/users.csv", "advance": "once"}]}});
    let loaded = from_json(&plan, &profile_plan(profiles));
    assert!(loaded.has_errors(), "`once` was accepted");
    let schema = bt_plan::schema();
    assert_eq!(
        schema["$defs"]["CsvAdvance"]["enum"],
        json!(["iteration", "user"])
    );
    assert!(schema["$defs"]["Csv"]["properties"]["advance"].is_object());
    assert!(schema["$defs"]["RecordFile"]["properties"]["advance"].is_object());
}

#[test]
fn profile_file_problems_point_at_the_entry() {
    let dir = folder(
        "profile-file-problems",
        &[
            ("env/broken.json", "{\"a\": ["),
            ("env/list.json", r#"{"hosts": ["a", "b"]}"#),
            ("env/broken.xml", "<env><a></env>"),
            ("env/notes.txt", "x"),
            ("env/old.yaml", "region: eu\n"),
            ("env/good.json", r#"{"db": {"host": "db1"}, "key": "k"}"#),
            ("data/users.csv", "name,order\nann,o1\n"),
        ],
    );
    let plan = dir.join("plan.json");
    let profiles = json!({
        "acceptance": {
            "default": true, "http": {"baseUrl": "http://localhost"},
            "files": ["env/missing.json", "env/broken.json", "env/list.json", "env/broken.xml", "env/notes.txt", {"file": "data/missing.csv", "sharing": "user"}, "env/old.yaml", "env/good.json", "data/users.csv"],
        },
        "production": {"http": {"baseUrl": "http://localhost"}, "variables": {"region": "us"}},
    });
    let loaded = from_json(&plan, &profile_plan(profiles));
    let found: Vec<(&str, Severity, String, String)> = loaded
        .diagnostics
        .iter()
        .map(|d| (d.code, d.severity, d.path.clone(), d.message.clone()))
        .collect();
    for (code, path, words) in [
        (
            "missing-file",
            "profiles.acceptance.files[0]",
            "profile file `env/missing.json` does not exist",
        ),
        (
            "profile-file",
            "profiles.acceptance.files[1]",
            "is not valid JSON",
        ),
        (
            "profile-file",
            "profiles.acceptance.files[2]",
            "holds a list at `hosts`",
        ),
        (
            "profile-file",
            "profiles.acceptance.files[3]",
            "is not valid XML",
        ),
        (
            "profile-file",
            "profiles.acceptance.files[4]",
            "is not a `.json`, `.xml` or `.csv` file",
        ),
        (
            "missing-file",
            "profiles.acceptance.files[5].file",
            "CSV file `data/missing.csv` does not exist",
        ),
        (
            "profile-file",
            "profiles.acceptance.files[6]",
            "for a YAML dataset",
        ),
    ] {
        assert!(
            found.iter().any(|(c, s, p, m)| *c == code
                && *s == Severity::Error
                && p == path
                && m.contains(words)),
            "missing {code} at {path} ({words}): {found:#?}"
        );
    }
    // What a profile's files set counts when profiles are compared.
    let missing: Vec<&String> = found
        .iter()
        .filter(|(c, ..)| *c == "profile-missing-variable")
        .map(|(.., m)| m)
        .collect();
    assert_eq!(missing.len(), 2, "{found:#?}");
    assert!(
        missing
            .iter()
            .any(|m| m.contains("profile `acceptance` does not set `region`")),
        "{missing:?}"
    );
    assert!(
        missing
            .iter()
            .any(|m| m
                .contains("profile `production` does not set `db.host`, `key`, `name`, `order`")),
        "{missing:?}"
    );
    assert_eq!(found.len(), 9, "{found:#?}");
}

/// A plan with one profile `p` and flow `main`, with these browser settings.
fn browser_plan(profile: Value, overrides: Value) -> Value {
    let mut plan = profile_plan(json!({"p": {"browser": profile}}));
    plan["flows"]["main"]["overrides"] = json!({"browser": overrides});
    plan
}

#[test]
fn a_flows_browser_overrides_replace_the_profiles_settings_field_by_field() {
    let dir = bt_test_support::TestDir::new("check-browser-merge");
    let loaded = from_json(
        &dir.join("plan.json"),
        &browser_plan(
            json!({
                "viewport": {"width": 800, "height": 600}, "timeout": "5s", "navigationTimeout": "1m",
                "context": {"locale": "nl-NL", "isMobile": true, "extraHTTPHeaders": {"a": "1"}, "permissions": ["geolocation"]},
            }),
            json!({
                "timeout": "2s",
                "context": {"locale": "de-DE", "extraHTTPHeaders": {"b": "2"}, "colorScheme": "dark"},
            }),
        ),
    );
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    let plan = loaded.plan.unwrap();
    let flow = &plan.flows["main"];
    let profile = plan.effective(Some("p"), None).browser;
    let effective = plan.effective(Some("p"), Some(flow)).browser;
    assert_eq!(profile.timeout.unwrap().0.as_secs(), 5);
    assert_eq!(effective.timeout.unwrap().0.as_secs(), 2);
    // Not overridden: the profile's.
    assert_eq!(effective.viewport, profile.viewport);
    assert_eq!(effective.navigation_timeout, profile.navigation_timeout);
    assert_eq!(effective.context.is_mobile, Some(true));
    assert_eq!(effective.context.permissions, ["geolocation"]);
    // Overridden or added.
    assert_eq!(effective.context.locale.as_deref(), Some("de-DE"));
    assert!(effective.context.color_scheme.is_some());
    // A map is replaced as a whole, like any other field.
    assert_eq!(
        effective
            .context
            .extra_http_headers
            .keys()
            .collect::<Vec<_>>(),
        ["b"]
    );
    // The profile alone is unchanged by an override of another flow.
    assert_eq!(profile.context.locale.as_deref(), Some("nl-NL"));
}

#[test]
fn request_capture_is_on_unless_a_profile_or_flow_turns_it_off() {
    let dir = bt_test_support::TestDir::new("check-browser-capture");
    let effective = |profile: Value, overrides: Value| {
        let loaded = from_json(&dir.join("plan.json"), &browser_plan(profile, overrides));
        assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
        let plan = loaded.plan.unwrap();
        let flow = &plan.flows["main"];
        plan.effective(Some("p"), Some(flow)).browser.capture
    };
    assert_eq!(effective(json!({}), json!({})), None);
    assert_eq!(effective(json!({"capture": false}), json!({})), Some(false));
    assert_eq!(
        effective(json!({"capture": false}), json!({"capture": true})),
        Some(true)
    );
    assert_eq!(effective(json!({}), json!({"capture": false})), Some(false));
    let loaded = from_json(
        &dir.join("plan.json"),
        &browser_plan(json!({"capture": "no"}), json!({})),
    );
    assert!(loaded.has_errors(), "a capture that is not a boolean");
    let schema = bt_plan::schema().to_string();
    assert!(schema.contains("\"capture\""), "the schema lacks capture");
}

#[test]
fn a_headless_browser_identifies_as_chrome_unless_a_profile_or_flow_says_headless() {
    use bt_plan::model::HeadlessIdentity;
    let dir = bt_test_support::TestDir::new("check-browser-identity");
    let effective = |profile: Value, overrides: Value| {
        let loaded = from_json(&dir.join("plan.json"), &browser_plan(profile, overrides));
        assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
        let plan = loaded.plan.unwrap();
        let flow = &plan.flows["main"];
        plan.effective(Some("p"), Some(flow)).browser
    };
    let default = effective(json!({}), json!({}));
    assert_eq!(default.headless_identity, None);
    assert!(default.chrome_identity());
    let headless = effective(json!({"headlessIdentity": "headless"}), json!({}));
    assert_eq!(headless.headless_identity, Some(HeadlessIdentity::Headless));
    assert!(!headless.chrome_identity());
    let back = effective(
        json!({"headlessIdentity": "headless"}),
        json!({"headlessIdentity": "chrome"}),
    );
    assert!(back.chrome_identity());
    assert!(!effective(json!({}), json!({"headlessIdentity": "headless"})).chrome_identity());
    let loaded = from_json(
        &dir.join("plan.json"),
        &browser_plan(json!({"headlessIdentity": "firefox"}), json!({})),
    );
    assert!(
        loaded.has_errors(),
        "an identity that is neither chrome nor headless"
    );
    let schema = bt_plan::schema().to_string();
    assert!(
        schema.contains("\"headlessIdentity\""),
        "the schema lacks it"
    );
}

#[test]
fn a_new_user_gets_a_new_context_unless_a_profile_or_flow_says_reset() {
    use bt_plan::model::NewUserContext;
    let dir = bt_test_support::TestDir::new("check-browser-new-user");
    let effective = |profile: Value, overrides: Value| {
        let loaded = from_json(&dir.join("plan.json"), &browser_plan(profile, overrides));
        assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
        let plan = loaded.plan.unwrap();
        let flow = &plan.flows["main"];
        plan.effective(Some("p"), Some(flow)).browser
    };
    assert!(!effective(json!({}), json!({})).reuses_context());
    let reset = effective(json!({"newUserContext": "reset"}), json!({}));
    assert_eq!(reset.new_user_context, Some(NewUserContext::Reset));
    assert!(reset.reuses_context());
    assert!(
        !effective(
            json!({"newUserContext": "reset"}),
            json!({"newUserContext": "new"})
        )
        .reuses_context()
    );
    assert!(effective(json!({}), json!({"newUserContext": "reset"})).reuses_context());
    let loaded = from_json(
        &dir.join("plan.json"),
        &browser_plan(json!({"newUserContext": "keep"}), json!({})),
    );
    assert!(loaded.has_errors(), "neither reset nor new");
    assert!(bt_plan::schema().to_string().contains("\"newUserContext\""));
}

#[test]
fn network_throttling_is_a_devtools_preset_or_conditions_a_flow_overrides_whole() {
    use bt_plan::model::{BrowserNetwork, NetworkConditions};
    let dir = bt_test_support::TestDir::new("check-browser-network");
    let effective = |profile: Value, overrides: Value| {
        let loaded = from_json(&dir.join("plan.json"), &browser_plan(profile, overrides));
        assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
        let plan = loaded.plan.unwrap();
        let flow = &plan.flows["main"];
        plan.effective(Some("p"), Some(flow))
            .browser
            .network
            .and_then(|n| n.conditions())
    };
    assert_eq!(effective(json!({}), json!({})), None);
    // DevTools' own presets, in bytes per second.
    assert_eq!(
        effective(json!({"network": "3g"}), json!({})),
        Some(NetworkConditions {
            latency: 2000.0,
            download_throughput: 50_000.0,
            upload_throughput: 50_000.0
        })
    );
    assert_eq!(
        effective(json!({"network": "slow4g"}), json!({})),
        Some(NetworkConditions {
            latency: 562.5,
            download_throughput: 180_000.0,
            upload_throughput: 84_375.0
        })
    );
    assert_eq!(
        effective(json!({"network": "fast4g"}), json!({})),
        Some(NetworkConditions {
            latency: 165.0,
            download_throughput: 1_012_500.0,
            upload_throughput: 168_750.0
        })
    );
    // A flow's override replaces the profile's whole: `none` turns it off, and an object
    // leaves unthrottled what it does not set.
    assert_eq!(
        effective(json!({"network": "3g"}), json!({"network": "none"})),
        None
    );
    assert_eq!(
        effective(
            json!({"network": "3g"}),
            json!({"network": {"latency": "150ms"}})
        ),
        Some(NetworkConditions {
            latency: 150.0,
            download_throughput: -1.0,
            upload_throughput: -1.0
        })
    );
    assert_eq!(
        effective(
            json!({}),
            json!({"network": {"downloadKbps": 1600, "uploadKbps": 750.5}})
        ),
        Some(NetworkConditions {
            latency: 0.0,
            download_throughput: 200_000.0,
            upload_throughput: 93_812.5
        })
    );
    assert_eq!(effective(json!({"network": {}}), json!({})), None);
    // What is not valid says why, with where it is.
    for (network, says) in [
        (
            json!("4g"),
            "unknown network preset `4g`; write a preset (none, 3g, slow4g, fast4g)",
        ),
        (
            json!({"downloadKbps": 0}),
            "downloadKbps must be above 0 kbit/s",
        ),
        (
            json!({"uploadKbps": -5}),
            "uploadKbps must be above 0 kbit/s",
        ),
        (json!({"latency": "-5ms"}), "is not a duration"),
        (json!({"latency": "150"}), "has no unit"),
        (json!({"latency": "1s", "loss": 1}), "unknown key `loss`"),
        (json!(true), "the network is a preset"),
    ] {
        let loaded = from_json(
            &dir.join("plan.json"),
            &browser_plan(json!({"network": network}), json!({})),
        );
        let message = loaded
            .diagnostics
            .iter()
            .map(|d| format!("{}: {}", d.path, d.message))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            message.contains("profiles.p.browser.network") && message.contains(says),
            "{network}: {message}"
        );
    }
    // The same parsing serves `vu.browserNetwork()`; what it was given reads back the same.
    let custom: BrowserNetwork =
        serde_json::from_value(json!({"latency": "150ms", "uploadKbps": 750})).unwrap();
    assert_eq!(
        serde_json::to_value(custom).unwrap(),
        json!({"latency": "150ms", "uploadKbps": 750.0})
    );
    assert_eq!(
        serde_json::to_value(serde_json::from_value::<BrowserNetwork>(json!("slow4g")).unwrap())
            .unwrap(),
        json!("slow4g")
    );
    let schema = bt_plan::schema().to_string();
    assert!(schema.contains("\"BrowserNetwork\""), "the schema lacks it");
}

#[test]
fn screenshot_settings_merge_by_field_and_check_their_quality() {
    use bt_plan::model::{BrowserScreenshotType, BrowserScreenshots};
    let dir = bt_test_support::TestDir::new("check-browser-screenshots");
    let loaded = from_json(
        &dir.join("plan.json"),
        &browser_plan(
            json!({"screenshots": {"type": "jpeg", "quality": 60}}),
            json!({"screenshots": {"onError": false}}),
        ),
    );
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    let plan = loaded.plan.unwrap();
    let flow = &plan.flows["main"];
    assert_eq!(
        plan.effective(Some("p"), Some(flow)).browser.screenshots,
        BrowserScreenshots {
            on_error: Some(false),
            image_type: Some(BrowserScreenshotType::Jpeg),
            quality: Some(60),
        }
    );
    let loaded = from_json(
        &dir.join("plan.json"),
        &browser_plan(
            json!({"screenshots": {"type": "jpeg", "quality": 0}}),
            json!({"screenshots": {"type": "png", "quality": 50}}),
        ),
    );
    let mut found: Vec<(&str, String)> = loaded
        .diagnostics
        .iter()
        .map(|d| (d.code, d.path.clone()))
        .collect();
    found.sort();
    assert_eq!(
        found,
        [
            (
                "screenshot-quality",
                "flows.main.overrides.browser.screenshots.quality".into()
            ),
            (
                "screenshot-quality",
                "profiles.p.browser.screenshots.quality".into()
            ),
        ],
        "{found:?}"
    );
    // WebP takes a quality like JPEG, with or without its type (the default is WebP).
    for screenshots in [
        json!({"type": "webp", "quality": 85}),
        json!({"quality": 85}),
    ] {
        let loaded = from_json(
            &dir.join("plan.json"),
            &browser_plan(json!({"screenshots": screenshots}), json!({})),
        );
        assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    }
    let loaded = from_json(
        &dir.join("plan.json"),
        &browser_plan(
            json!({"screenshots": {"type": "webp", "quality": 101}}),
            json!({"screenshots": {"type": "png", "quality": 50}}),
        ),
    );
    assert_eq!(
        loaded
            .diagnostics
            .iter()
            .filter(|d| d.code == "screenshot-quality")
            .count(),
        2,
        "{:?}",
        loaded.diagnostics
    );
    let loaded = from_json(
        &dir.join("plan.json"),
        &browser_plan(json!({"screenshots": {"type": "gif"}}), json!({})),
    );
    assert!(
        loaded.has_errors(),
        "a screenshot type that is none of png, jpeg and webp"
    );
}

#[test]
fn browser_settings_reject_unknown_keys() {
    let dir = bt_test_support::TestDir::new("check-browser-keys");
    for (profile, overrides, key) in [
        (json!({"viewprt": {}}), json!({}), "viewprt"),
        (json!({"context": {"locle": "nl"}}), json!({}), "locle"),
        (json!({}), json!({"timeout": "1s", "record": {}}), "record"),
        (
            json!({"viewport": {"width": 1, "height": 1, "depth": 1}}),
            json!({}),
            "depth",
        ),
    ] {
        let loaded = from_json(&dir.join("plan.json"), &browser_plan(profile, overrides));
        let found: Vec<String> = loaded.diagnostics.iter().map(|d| d.to_string()).collect();
        assert!(
            found
                .iter()
                .any(|d| d.contains(&format!("unknown key `{key}`"))),
            "{key}: {found:?}"
        );
    }
}

#[test]
fn browser_settings_out_of_range_are_errors_with_their_place() {
    let dir = bt_test_support::TestDir::new("check-browser-values");
    let loaded = from_json(
        &dir.join("plan.json"),
        &browser_plan(
            json!({
                "viewport": {"width": 0, "height": 0},
                "timeout": "0s",
                "context": {
                    "deviceScaleFactor": 0,
                    "geolocation": {"latitude": 91, "longitude": -181, "accuracy": -1},
                },
            }),
            json!({"navigationTimeout": 0, "viewport": {"width": 1, "height": 0}}),
        ),
    );
    let found: Vec<(&str, String)> = loaded
        .diagnostics
        .iter()
        .map(|d| (d.code, d.path.clone()))
        .collect();
    for (code, path) in [
        ("viewport", "profiles.p.browser.viewport.width"),
        ("viewport", "profiles.p.browser.viewport.height"),
        ("browser-timeout", "profiles.p.browser.timeout"),
        (
            "device-scale-factor",
            "profiles.p.browser.context.deviceScaleFactor",
        ),
        (
            "geolocation",
            "profiles.p.browser.context.geolocation.latitude",
        ),
        (
            "geolocation",
            "profiles.p.browser.context.geolocation.longitude",
        ),
        (
            "geolocation",
            "profiles.p.browser.context.geolocation.accuracy",
        ),
        (
            "browser-timeout",
            "flows.main.overrides.browser.navigationTimeout",
        ),
        ("viewport", "flows.main.overrides.browser.viewport.height"),
    ] {
        assert!(
            found.iter().any(|(c, p)| *c == code && p == path),
            "missing {code} at {path}: {found:?}"
        );
    }
    assert_eq!(found.len(), 9, "{found:?}");
}

#[test]
fn page_metrics_are_a_selection_of_known_names() {
    let with = |metrics: Value| {
        let mut plan = profile_plan(json!({"local": {"browser": {"metrics": metrics}}}));
        plan["flows"]["main"]["browser"] = json!(true);
        bt_plan::json::decode::<bt_plan::model::Plan>(&plan)
    };
    for ok in [
        json!(true),
        json!(false),
        json!([]),
        json!(["FCP", "LCP", "CLS"]),
    ] {
        assert!(
            with(ok.clone()).is_ok(),
            "{ok}: {:?}",
            with(ok.clone()).err()
        );
    }
    let error = with(json!(["FCP", "TTI"])).unwrap_err();
    assert!(
        error.contains(
            "unknown page metric `TTI`; valid ones are FCP, LCP, CLS, INP, DOMContentLoaded, Load"
        ),
        "{error}"
    );
    let selected = |metrics: Value| {
        serde_json::from_value::<bt_plan::model::BrowserMetrics>(metrics)
            .unwrap()
            .selected()
    };
    assert_eq!(selected(json!(["CLS", "FCP"])), ["FCP", "CLS"]);
    assert!(selected(json!(false)).is_empty());
    assert_eq!(selected(json!(true)), bt_plan::model::DEFAULT_PAGE_METRICS);
    // A flow's override replaces the profile's list whole.
    let base = bt_plan::model::BrowserSettings {
        metrics: Some(serde_json::from_value(json!(["FCP", "LCP"])).unwrap()),
        ..Default::default()
    };
    let over = bt_plan::model::BrowserSettings {
        metrics: Some(serde_json::from_value(json!(["CLS"])).unwrap()),
        ..Default::default()
    };
    assert_eq!(over.over(&base).metrics.unwrap().selected(), ["CLS"]);
}

#[test]
fn block_and_ignore_patterns_are_checked_with_their_place() {
    let dir = bt_test_support::TestDir::new("check-browser-patterns");
    let mut plan = profile_plan(json!({"p": {
        "default": true,
        "http": {"baseUrl": "https://shop.example.com"},
        "browser": {
            "block": ["google-analytics.com", "cdn*.example.com", "example.com", "**/collect?*"],
            "ignore": ["**/collect?*", "https://x.test/#a"],
        },
    }}));
    plan["flows"]["main"]["overrides"] = json!({
        "http": {"baseUrl": "http://localhost:3000"},
        "browser": {"block": ["localhost:3000", "ads.test", "ads.test"], "ignore": []},
    });
    let loaded = from_json(&dir.join("plan.json"), &plan);
    let found: Vec<(Severity, &str, String, String)> = loaded
        .diagnostics
        .iter()
        .map(|d| (d.severity, d.code, d.path.clone(), d.message.clone()))
        .collect();
    let has = |severity: Severity, path: &str, says: &str| {
        assert!(
            found.iter().any(|(s, c, p, m)| *s == severity
                && *c == "browser-pattern"
                && p == path
                && m.contains(says)),
            "{severity:?} {path} {says}: {found:#?}"
        );
    };
    has(
        Severity::Error,
        "profiles.p.browser.block[1]",
        "`cdn*.example.com` has a `*` that is not a leading `*.`",
    );
    has(Severity::Error, "profiles.p.browser.ignore[1]", "fragment");
    // A malformed pattern's message shows valid ones.
    has(
        Severity::Error,
        "profiles.p.browser.ignore[1]",
        "for example `google-analytics.com`",
    );
    // The profile's own site, and a pattern in both lists.
    has(
        Severity::Warning,
        "profiles.p.browser.block[2]",
        "blocks `https://shop.example.com/`, the base URL",
    );
    has(
        Severity::Warning,
        "profiles.p.browser.ignore[0]",
        "block wins",
    );
    // A flow's override, against the base URL it runs with; a pattern twice.
    has(
        Severity::Warning,
        "flows.main.overrides.browser.block[0]",
        "blocks `http://localhost:3000/`",
    );
    has(
        Severity::Warning,
        "flows.main.overrides.browser.block[2]",
        "twice",
    );
    assert_eq!(found.len(), 6, "{found:#?}");

    // A flow's override replaces the profile's lists whole; `[]` clears one.
    let plan = loaded.plan.unwrap();
    let effective = plan.effective(Some("p"), Some(&plan.flows["main"])).browser;
    assert_eq!(
        effective.block_patterns(),
        ["localhost:3000", "ads.test", "ads.test"]
    );
    assert!(effective.ignore_patterns().is_empty());
    let profile = plan.effective(Some("p"), None).browser;
    assert_eq!(
        profile.ignore_patterns(),
        ["**/collect?*", "https://x.test/#a"]
    );
}

/// Connection settings the browser does not follow are said once each, where they are set,
/// and only for browser flows.
#[test]
fn browser_flows_are_told_which_connection_settings_they_do_not_follow() {
    let dir = folder("browser-network", &[]);
    let mut plan = profile_plan(json!({"p": {"default": true, "http": {
        "dnsFamily": "ipv4", "dnsServer": "10.0.0.53", "sourceAddress": "10.0.0.2",
        "hosts": {"shop.test": "127.0.0.1"}, "proxy": {"url": "http://proxy.test:3128"},
    }}}));
    let flow = plan["flows"]["main"].clone();
    plan["flows"]["web"] = flow;
    plan["flows"]["web"]["browser"] = true.into();
    plan["flows"]["web"]["overrides"] = json!({"http": {"dnsFamily": "ipv6"}});
    plan["tests"]["run"]["flows"] =
        json!([{"flow": "main", "loops": 1}, {"flow": "web", "loops": 1}]);
    let loaded = from_json(&dir.join("plan.json"), &plan);
    let said: Vec<String> = loaded
        .diagnostics
        .iter()
        .filter(|d| d.code == "browser-network")
        .map(|d| format!("{} {}", d.path, d.message))
        .collect();
    assert_eq!(said.len(), 3, "{said:#?}");
    assert!(said[0].starts_with("flows.web.overrides.http.dnsFamily `dnsFamily` applies to protocol requests only, not to browser flow `web`"), "{said:#?}");
    assert!(
        said[1].starts_with("profiles.p.http.dnsServer "),
        "{said:#?}"
    );
    assert!(
        said[2].starts_with("profiles.p.http.sourceAddress "),
        "{said:#?}"
    );
    assert!(
        loaded
            .diagnostics
            .iter()
            .all(|d| d.severity != bt_plan::diag::Severity::Error),
        "{:?}",
        loaded.diagnostics
    );
}
