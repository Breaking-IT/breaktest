mod common;
use bt_import::har::{self, Delay, Options, Uploads};
use serde_json::{Map, Value, json};

fn entry(
    start: &str,
    time: f64,
    method: &str,
    url: &str,
    status: u16,
    extra: serde_json::Value,
) -> serde_json::Value {
    let mut entry = json!({
        "startedDateTime": start,
        "time": time,
        "serverIPAddress": "10.0.0.1",
        "request": {"method": method, "url": url, "headers": [
            {"name": "Host", "value": "shop.example.com"},
            {"name": "User-Agent", "value": "Recorder/1.0"},
            {"name": "Accept", "value": "*/*"},
            {"name": "Cookie", "value": "session=abc"},
            {"name": ":authority", "value": "shop.example.com"}
        ]},
        "response": {"status": status, "headers": []},
        "timings": {"send": 1, "wait": time, "receive": 1}
    });
    if let (Some(target), Some(more)) = (entry.as_object_mut(), extra.as_object()) {
        for (key, value) in more {
            if key == "request" || key == "response" {
                for (k, v) in value.as_object().unwrap() {
                    target[key][k] = v.clone();
                }
            } else {
                target.insert(key.clone(), value.clone());
            }
        }
    }
    entry
}

fn recording() -> String {
    json!({"log": {"entries": [
        // First page: a redirect, then two resources fetched together.
        entry("2026-11-10T10:00:00.000Z", 100.0, "GET", "https://shop.example.com/", 302, json!({"response": {"redirectURL": "/home"}})),
        entry("2026-11-10T10:00:00.090Z", 200.0, "GET", "https://shop.example.com/home", 200, json!({})),
        entry("2026-11-10T10:00:00.300Z", 300.0, "GET", "https://shop.example.com/api/products?category=shoes&page=1", 200, json!({})),
        entry("2026-11-10T10:00:00.350Z", 100.0, "GET", "https://cdn.example.net/app.js", 200, json!({})),
        entry("2026-11-10T10:00:00.360Z", 50.0, "GET", "https://shop.example.com/logo.png", 200, json!({"_fromCache": "memory"})),
        entry("2026-11-10T10:00:00.400Z", 30.0, "GET", "wss://shop.example.com/live", 101, json!({"_resourceType": "websocket"})),
        // Ten seconds later: a form post, a failing request, an upload and a JSON post.
        entry("2026-11-10T10:00:10.600Z", 120.0, "POST", "https://shop.example.com/login?next=%2Fhome", 200, json!({"request": {"postData": {
            "mimeType": "application/x-www-form-urlencoded", "text": "user=anna&note=costs+%245+%24%7Bnot_a_var%7D"}}})),
        entry("2026-11-10T10:00:10.800Z", 80.0, "GET", "https://shop.example.com/api/missing", 404, json!({})),
        entry("2026-11-10T10:00:11.000Z", 150.0, "POST", "https://shop.example.com/upload", 200, json!({"request": {"postData": {
            "mimeType": "multipart/form-data; boundary=xyz", "params": [
                {"name": "title", "value": "My photo"},
                {"name": "photo", "value": "PNGDATA", "fileName": "my photo.png", "contentType": "image/png"}]}}})),
        entry("2026-11-10T10:00:11.300Z", 90.0, "POST", "https://shop.example.com/api/orders", 201, json!({"request": {"postData": {
            "mimeType": "application/json", "text": "{\"item\": 7, \"note\": \"a: b\"}"}}})),
    ]}})
    .to_string()
}

/// Every request of the recorded flow, in order, through transactions and parallel steps.
fn requests(plan: &Value) -> Vec<&Map<String, Value>> {
    fn walk<'a>(steps: &'a Value, out: &mut Vec<&'a Map<String, Value>>) {
        for step in steps.as_array().into_iter().flatten() {
            if let Some(request) = step["request"].as_object() {
                out.push(request);
            }
            for kind in ["transaction", "parallel"] {
                walk(&step[kind]["steps"], out);
            }
        }
    }
    let mut out = Vec::new();
    walk(&plan["flows"]["recorded"]["steps"], &mut out);
    out
}

/// The transactions of the recorded flow.
fn transactions(plan: &Value) -> Vec<&Value> {
    plan["flows"]["recorded"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|step| step.get("transaction"))
        .collect()
}

#[test]
fn the_recording_is_analysed_by_host() {
    let har = har::parse(&recording()).unwrap();
    let analysis = har::analyze(&har);
    assert_eq!(analysis.requests, 10);
    assert_eq!(
        analysis.hosts,
        vec![
            ("shop.example.com".to_owned(), 9),
            ("cdn.example.net".to_owned(), 1)
        ]
    );
    assert_eq!(analysis.uploads, vec!["my photo.png".to_owned()]);
    assert!(!analysis.explicit_transactions);
}

#[test]
fn a_recording_becomes_a_valid_plan() {
    let har = har::parse(&recording()).unwrap();
    let converted = har::convert(
        &har,
        &Options {
            name: "Shop recording".into(),
            ..Options::default()
        },
    );
    let plan = &converted.plan;
    assert_eq!(common::problems(plan), Vec::<String>::new(), "{plan:#}");
    let text = plan.to_string();
    let emitted = bt_codegen::emit(&bt_codegen::ir::decode(plan).unwrap()).unwrap();
    assert_eq!(emitted.matches("await vu.wsClose(").count(), 1);
    assert!(emitted.rfind("await vu.wsClose(").unwrap() > emitted.rfind("await vu.post(").unwrap());

    // The WebSocket handshake is retained. The cached request is omitted.
    assert_eq!(
        (converted.requests, converted.transactions),
        (9, 2),
        "{plan:#}"
    );
    assert_eq!(converted.notes.len(), 1, "{:?}", converted.notes);
    // Two transactions, split by the ten-second gap, with the recorded pause spread by 50%.
    let transactions = transactions(plan);
    assert_eq!(
        transactions
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["01_Transaction", "02_Transaction"]
    );
    assert_eq!(
        transactions[1]["delay"],
        json!({"random": {"min": "5000ms", "max": "15000ms"}}),
        "{plan:#}"
    );
    assert!(
        !text.contains("\"think\""),
        "delays belong to transactions: {plan:#}"
    );
    for default in [
        "connectTimeout",
        "responseTimeout",
        "maxConcurrency",
        "followRedirects",
        "version\":\"auto",
        "model",
        "onError",
        "enabled",
        "defaults",
        "workloads",
    ] {
        assert!(
            !text.contains(&format!("\"{default}")),
            "optional default {default} should be omitted: {plan:#}"
        );
    }
    let all = requests(plan);
    assert!(
        all.iter().all(|r| r.get("method") != Some(&json!("GET"))),
        "GET is the default: {plan:#}"
    );
    // The plan's order: the test and the profile first, shared headers, the flow last.
    let keys: Vec<&String> = plan.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        ["version", "name", "tests", "profiles", "shared", "flows"],
        "{plan:#}"
    );
    assert_eq!(plan["version"], 3);
    assert_eq!(
        plan["tests"],
        json!({"recorded": {"duration": "1h", "flows": [{"flow": "recorded", "loops": 1}]}})
    );
    let model = common::imported(plan);
    // A request is named after its path, so no name is written; each carries the id of its
    // recorded exchange, and the ids lead back to the entries of the recording.
    fn model_requests<'a>(
        steps: &'a [bt_codegen::ir::Step],
        out: &mut Vec<&'a bt_plan::model::Request>,
    ) {
        use bt_codegen::ir::Step;
        for step in steps {
            match step {
                Step::Request(r) => out.push(r),
                Step::Transaction(t) => model_requests(&t.steps, out),
                Step::Parallel(p) => model_requests(&p.steps, out),
                _ => {}
            }
        }
    }
    let mut decoded = Vec::new();
    model_requests(&model.flows["recorded"].steps, &mut decoded);
    assert_eq!(decoded.len(), 8);
    // Only the request to another host is named, after its path: unnamed, its full URL would be
    // its name.
    let named: Vec<&str> = decoded.iter().filter_map(|r| r.name.as_deref()).collect();
    assert_eq!(named, ["/app.js"], "{plan:#}");
    assert_eq!(
        all.iter().filter(|r| r.contains_key("name")).count(),
        1,
        "{plan:#}"
    );
    let ids: Vec<&str> = all.iter().map(|r| r["id"].as_str().expect("id")).collect();
    assert_eq!(
        decoded
            .iter()
            .map(|r| r.id.as_deref().unwrap())
            .collect::<Vec<_>>(),
        ids
    );
    // An id is readable: lowercase letters, digits and `-`, no more than 32, never a bare number.
    assert!(
        ids.iter().all(|id| !id.is_empty()
            && id.len() <= 32
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && id.parse::<f64>().is_err()),
        "{ids:?}"
    );
    // `id` comes after the target, the query and the header sets, before everything else.
    for request in &all {
        let keys: Vec<&str> = request.keys().map(String::as_str).collect();
        let at = keys.iter().position(|key| *key == "id").unwrap();
        assert_eq!(keys[at - 1], "useHeaders", "{keys:?}");
        assert_eq!(request["useHeaders"], json!(["browser-headers"]));
        assert!(
            keys[at + 1..]
                .iter()
                .all(|key| !["query", "path", "url", "method", "name"].contains(key)),
            "{keys:?}"
        );
    }
    let products = all.iter().find(|r| r["path"] == "/api/products").unwrap();
    assert_eq!(
        products.keys().map(String::as_str).collect::<Vec<_>>(),
        ["path", "query", "useHeaders", "id"],
        "the query comes before `id`"
    );
    assert_eq!(products["query"], json!({"category": "shoes", "page": "1"}));
    assert_eq!(
        ids.iter().collect::<std::collections::HashSet<_>>().len(),
        8,
        "{ids:?}"
    );
    // Readable: made from the request, `/` is `home`, a taken id gets `-2`.
    assert_eq!(
        ids,
        [
            "home",
            "home-2",
            "api-products",
            "app",
            "post-login",
            "api-missing",
            "post-upload",
            "post-api-orders"
        ]
    );
    let http_recordings: Vec<_> = converted
        .recorded
        .iter()
        .filter(|(_, i)| har.entries[*i].websocket.is_none())
        .collect();
    assert_eq!(
        http_recordings
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        ids
    );
    for ((_, index), request) in http_recordings.into_iter().zip(&decoded) {
        let recorded = &har
            .entries
            .iter()
            .find(|e| e.index == *index)
            .expect("entry")
            .url;
        let path = request.path.as_deref().or(request.url.as_deref()).unwrap();
        assert!(
            recorded.contains(path.split('?').next().unwrap()),
            "{recorded} is not {path}"
        );
    }
    // The same recording gives the same ids again.
    assert_eq!(
        har::convert(
            &har,
            &Options {
                name: "Again".into(),
                ..Options::default()
            }
        )
        .recorded,
        converted.recorded
    );
    // Imported once more into the plan that already holds these requests, every id is new:
    // the ids in use are read from the plan and handed to the conversion.
    let project_dir = tempfile::tempdir().unwrap();
    let config = project_dir.path().join("breaktest.config.ts");
    std::fs::write(
        &config,
        bt_codegen::emit(&bt_codegen::ir::decode(plan).unwrap()).unwrap(),
    )
    .unwrap();
    let uses = bt_plan::typescript::prepare(&config)
        .unwrap()
        .recording_uses();
    assert!(uses.certain());
    let in_use: std::collections::BTreeSet<_> = uses.ids.into_iter().collect();
    assert_eq!(
        in_use,
        converted
            .recorded
            .iter()
            .map(|(id, _)| id.clone())
            .collect()
    );
    let again = har::convert(
        &har,
        &Options {
            used_ids: in_use.clone(),
            ..Options::default()
        },
    );
    assert_eq!(again.recorded.len(), 9);
    assert!(
        again.recorded.iter().all(|(id, _)| !in_use.contains(id)),
        "{:?}",
        again.recorded
    );
    assert_eq!(
        again
            .recorded
            .iter()
            .map(|(id, _)| id)
            .collect::<std::collections::HashSet<_>>()
            .len(),
        9
    );
    assert_eq!(
        again
            .recorded
            .iter()
            .map(|(_, index)| index)
            .collect::<Vec<_>>(),
        converted
            .recorded
            .iter()
            .map(|(_, index)| index)
            .collect::<Vec<_>>()
    );
    let steps = &model.flows["recorded"].steps;
    assert!(matches!(&steps[0], bt_codegen::ir::Step::Transaction(t) if t.delay.is_none()));
    assert!(matches!(&steps[1], bt_codegen::ir::Step::Transaction(t) if t.delay.is_some()));
    // The redirect target starts on its own; the two overlapping requests are parallel.
    assert_eq!(text.matches("\"parallel\"").count(), 1, "{plan:#}");
    // Shared headers become explicitly applied groups, names in lowercase; Host, Cookie and
    // pseudo-headers are dropped.
    assert_eq!(
        plan["shared"],
        json!({"headers": {"browser-headers": {"accept": "*/*", "user-agent": "Recorder/1.0"}}})
    );
    assert_eq!(
        plan["shared"]["headers"]["browser-headers"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        ["accept", "user-agent"]
    );
    let lower = text.to_ascii_lowercase();
    assert!(
        !lower.contains("cookie") && !lower.contains("authority") && !lower.contains("\"host\""),
        "{plan:#}"
    );
    // The main origin is the base URL; the other host keeps its full URL.
    assert_eq!(
        plan["profiles"],
        json!({"recorded": {"default": true, "http": {"baseUrl": "https://shop.example.com"}}})
    );
    assert!(
        all.iter()
            .any(|r| r.get("url") == Some(&json!("https://cdn.example.net/app.js"))),
        "{plan:#}"
    );
    // Query parameters of a GET become a table; a POST keeps them in the path.
    assert!(
        all.iter()
            .any(|r| r.get("path") == Some(&json!("/login?next=%2Fhome"))
                && !r.contains_key("query")),
        "{plan:#}"
    );
    // Form, upload and raw bodies; recorded `${` is not a variable.
    let bodies: Vec<&Value> = all.iter().filter_map(|r| r.get("body")).collect();
    assert_eq!(
        bodies[0],
        &json!({"form": {"user": "anna", "note": "costs $5 $${not_a_var}"}})
    );
    assert_eq!(
        bodies[1],
        &json!({"multipart": {"fields": {"title": "My photo"}, "files": [{"name": "photo", "file": "files/my_photo.png", "filename": "my photo.png", "contentType": "image/png"}]}})
    );
    assert_eq!(
        converted.files,
        vec![("files/my_photo.png".to_owned(), b"PNGDATA".to_vec())]
    );
    assert_eq!(bodies[2], &json!("{\"item\": 7, \"note\": \"a: b\"}"));
    // The recorded 404 is accepted rather than failing every run.
    let asserts: Vec<&Value> = all.iter().filter_map(|r| r.get("assert")).collect();
    assert_eq!(asserts, [&json!([{"status": 404}])], "{plan:#}");
}

#[test]
fn options_change_hosts_names_pauses_and_uploads() {
    let har = har::parse(&recording()).unwrap();
    let options = Options {
        hosts: Some(vec!["shop.example.com".into()]),
        add_index: true,
        ignore_errors: false,
        idle_seconds: 60,
        delay: Delay::Gaussian {
            min_ms: 1000,
            max_ms: 3000,
        },
        uploads: Uploads::ReferenceOnly,
        ..Options::default()
    };
    let converted = har::convert(&har, &options);
    let plan = &converted.plan;
    let text = plan.to_string();
    assert!(
        !text.contains("cdn.example.net") && !text.contains("\"assert\""),
        "{plan:#}"
    );
    let names: Vec<&str> = requests(plan)
        .iter()
        .filter_map(|r| r.get("name").and_then(Value::as_str))
        .collect();
    assert!(
        names.contains(&"/home-002") && names.contains(&"/-001"),
        "{names:?}"
    );
    // One transaction with a 60 s idle limit, so no pause is written at all.
    assert_eq!(converted.transactions, 1);
    assert!(
        !text.contains("\"think\"") && !text.contains("\"delay\""),
        "{plan:#}"
    );
    assert!(converted.files.is_empty());
    assert!(
        converted
            .notes
            .iter()
            .any(|n| n.contains("files/my_photo.png")),
        "{:?}",
        converted.notes
    );

    let fixed = har::convert(
        &har,
        &Options {
            delay: Delay::Fixed { ms: 2000 },
            ..Options::default()
        },
    );
    assert_eq!(transactions(&fixed.plan)[1]["delay"], "2000ms");
    let gaussian = har::convert(
        &har,
        &Options {
            delay: Delay::Gaussian {
                min_ms: 1000,
                max_ms: 3000,
            },
            ..Options::default()
        },
    );
    assert_eq!(
        transactions(&gaussian.plan)[1]["delay"],
        json!({"gaussian": {"min": "1000ms", "max": "3000ms"}})
    );
    assert_eq!(common::problems(&gaussian.plan), Vec::<String>::new());
}

fn think_plan(delay: Delay, names: Option<har::ThinkVariables>) -> har::Converted {
    let options = Options {
        delay,
        think_variables: names,
        ..Options::default()
    };
    har::check_think_variables(&options).unwrap();
    har::convert(&har::parse(&recording()).unwrap(), &options)
}

fn profile_variables(plan: &Value) -> Value {
    plan["profiles"]["recorded"]["variables"].clone()
}

fn delay(converted: &har::Converted) -> Value {
    transactions(&converted.plan)[1]["delay"].clone()
}

#[test]
fn think_time_variables_replace_the_numbers_and_are_defined_in_the_profile() {
    let random = think_plan(
        Delay::Random {
            min_ms: 5000,
            max_ms: 25000,
        },
        Some(Default::default()),
    );
    assert_eq!(random.transactions, 2);
    assert_eq!(
        delay(&random),
        json!({"random": {"min": "${thinkMin}", "max": "${thinkMax}"}})
    );
    assert!(
        !random.plan.to_string().contains("5000ms"),
        "{:#}",
        random.plan
    );
    assert_eq!(
        profile_variables(&random.plan),
        json!({"thinkMin": "5s", "thinkMax": "25s"})
    );
    assert_eq!(
        random.variables,
        vec![
            ("thinkMin".to_owned(), "5s".to_owned()),
            ("thinkMax".to_owned(), "25s".to_owned())
        ]
    );
    assert_eq!(common::problems(&random.plan), Vec::<String>::new());
    // Decoded: the template form of a random delay.
    let plan = common::imported(&random.plan);
    assert!(
        matches!(&plan.flows["recorded"].steps[1], bt_codegen::ir::Step::Transaction(t) if matches!(&t.delay, Some(bt_plan::model::Think::Dynamic(bt_plan::model::DynamicDelay::Random(_)))))
    );

    let gaussian = think_plan(
        Delay::Gaussian {
            min_ms: 1500,
            max_ms: 4000,
        },
        Some(har::ThinkVariables {
            min: "pause.short".into(),
            max: "pause_long".into(),
            ..Default::default()
        }),
    );
    assert_eq!(
        delay(&gaussian),
        json!({"gaussian": {"min": "${pause.short}", "max": "${pause_long}"}})
    );
    assert_eq!(
        profile_variables(&gaussian.plan),
        json!({"pause.short": "1500ms", "pause_long": "4s"})
    );
    assert_eq!(common::problems(&gaussian.plan), Vec::<String>::new());

    let fixed = think_plan(Delay::Fixed { ms: 2000 }, Some(Default::default()));
    assert_eq!(delay(&fixed), json!("${thinkTime}"));
    assert_eq!(profile_variables(&fixed.plan), json!({"thinkTime": "2s"}));
    assert_eq!(common::problems(&fixed.plan), Vec::<String>::new());
    let custom = think_plan(
        Delay::Fixed { ms: 750 },
        Some(har::ThinkVariables {
            fixed: "wait".into(),
            ..Default::default()
        }),
    );
    assert!(
        delay(&custom) == json!("${wait}")
            && profile_variables(&custom.plan) == json!({"wait": "750ms"}),
        "{:#}",
        custom.plan
    );
    assert!(
        random
            .notes
            .iter()
            .any(|n| n.contains("`thinkMin` (5s) and `thinkMax` (25s)")),
        "{:?}",
        random.notes
    );

    // Without the option nothing changes: numbers in the transactions, no variables.
    let plain = think_plan(
        Delay::Random {
            min_ms: 5000,
            max_ms: 25000,
        },
        None,
    );
    assert!(
        delay(&plain)["random"]["min"] == "5000ms"
            && profile_variables(&plain.plan).is_null()
            && plain.variables.is_empty()
    );
}

#[test]
fn a_single_transaction_has_no_pause_and_so_no_variables() {
    let options = Options {
        delay: Delay::Random {
            min_ms: 1000,
            max_ms: 2000,
        },
        think_variables: Some(Default::default()),
        idle_seconds: 60,
        ..Options::default()
    };
    let converted = har::convert(&har::parse(&recording()).unwrap(), &options);
    assert_eq!(converted.transactions, 1);
    assert!(profile_variables(&converted.plan).is_null() && converted.variables.is_empty());
    assert!(
        converted
            .notes
            .iter()
            .any(|n| n.contains("single transaction")),
        "{:?}",
        converted.notes
    );
}

#[test]
fn think_time_variable_names_and_ranges_are_checked() {
    let with = |delay: Delay, names: har::ThinkVariables| {
        har::check_think_variables(&Options {
            delay,
            think_variables: Some(names),
            ..Options::default()
        })
    };
    let range = Delay::Random {
        min_ms: 1000,
        max_ms: 2000,
    };
    assert!(with(range.clone(), Default::default()).is_ok());
    for bad in ["", "1abc", "has space", "a}b", "${x}", "é"] {
        let error = with(
            range.clone(),
            har::ThinkVariables {
                min: bad.into(),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(
            error.contains("minimum think time") && error.contains(&format!("`{bad}`")),
            "{bad}: {error}"
        );
        assert!(
            with(
                range.clone(),
                har::ThinkVariables {
                    max: bad.into(),
                    ..Default::default()
                }
            )
            .unwrap_err()
            .contains("maximum"),
            "{bad}"
        );
        assert!(
            with(
                Delay::Fixed { ms: 1 },
                har::ThinkVariables {
                    fixed: bad.into(),
                    ..Default::default()
                }
            )
            .is_err(),
            "{bad}"
        );
    }
    // A name the fixed mode does not use is not checked there.
    assert!(
        with(
            Delay::Fixed { ms: 1 },
            har::ThinkVariables {
                min: "1 bad".into(),
                ..Default::default()
            }
        )
        .is_ok()
    );
    let same = with(
        range.clone(),
        har::ThinkVariables {
            min: "t".into(),
            max: "t".into(),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(same.contains("different variables"), "{same}");
    let order = with(
        Delay::Gaussian {
            min_ms: 3000,
            max_ms: 1000,
        },
        Default::default(),
    )
    .unwrap_err();
    assert!(
        order.contains("3s") && order.contains("longer than the maximum (1s)"),
        "{order}"
    );
    for delay in [Delay::None, Delay::AsRecorded { percent: 50 }] {
        assert!(
            with(delay, Default::default())
                .unwrap_err()
                .contains("only apply")
        );
    }
    assert!(
        har::check_think_variables(&Options {
            delay: Delay::None,
            ..Options::default()
        })
        .is_ok(),
        "off is always fine"
    );
}

#[test]
fn think_variable_names_must_match_the_delay_mode() {
    let names =
        |delay: Delay, on: bool, min: Option<&str>, max: Option<&str>, fixed: Option<&str>| {
            har::think_variable_names(
                &delay,
                on,
                (min.map(Into::into), "--think-min-var"),
                (max.map(Into::into), "--think-max-var"),
                (fixed.map(Into::into), "--think-var"),
            )
        };
    let random = Delay::Random {
        min_ms: 1,
        max_ms: 2,
    };
    let fixed = Delay::Fixed { ms: 1 };
    assert_eq!(names(random.clone(), false, None, None, None), Ok(None));
    assert_eq!(
        names(random.clone(), true, None, None, None),
        Ok(Some(Default::default()))
    );
    let given = names(
        Delay::Gaussian {
            min_ms: 1,
            max_ms: 2,
        },
        false,
        Some("a"),
        Some("b"),
        None,
    )
    .unwrap()
    .unwrap();
    assert_eq!((given.min.as_str(), given.max.as_str()), ("a", "b"));
    assert_eq!(
        names(fixed.clone(), false, None, None, Some("w"))
            .unwrap()
            .unwrap()
            .fixed,
        "w"
    );
    let error = names(random.clone(), false, None, None, Some("wait")).unwrap_err();
    assert!(error.contains("`--think-var` does not apply to the random delay, which uses `--think-min-var` and `--think-max-var`"), "{error}");
    let error = names(fixed.clone(), true, Some("a"), Some("a"), None).unwrap_err();
    assert!(
        error.contains("`--think-min-var` and `--think-max-var` do not apply to the fixed delay"),
        "{error}"
    );
    assert!(
        names(fixed, false, None, Some("b"), None)
            .unwrap_err()
            .contains("`--think-max-var` does not apply")
    );
}

#[test]
fn recorder_markers_decide_the_transactions() {
    let json = json!({"log": {"entries": [
        entry("2026-11-10T10:00:00.000Z", 50.0, "GET", "https://shop.example.com/a", 200, json!({"_breaktest": {"transactionId": "t1", "transactionName": "Open shop"}})),
        entry("2026-11-10T10:00:00.500Z", 50.0, "GET", "https://shop.example.com/b", 200, json!({"_breaktest": {"transactionId": "t1", "transactionName": "Open shop"}})),
        entry("2026-11-10T10:00:01.000Z", 50.0, "GET", "https://shop.example.com/c", 200, json!({"_breaktest": {"transactionId": "t2", "transactionName": "Search"}})),
    ]}})
    .to_string();
    let converted = har::convert(&har::parse(&json).unwrap(), &Options::default());
    assert_eq!(converted.transactions, 2);
    assert_eq!(
        transactions(&converted.plan)
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["Open shop", "Search"]
    );
}

#[test]
fn header_groups_preserve_each_recorded_request_including_preflights() {
    use bt_codegen::ir::Step;
    let mut entries = Vec::new();
    for (i, method) in ["GET", "GET", "POST", "POST", "OPTIONS"].iter().enumerate() {
        let mut headers = vec![json!({"name":"User-Agent","value":"Browser"})];
        if *method != "OPTIONS" {
            headers.push(json!({"name":"Accept","value":"application/json"}));
        }
        if *method == "POST" {
            headers.push(json!({"name":"X-Client","value":"web"}));
        }
        entries.push(entry(
            &format!("2026-11-10T10:00:0{i}.000Z"),
            10.0,
            method,
            &format!("https://shop.example.com/{i}"),
            200,
            json!({"request":{"headers":headers}}),
        ));
    }
    let recording = json!({"log":{"entries":entries}}).to_string();
    let converted = har::convert(&har::parse(&recording).unwrap(), &Options::default());
    let plan = common::imported(&converted.plan);
    assert!(plan.profiles["recorded"].headers.is_empty());
    // What every request sends is one set; the rest is the requests' own.
    assert_eq!(
        plan.shared.headers.keys().collect::<Vec<_>>(),
        ["browser-headers"]
    );
    fn requests<'a>(steps: &'a [Step], out: &mut Vec<&'a bt_plan::model::Request>) {
        for step in steps {
            match step {
                Step::Request(r) => out.push(r),
                Step::Transaction(t) => requests(&t.steps, out),
                Step::Parallel(p) => requests(&p.steps, out),
                _ => {}
            }
        }
    }
    let mut actual = Vec::new();
    requests(&plan.flows["recorded"].steps, &mut actual);
    assert_eq!(actual.len(), 5);
    for (i, r) in actual.iter().enumerate() {
        let mut merged = std::collections::BTreeMap::new();
        for group in &r.use_headers {
            for (k, v) in &plan.shared.headers[group] {
                merged.insert(k.to_ascii_lowercase(), v.clone());
            }
        }
        for (k, v) in &r.headers {
            merged.insert(k.to_ascii_lowercase(), v.clone());
        }
        let expected = entries[i]["request"]["headers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| {
                (
                    h["name"].as_str().unwrap().to_ascii_lowercase(),
                    h["value"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(merged, expected, "request {i}");
    }
}

#[test]
fn selected_recorded_origin_controls_profile_and_relative_paths() {
    let parsed = har::parse(&recording()).unwrap();
    let origins = har::analyze(&parsed).origins;
    assert_eq!(origins[0].1, "https://shop.example.com");
    assert_eq!(origins[1].1, "https://cdn.example.net");
    let target = "http://localhost:8080/staging";
    let options = Options {
        recorded_origin: Some(origins[1].1.clone()),
        base_url: Some(target.into()),
        ..Options::default()
    };
    let converted = har::convert(&parsed, &options);
    assert_eq!(
        converted.plan["profiles"]["recorded"]["http"]["baseUrl"],
        target
    );
    let requests = requests(&converted.plan);
    assert!(
        requests
            .iter()
            .any(|r| r.get("path") == Some(&json!("/app.js")))
    );
    assert!(
        requests
            .iter()
            .any(|r| r.get("url") == Some(&json!("https://shop.example.com/home")))
    );
}

#[test]
fn wizard_origins_follow_file_order_even_when_request_counts_and_timestamps_differ() {
    let recording = json!({"log": {"entries": [
        entry("2026-11-10T10:00:01.000Z", 10.0, "GET", "https://www.googletagmanager.com/gtm.js", 200, json!({})),
        entry("2026-11-10T10:00:00.100Z", 10.0, "GET", "https://shop.example.com/", 200, json!({})),
        entry("2026-11-10T10:00:00.200Z", 10.0, "GET", "https://shop.example.com/cart", 200, json!({})),
    ]}}).to_string();
    let parsed = har::parse(&recording).unwrap();
    let origins: Vec<_> = har::analyze(&parsed)
        .origins
        .into_iter()
        .map(|(_, origin)| origin)
        .collect();
    assert_eq!(
        origins,
        [
            "https://www.googletagmanager.com",
            "https://shop.example.com"
        ]
    );
    // Non-wizard callers retain their automatic most-used-origin default.
    let automatic = har::convert(&parsed, &Options::default());
    assert_eq!(
        automatic.plan["profiles"]["recorded"]["http"]["baseUrl"],
        origins[1].as_str()
    );
}

#[test]
fn sec_headers_are_kept_unless_switched_off() {
    let fetch = json!({"request": {"headers": [
        {"name": "Accept", "value": "*/*"},
        {"name": "Sec-Fetch-Mode", "value": "navigate"},
        {"name": "sec-fetch-site", "value": "same-origin"},
        {"name": "Sec-Fetch-Dest", "value": "document"},
        {"name": "SeC-CH-UA-Mobile", "value": "?0"},
        {"name": "Sec-WebSocket-Protocol", "value": "ordinary-http-header"}
    ]}});
    let recording = json!({"log": {"entries": [
        entry("2026-11-10T10:00:00.000Z", 50.0, "GET", "https://shop.example.com/", 200, fetch.clone()),
        entry("2026-11-10T10:00:01.000Z", 50.0, "GET", "https://shop.example.com/next", 200, fetch),
    ]}}).to_string();
    let parsed = har::parse(&recording).unwrap();
    assert!(Options::default().include_sec_headers);
    let kept = har::convert(&parsed, &Options::default());
    let headers = |converted: &har::Converted| -> Vec<String> {
        let mut names: Vec<String> = converted.plan["shared"]["headers"]
            .as_object()
            .into_iter()
            .flatten()
            .flat_map(|(_, set)| set.as_object().unwrap().keys().cloned())
            .collect();
        names.extend(
            requests(&converted.plan)
                .iter()
                .filter_map(|r| r.get("headers"))
                .flat_map(|h| h.as_object().unwrap().keys().cloned()),
        );
        names
    };
    for header in [
        "Sec-Fetch-Mode",
        "sec-fetch-site",
        "Sec-Fetch-Dest",
        "SeC-CH-UA-Mobile",
        "Sec-WebSocket-Protocol",
    ] {
        assert!(
            headers(&kept).contains(&header.to_ascii_lowercase()),
            "{header}: {:#}",
            kept.plan
        );
    }
    let dropped = har::convert(
        &parsed,
        &Options {
            include_sec_headers: false,
            ..Options::default()
        },
    );
    assert!(
        !dropped
            .plan
            .to_string()
            .to_ascii_lowercase()
            .contains("sec-"),
        "{:#}",
        dropped.plan
    );
    assert!(
        headers(&dropped).contains(&"accept".to_owned()),
        "{:#}",
        dropped.plan
    );
    assert_eq!(common::problems(&dropped.plan), Vec::<String>::new());
    // The option arrives from the wizard as `includeSecHeaders`, and is on when absent.
    let from_wizard: Options = serde_json::from_value(json!({"includeSecHeaders": false})).unwrap();
    assert!(!from_wizard.include_sec_headers);
    let legacy: Options = serde_json::from_value(json!({"includeSecFetch": false})).unwrap();
    assert!(!legacy.include_sec_headers);
    let absent: Options = serde_json::from_value(json!({})).unwrap();
    assert!(absent.include_sec_headers);
}

/// Ids are derived from the request alone: the last meaningful path segments and the method
/// when it is not GET, only `[a-z0-9-]`, at most 32 characters, unique with `-2`, `-3`, and
/// the same for the same recording.
#[test]
fn ids_are_readable_unique_and_stable() {
    let entry = |method: &str, url: &str| {
        format!(
            r#"{{"startedDateTime":"2024-01-01T00:00:00.000Z","time":10,"request":{{"method":"{method}","url":"{url}","headers":[]}},"response":{{"status":200,"headers":[],"content":{{"size":0,"mimeType":"text/plain"}}}}}}"#
        )
    };
    let urls = [
        ("GET", "https://x.example/api/csrf"),
        ("GET", "https://x.example/api/csrf?again=1"),
        ("POST", "https://x.example/api/orders"),
        ("GET", "https://x.example/"),
        ("GET", "https://x.example/api/users/12345/Orders.json"),
        ("GET", "https://x.example/static/9f8e7d6c5b4a/bundle.min.js"),
        (
            "DELETE",
            "https://x.example/a/b/c/Very_Long.Segment-Name-That-Goes-On-And-On/another-quite-long-segment",
        ),
        ("GET", "https://x.example/1e5"),
    ];
    let har = format!(
        r#"{{"log":{{"version":"1.2","entries":[{}]}}}}"#,
        urls.iter()
            .map(|(m, u)| entry(m, u))
            .collect::<Vec<_>>()
            .join(",")
    );
    let har = har::parse(&har).expect("a HAR");
    let ids: Vec<String> = har::convert(&har, &Options::default())
        .recorded
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(
        &ids[..5],
        [
            "api-csrf",
            "api-csrf-2",
            "post-api-orders",
            "home",
            "users-orders"
        ]
    );
    assert_eq!(ids[5], "static-bundle-min", "{ids:?}");
    assert!(
        ids[6].starts_with("delete-") && ids[6].len() <= 32,
        "{ids:?}"
    );
    assert_eq!(ids[7], "r-1e5", "{ids:?}");
    assert!(
        ids.iter().all(|id| id.len() <= 32
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')),
        "{ids:?}"
    );
    // Stable; and ids already in use are avoided.
    assert_eq!(
        har::convert(&har, &Options::default())
            .recorded
            .iter()
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>(),
        ids
    );
    let used = Options {
        used_ids: ["api-csrf".to_owned()].into(),
        ..Options::default()
    };
    assert_eq!(har::convert(&har, &used).recorded[0].0, "api-csrf-2");
}

#[test]
fn dropping_sec_headers_keeps_the_websocket_subprotocol() {
    let frames = json!([{"time":1.01, "type":"send", "opcode":1, "data":"hello"}]);
    let root = json!({"log":{"entries":[
        entry("1970-01-01T00:00:01.000Z", 5.0, "GET", "wss://shop.example.com/graphql", 101,
            json!({"_resourceType":"websocket","_webSocketMessages":frames,
                "request":{"headers":[
                    {"name":"Sec-WebSocket-Protocol","value":"graphql-transport-ws"},
                    {"name":"Sec-Fetch-Mode","value":"websocket"}
                ]}})),
    ]}});
    let options = Options {
        include_sec_headers: false,
        ..Options::default()
    };
    let converted = har::convert(&har::parse(&root.to_string()).unwrap(), &options);
    let plan = converted.plan.to_string().to_ascii_lowercase();
    assert!(
        plan.contains("sec-websocket-protocol") && plan.contains("graphql-transport-ws"),
        "{:#}",
        converted.plan
    );
    assert!(!plan.contains("sec-fetch"), "{:#}", converted.plan);
}

#[test]
fn websocket_trail_preserves_both_directions_and_replays_client_actions_in_order() {
    let frames = json!([
        {"time":1.01, "type":"send", "opcode":1, "data":"hello"},
        {"time":1.02, "type":"receive", "opcode":1, "data":"unrelated push"},
        {"time":1.03, "type":"send", "opcode":2, "data":"AP8=", "_encoding":"base64"},
        {"time":1.04, "type":"send", "opcode":9, "data":"AQI=", "_encoding":"base64"},
        {"time":1.05, "type":"receive", "opcode":10, "data":"AQI=", "_encoding":"base64"},
        {"time":1.06, "type":"send", "opcode":8, "data":"A+g=", "_encoding":"base64"}
    ]);
    let root = json!({"log":{"entries":[
        entry("1970-01-01T00:00:01.000Z", 5.0, "GET", "wss://shop.example.com/live", 101,
            json!({"_resourceType":"websocket","_webSocketMessages":frames,"_webSocketMessagesTruncated":true,
                "response":{"headers":[{"name":"Sec-WebSocket-Extensions","value":"permessage-deflate"}]}})),
        entry("1970-01-01T00:00:01.015Z", 11.0, "GET", "https://shop.example.com/status", 200, json!({})),
    ]}});
    let converted = har::convert(&har::parse(&root.to_string()).unwrap(), &Options::default());
    let recordings = bt_import::recorded::from_har(&root, &converted.recorded, "proxy");
    assert_eq!(recordings.len(), 2);
    assert_eq!(
        serde_json::to_value(&recordings[0].web_socket_messages).unwrap(),
        frames
    );
    assert!(recordings[0].web_socket_messages_truncated);
    assert!(
        converted
            .notes
            .iter()
            .any(|note| note.contains("incomplete"))
    );
    let source = bt_codegen::emit(&bt_codegen::ir::decode(&converted.plan).unwrap()).unwrap();
    let actions: Vec<_> = source
        .lines()
        .filter_map(|line| line.trim().strip_prefix("await vu."))
        .filter(|line| !line.starts_with("transaction("))
        .map(|call| {
            if call.starts_with("sleep(") {
                call
            } else {
                call.split_once('(').unwrap().0
            }
        })
        .collect();
    assert_eq!(
        actions,
        [
            "wsConnect",
            "sleep(\"5ms\");",
            "wsSend",
            "get",
            "sleep(\"4ms\");",
            "wsSend",
            "sleep(\"30ms\");",
            "wsClose",
        ],
        "{source}"
    );
    for expected in ["compression: true", "new Uint8Array([0,255])"] {
        assert!(source.contains(expected), "{expected} missing in {source}");
    }
    assert!(!source.contains("unrelated push"));
    assert!(!source.contains("at:"));
    assert!(!source.contains("vu.wsPing(") && !source.contains("vu.wsPong("));

    let mut marked = root;
    marked["log"]["entries"][0]["_webSocketMessages"][5]["_breaktest"] =
        json!({"transactionId":"close","transactionName":"Close"});
    let har = har::from_root(&marked).unwrap();
    let converted = har::convert(
        &har,
        &Options {
            delay: Delay::AsRecorded { percent: 0 },
            ..Options::default()
        },
    );
    let source = bt_codegen::emit(&bt_codegen::ir::decode(&converted.plan).unwrap()).unwrap();
    assert_eq!(
        source.matches("await vu.sleep(\"30ms\");").count(),
        1,
        "{source}"
    );
}

#[test]
fn unmarked_sse_events_join_the_transaction_they_arrived_during() {
    let mark = |id: &str, name: &str| json!({"transactionId": id, "transactionName": name});
    let json = json!({"log": {"entries": [
        entry("2026-11-10T10:00:00.000Z", 50.0, "GET", "https://shop.example.com/events", 200, json!({
            "_breaktest": mark("t1", "Open shop"),
            "response": {"content": {"mimeType": "text/event-stream"}},
            "_serverSentEvents": [
                {"time": 1794304800.0 + 0.2, "event": "hello", "id": "", "data": "1"},
                {"time": 1794304800.0 + 1.5, "event": "price", "id": "", "data": "2"},
            ],
        })),
        entry("2026-11-10T10:00:01.000Z", 50.0, "GET", "https://shop.example.com/c", 200, json!({"_breaktest": mark("t2", "Search")})),
    ]}})
    .to_string();
    let converted = har::convert(&har::parse(&json).unwrap(), &Options::default());
    // The event that arrived during Search does not reopen Open shop.
    assert_eq!(
        transactions(&converted.plan)
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["Open shop", "Search"]
    );
    let search = transactions(&converted.plan)[1].to_string();
    assert!(
        search.contains("price") && !search.contains("hello"),
        "{search}"
    );
}

#[test]
fn pairs_har_preflights_and_keeps_the_main_recording() {
    let url = "https://api.example.com/save?draft=1";
    let probe =
        json!({"request": {"headers":[{"name":"Access-Control-Request-Method","value":"POST"}]}});
    let har = har::from_root(&json!({"log":{"entries":[
        entry("2026-11-10T10:00:00.000Z", 10.0, "OPTIONS", url, 204, probe.clone()),
        entry("2026-11-10T10:00:00.011Z", 20.0, "PUT", url, 200, json!({})),
        entry("2026-11-10T10:00:00.012Z", 20.0, "POST", url, 201, json!({})),
        // An ordinary OPTIONS, a failed preflight and a different query all remain explicit.
        entry("2026-11-10T10:00:03.000Z", 1.0, "OPTIONS", url, 200, json!({})),
        entry("2026-11-10T10:00:03.002Z", 1.0, "OPTIONS", url, 403, probe.clone()),
        entry("2026-11-10T10:00:03.004Z", 1.0, "OPTIONS", "https://api.example.com/save?draft=2", 204, probe),
        entry("2026-11-10T10:00:03.010Z", 5.0, "POST", url, 201, json!({}))
    ]}})).unwrap();
    assert_eq!(har::analyze(&har).requests, 7);
    let converted = har::convert(
        &har,
        &Options {
            record_ids: true,
            ..Default::default()
        },
    );
    let separate = har::convert(
        &har,
        &serde_json::from_value(json!({"separatePreflights": true})).unwrap(),
    );
    assert_eq!(separate.requests, 7);
    assert_eq!(separate.recorded.len(), 7);
    assert!(
        requests(&separate.plan)
            .iter()
            .all(|r| !r.contains_key("preflight"))
    );
    assert!(
        separate
            .plan
            .to_string()
            .to_lowercase()
            .contains("access-control-request-method")
    );
    assert_eq!(converted.requests, 6);
    let requests = requests(&converted.plan);
    let paired: Vec<_> = requests
        .iter()
        .filter(|r| r.get("preflight") == Some(&json!(true)))
        .collect();
    assert_eq!(paired.len(), 1);
    assert_eq!(paired[0]["method"], "POST");
    assert!(
        converted
            .recorded
            .contains(&(paired[0]["id"].as_str().unwrap().into(), 2))
    );
    assert_eq!(
        requests.iter().filter(|r| r["method"] == "OPTIONS").count(),
        3
    );
    let emitted = bt_codegen::emit(&bt_codegen::ir::decode(&converted.plan).unwrap()).unwrap();
    assert!(emitted.contains("preflight: true"), "{emitted}");
}

#[test]
fn ambiguous_overlapping_requests_require_a_browser_link() {
    let url = "https://api.example.com/items";
    let mut recording = json!({"log":{"entries":[
        entry("2026-11-10T10:00:00.000Z", 100.0, "PUT", url, 200, json!({"_requestId":"one"})),
        entry("2026-11-10T10:00:00.001Z", 150.0, "PUT", url, 200, json!({})),
        entry("2026-11-10T10:00:00.005Z", 10.0, "OPTIONS", url, 204, json!({"_resourceType":"preflight"}))
    ]}});
    let import = |raw: &Value| {
        har::convert(
            &har::from_root(raw).unwrap(),
            &Options {
                record_ids: true,
                ..Default::default()
            },
        )
    };
    let unresolved = import(&recording);
    assert_eq!(unresolved.requests, 3);
    assert!(
        requests(&unresolved.plan)
            .iter()
            .all(|r| !r.contains_key("preflight"))
    );
    recording["log"]["entries"][2]["_initiator"] = json!({"type":"preflight","requestId":"one"});
    let linked = import(&recording);
    assert_eq!(linked.requests, 2);
    let requests = requests(&linked.plan);
    assert_eq!(requests[0]["preflight"], true);
    assert!(!requests[1].contains_key("preflight"));
}
