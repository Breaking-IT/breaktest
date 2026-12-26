use std::{
    fs,
    path::{Path, PathBuf},
};

fn sample() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/gatling-benchmart")
}

#[test]
fn benchmart_generates_a_project_and_can_be_merged_twice() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("shop");
    let updates = std::cell::RefCell::new(Vec::new());
    let imported = bt_import::import_typescript_with_progress(
        &sample(),
        &out,
        bt_import::Traceparent::default,
        bt_import::ImportProgress(&|stage, done, total| {
            updates.borrow_mut().push((stage, done, total))
        }),
    )
    .unwrap();
    let updates = updates.into_inner();
    assert!(updates.contains(&("Converting Gatling scenarios", 1, 1)));
    assert!(
        updates
            .iter()
            .any(|&(stage, done, total)| stage == "Checking Gatling files"
                && done == total
                && total > 0)
    );
    assert_eq!(imported.report.requests, 2);
    assert_eq!(imported.report.flows, 1);
    assert_eq!(
        imported.plan["tests"]["benchmartsimulation"]["flows"][0]["flow"],
        "shopper"
    );
    assert!(imported.report.unsupported.is_empty());
    assert!(imported.report.manual.is_empty());
    let flow = fs::read_to_string(out.join("flows/shopper.ts")).unwrap();
    for needle in [
        "categoriesRows.next(vu)",
        "vu.transaction(\"Browse catalog\"",
        "vu.vars.category",
        "$.products[0].id",
        "vu.vars.productId",
        "$.product.name",
    ] {
        assert!(flow.contains(needle), "{flow}");
    }
    assert!(bt_import::import_typescript(&sample(), &out).is_err());
    let config = out.join("breaktest.config.ts");
    for id in ["gatling-gatling-benchmart", "gatling-gatling-benchmart-2"] {
        let (folder, report) = bt_import::import_typescript_into(&sample(), &config).unwrap();
        assert_eq!(folder.file_name().unwrap(), id);
        assert_eq!(report.requests, 2);
        assert!(
            out.join(format!("imports/{id}/import-report.json"))
                .is_file()
        );
        assert!(
            out.join(format!("data/{id}/src/test/resources/categories.csv"))
                .is_file()
        );
    }
    bt_plan::typescript::prepare(&config).unwrap();
}

#[test]
fn scala_cross_file_builders_distinguish_strings_from_actions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("Requests.scala"),
        r##"
        object Requests {
            val common = Map("X-One" -> "a,b", "X-Two" -> "${trace}")
            def submit: ChainBuilder = {
                exec(http("send").post("/submit")
                    .headers(common)
                    .body(StringBody("""{"data":"#{value})"}""")).asJSON
                    .check(status.in(200,201), regex("id=(.*)").saveAs("id"),
                        header("Location").optional.saveAs("location")))
            }
        }
    "##,
    )
    .unwrap();
    fs::write(
        root.join("Test.scala"),
        r#"
        // http("ignore").get("/")
        val base = http.baseURL("https://example.test")
        val run = scenario("Order").group("Write") {
            exec(Requests.submit).pause(200.millis)
                .repeat(2)(exec(http("read").get("/${id}").check(substring("ok").exists)))
        }.exec(session => session.set("flag", true))
    "#,
    )
    .unwrap();
    fs::create_dir(root.join("target")).unwrap();
    fs::write(root.join("target/Test.scala"), "http(\"stale\").get(\"/\")").unwrap();
    let imported = bt_import::import_typescript(root, &root.join("project")).unwrap();
    assert_eq!(imported.report.requests, 2);
    let steps = &imported.plan["flows"]["order"]["steps"][0]["transaction"]["steps"];
    let send = &steps[0]["request"];
    assert_eq!(send["headers"]["X-One"], "a,b");
    assert_eq!(send["body"], r#"{"data":"${value})"}"#);
    assert_eq!(send["extract"]["id"]["regex"], "id=(.*)");
    assert_eq!(send["extract"]["location"]["required"], false);
    assert_eq!(send["assert"][0]["status"][1], 201);
    assert_eq!(steps[1]["think"], "200ms");
    assert_eq!(steps[2]["repeat"]["count"], 2);
    assert!(
        imported
            .report
            .unsupported
            .iter()
            .any(|n| n.path.starts_with("Test.scala:") && n.element == "session")
    );
}

#[test]
fn unlinked_requests_are_reported_without_creating_tests_or_copying_external_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("src");
    fs::create_dir(&root).unwrap();
    fs::write(tmp.path().join("secret.csv"), "id\n1").unwrap();
    fs::write(
        root.join("Test.kt"),
        r#"
        val recursive = exec(recursive)
        val run = scenario("run").feed(csv("../secret.csv")).exec(recursive)
        val req = http("orphan").post("/action").formParam("key", "x")
    "#,
    )
    .unwrap();
    let imported = bt_import::gatling::read(&root).unwrap();
    assert!(imported.files.is_empty());
    assert_eq!(imported.report.requests, 0);
    assert_eq!(imported.report.flows, 1);
    assert_eq!(imported.plan["flows"]["run"]["name"], "run");
    assert_eq!(imported.plan["tests"], serde_json::json!({}));
    for needle in ["Recursive", "CSV", "Unlinked"] {
        assert!(
            imported
                .report
                .unsupported
                .iter()
                .any(|n| n.reason.contains(needle))
        );
    }
}

#[test]
fn rejects_empty_and_unrelated_projects() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("Test.java"), "// http(\"x\").get(\"/\")").unwrap();
    assert!(bt_import::gatling::read(tmp.path()).is_err());
}

#[test]
fn java_request_helper_keeps_checks_added_by_the_caller() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(
        tmp.path().join("Api.java"),
        r#"
        class Api {
            static HttpRequestActionBuilder login() {
                return http("Sign in").post("/login").formParam("user", "${user}");
            }
        }
    "#,
    )
    .unwrap();
    fs::write(
        tmp.path().join("Scenario.java"),
        r#"
        class Demo extends Simulation {
            HttpProtocolBuilder protocol = http.baseUrl("https://example.test");
            ScenarioBuilder user = scenario("Login").exec(Api.login()
                .check(status().is(201), header("Location").saveAs("redirect")));
        }
    "#,
    )
    .unwrap();
    let result = bt_import::import_typescript(tmp.path(), &tmp.path().join("out")).unwrap();
    let req = &result.plan["flows"]["login"]["steps"][0]["request"];
    assert_eq!(req["assert"][0]["status"][0], 201);
    assert_eq!(req["extract"]["redirect"]["header"], "Location");
    assert_eq!(result.report.requests, 1);
    assert!(result.report.unsupported.is_empty());
}

#[test]
fn setups_group_populations_and_reuse_flows_in_declaration_order() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("Sim.scala"),
        r#"
        val first = scenario("One").exec(http("one").get("/one"))
        val second = scenario("Two").exec(http("two").get("/two"))
        val unused = scenario("Three").exec(http("three").get("/three"))
        val orphan = group("Orphan")(exec(http("extra").get("/extra")))
        setUp(second.inject(atOnceUsers(1)), first.inject(atOnceUsers(1)))
        setUp(first.inject(atOnceUsers(1)))
    "#,
    )
    .unwrap();
    let result = bt_import::import_typescript(root, &root.join("out")).unwrap();
    let tests = &result.plan["tests"];
    assert_eq!(result.report.requests, 3);
    assert_eq!(result.report.flows, 3);
    assert_eq!(tests.as_object().unwrap().len(), 2);
    assert_eq!(tests["sim"]["flows"][0]["flow"], "two");
    assert_eq!(tests["sim"]["flows"][1]["flow"], "one");
    assert_eq!(tests["sim_2"]["flows"][0]["flow"], "one");
}

#[test]
fn scala_runtime_selection_is_one_population_and_reports_the_alternatives() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for (owner, group) in [("A", "Start"), ("B", "Finish")] {
        fs::write(
            root.join(format!("{owner}.scala")),
            format!(
                r#"
            object {owner} {{
                def build: ScenarioBuilder = {{
                    val builder = new {owner}Steps()
                    scenario("Shared").exitBlockOnFail(exec(builder.run))
                }}
            }}
        "#
            ),
        )
        .unwrap();
        fs::write(root.join(format!("{owner}Steps.scala")),format!(r#"
            class {owner}Steps {{
                def run = group("{group}")(exec(http("send").post("/{owner}").body(StringBody("""{{"id":"""" + id + """"}}"""))))
            }}
        "#)).unwrap();
    }
    fs::write(
        root.join("SingleUserSimulation.scala"),
        r#"
        setUp({
            val chosen = config.app match {
                case "a" => config.mode match { case "first" => A.build }
                case "b" => B.build
            }
            chosen.inject(atOnceUsers(1))
        })
    "#,
    )
    .unwrap();
    let result = bt_import::import_typescript(root, &root.join("out")).unwrap();
    assert_eq!(result.report.flows, 2);
    assert_eq!(result.report.requests, 2);
    assert_eq!(
        result.plan["flows"]["shared"]["steps"][0]["transaction"]["name"],
        "Start"
    );
    assert_eq!(
        result.plan["flows"]["shared_2"]["steps"][0]["transaction"]["name"],
        "Finish"
    );
    let tests = &result.plan["tests"];
    assert_eq!(tests.as_object().unwrap().len(), 1);
    let populations = tests["singleusersimulation"]["flows"].as_array().unwrap();
    assert_eq!(populations.len(), 1);
    assert_eq!(populations[0]["flow"], "shared");
    assert!(
        result
            .report
            .unsupported
            .iter()
            .any(|n| n.reason.contains("shared, shared_2"))
    );
}

#[test]
fn a_scenario_library_can_merge_without_inventing_a_test() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let src = root.join("library");
    fs::create_dir(&src).unwrap();
    fs::write(src.join("Library.java"),r#"ScenarioBuilder lib = scenario("Library").exec(http("home").get("https://example.test/"));"#).unwrap();
    let out = root.join("out");
    let result = bt_import::import_typescript(&src, &out).unwrap();
    assert_eq!(result.plan["tests"], serde_json::json!({}));
    let config = out.join("breaktest.config.ts");
    bt_import::import_typescript_into(&src, &config).unwrap();
    bt_plan::typescript::prepare(&config).unwrap();
    assert!(fs::read_to_string(config).unwrap().contains("tests: {}"));
}

#[test]
fn named_urls_use_the_whole_expression_or_report_an_unresolved_endpoint() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(
        tmp.path().join("Api.java"),
        r#"
        class Api {
            String path = "/api" + "/users";
            String full = "https://example.test" + path;
            String dynamic = "/api/" + session.getString("id");
            String recursive = "/api/" + recursive;
            ScenarioBuilder user = scenario("Users")
                .exec(http("local").get(path))
                .exec(http("qualified").get(Api.full))
                .exec(http("dynamic").get(dynamic))
                .exec(http("cycle").get(recursive));
        }
    "#,
    )
    .unwrap();
    let result = bt_import::import_typescript(tmp.path(), &tmp.path().join("out")).unwrap();
    let steps = &result.plan["flows"]["users"]["steps"];
    assert_eq!(steps[0]["request"]["path"], "/api/users");
    assert_eq!(steps[1]["request"]["url"], "https://example.test/api/users");
    for i in [2, 3] {
        assert_eq!(steps[i]["request"]["url"], "https://unresolved.invalid/");
    }
    assert!(
        result
            .report
            .unsupported
            .iter()
            .any(|n| n.reason.contains("Restore computed URL"))
    );
}

#[test]
fn scala_multiline_path_stops_before_the_next_declaration() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(
        tmp.path().join("Api.scala"),
        r#"
        object Api {
            val prefix = "/api"
            val path = prefix +
                "/users"
            val user = scenario("Users").exec(http("local").get(path))
        }
    "#,
    )
    .unwrap();
    let result = bt_import::import_typescript(tmp.path(), &tmp.path().join("out")).unwrap();
    assert_eq!(
        result.plan["flows"]["users"]["steps"][0]["request"]["path"],
        "/api/users"
    );
}

#[test]
fn literal_injections_preserve_users_and_run_each_once() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("Sim.java"),
        r#"
        HttpProtocolBuilder protocol = http.baseUrl("http://localhost");
        ScenarioBuilder shop = scenario("Shop").exec(http("browse").get("/"));
        setUp(shop.injectOpen(atOnceUsers(50))).protocols(protocol);
    "#,
    )
    .unwrap();
    let out = root.join("out");
    let result = bt_import::import_typescript(root, &out).unwrap();
    assert!(result.report.unsupported.is_empty());
    assert_eq!(
        result.plan["tests"]["sim"]["flows"][0],
        serde_json::json!({"flow":"shop", "loops":1, "stages":[{"users":50}]})
    );
    let config = fs::read_to_string(out.join("breaktest.config.ts")).unwrap();
    assert!(config.contains("users: 50"), "{config}");
}

#[test]
fn separate_populations_keep_their_own_injection_and_flag_unknown_schedules() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("Sim.scala"),
        r#"
        val first = scenario("One").exec(http("one").get("/one"))
        val second = scenario("Two").exec(http("two").get("/two"))
        val pop = second.inject(rampUsers(20).during(2.minutes))
        setUp(first.inject(atOnceUsers(7)), pop)
        setUp(first.inject(atOnceUsers(10), unsupportedStep(20)))
        setUp(second.inject(atOnceUsers(config.users)))
        setUp(first.inject(constantUsersPerSec(500).during(60)).throttle(reachRps(10).in(5), holdFor(60)))
        setUp(first.inject(atOnceUsers(7)).andThen(second.inject(atOnceUsers(3))))
        setUp(first.inject(atOnceUsers(7)).protocols(httpProtocol))
    "#,
    )
    .unwrap();
    let result = bt_import::import_typescript(root, &root.join("out")).unwrap();
    let tests = &result.plan["tests"];
    assert_eq!(tests["sim"]["duration"], "3m");
    assert_eq!(tests["sim"]["flows"][0]["stages"][0]["users"], 7);
    assert_eq!(
        tests["sim"]["flows"][1]["stages"][0],
        serde_json::json!({"users":20,"ramp":"2m"})
    );
    assert_eq!(tests["sim_6"]["flows"][0]["stages"][0]["users"], 7);
    for id in ["sim_2", "sim_3", "sim_4", "sim_5"] {
        assert_eq!(tests[id]["flows"][0]["loops"], 1);
        assert!(tests[id]["flows"][0].get("stages").is_none());
    }
    assert_eq!(
        result
            .report
            .unsupported
            .iter()
            .filter(|n| n.reason.contains("Unsupported injection"))
            .count(),
        4
    );
}

#[test]
fn rate_concurrency_and_burst_steps_have_explicit_boundaries() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("Sim.java"), r#"
    HttpProtocolBuilder protocol = http.baseUrl("http://localhost");
    ScenarioBuilder shop = scenario("Shop").exec(http("browse").get("/"));
    final int users = 4;
    setUp(shop.injectOpen(nothingFor(Duration.ofMillis(100)),constantUsersPerSec(users).during(1),rampUsersPerSec(4).to(8.5).during(1)));
    setUp(shop.injectClosed(constantConcurrentUsers(2).during(1),rampConcurrentUsers(2).to(5).during(Duration.ofSeconds(2))));
    setUp(shop.injectOpen(atOnceUsers(5),rampUsers(12).during(Duration.ofSeconds(1))));
    "#).unwrap();
    let result = bt_import::import_typescript(root, &root.join("out")).unwrap();
    assert!(result.report.unsupported.is_empty());
    let tests = &result.plan["tests"];
    let open = &tests["sim"]["flows"][0];
    assert_eq!(open["model"], "open");
    assert_eq!(
        open["stages"],
        serde_json::json!([{"rate":0,"hold":"100ms"},{"rate":4.0,"hold":"1s"},{"rate":4.0,"rampTo":8.5,"ramp":"1s"},{"rate":0}])
    );
    assert_eq!(
        tests["sim_2"]["flows"][0]["stages"],
        serde_json::json!([{"users":2,"hold":"1s"},{"users":2},{"users":5,"ramp":"2s"},{"users":0}])
    );
    assert_eq!(tests["sim_3"]["flows"][1]["name"], "Shop (2)");
    assert_eq!(tests["sim_3"]["flows"][1]["stages"][0]["users"], 12);
}

#[test]
fn setup_limits_replace_the_whole_load_but_safe_chains_and_later_statements_do_not() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("Sim.scala"), r#"
        val first = scenario("One").exec(http("one").get("/one"))
        setUp(first.inject(constantUsersPerSec(500).during(60)))
            .throttle(reachRps(10).in(5), holdFor(60)).protocols(httpProtocol)
        setUp(first.inject(constantUsersPerSec(500).during(3600))).maxDuration(60)
        setUp(first.inject(atOnceUsers(7))).protocols(httpProtocol)
        setUp(first.inject(atOnceUsers(7))).assertions(global.successfulRequests.percent.is(100))
        setUp(first.inject(atOnceUsers(7)))
        val later = other.throttle(10)
        setUp(first.inject(atOnceUsers(7)),first.inject(atOnceUsers(3))).protocols(httpProtocol).customLimit(5)
    "#).unwrap();
    let result = bt_import::import_typescript(root, &root.join("out")).unwrap();
    let tests = &result.plan["tests"];
    for id in ["sim", "sim_2", "sim_6"] {
        assert_eq!(tests[id]["duration"], "1m");
        let flows = tests[id]["flows"].as_array().unwrap();
        assert_eq!(flows.len(), 1);
        assert_eq!(flows[0]["loops"], 1);
        assert!(flows[0].get("stages").is_none());
    }
    for id in ["sim_3", "sim_4", "sim_5"] {
        assert_eq!(tests[id]["flows"][0]["stages"][0]["users"], 7);
    }
    for method in ["throttle", "maxDuration", "customLimit"] {
        assert!(result.report.unsupported.iter().any(|item| {
            item.reason
                .contains(&format!("Unsupported setUp modifier {method}"))
        }));
    }
}

#[test]
fn limited_setup_keeps_distinct_populations_and_resolution_notes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("Sim.scala"), r#"
        val first = scenario("One").exec(http("one").get("/one"))
        val second = scenario("Two").exec(http("two").get("/two"))
        val third = scenario("Three").exec(http("three").get("/three"))
        val fourth = scenario("Four").exec(http("four").get("/four"))
        val chosen = config.app match { case "a" => first case "b" => fourth }
        setUp(first.inject(atOnceUsers(8)), second.inject(atOnceUsers(4)), third.inject(atOnceUsers(2)), missing, chosen.inject(atOnceUsers(1))).protocols(httpProtocol).maxDuration(600)
    "#).unwrap();
    let result = bt_import::import_typescript(root, &root.join("out")).unwrap();
    let flows = result.plan["tests"]["sim"]["flows"].as_array().unwrap();
    assert_eq!(flows.len(), 4);
    for (entry, id) in flows.iter().zip(["one", "two", "three", "four"]) {
        assert_eq!(entry["flow"], id);
        assert_eq!(entry["loops"], 1);
        assert!(entry.get("stages").is_none());
    }
    let notes = &result.report.unsupported;
    for message in [
        "Unsupported setUp modifier",
        "Could not resolve",
        "Runtime scenario choice",
    ] {
        assert_eq!(
            notes.iter().filter(|n| n.reason.contains(message)).count(),
            1,
            "{message}"
        );
    }
}

#[test]
fn trailing_setup_modifiers_without_parentheses_are_unsupported() {
    for suffix in [
        ".disablePauses",
        ".disablePauses\nval later = other.foo()",
        ".protocols(httpProtocol).disablePauses",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(
            root.join("Sim.scala"),
            format!(
                r#"class Sim extends Simulation {{
            val first = scenario("One").exec(http("one").get("/one"))
            setUp(first.inject(atOnceUsers(8))){suffix}
        }}"#
            ),
        )
        .unwrap();
        let result = bt_import::import_typescript(root, &root.join("out")).unwrap();
        assert!(
            result.report.unsupported.iter().any(|n| n
                .reason
                .contains("Unsupported setUp modifier disablePauses")),
            "{suffix}"
        );
        assert_eq!(result.plan["tests"]["sim"]["flows"][0]["loops"], 1);
    }
}
