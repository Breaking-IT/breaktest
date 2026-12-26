//! Exercise label inheritance and dynamic filters through real HTTP requests.
mod common;
use bt_test_support::{HttpServer, Response};
use serde_json::json;

#[test]
fn pooled_thresholds_only_observe_matching_requests() {
    let server = HttpServer::start(|_| Response::ok("ok"));
    let dir = common::temp_dir("metric-tags");
    let mut flow = common::flow_on_error(
        "continue",
        r#"
        for (const [device,ms] of [["mobile",42], ["desktop",4]]) {
            await vu.transaction("purchase",async ()=>{
                await vu.get("/checkout",{name:"checkout", tags:{device},metadata:{order:"123"},
                    after(_,sample){sample.setDuration(ms)}});
                vu.sample("cpu",3,{tags:{device},metadata:{order:"abc"}});
            },{tags:{service:"payment"}});
        }
        await vu.get("/checkout",{name:"checkout",after(_,sample){sample.setDuration(12)}});
    "#,
    );
    flow["tags"] = json!({"scenario":"shop","service":"base"});
    let mut plan = common::plan(
        &server.base_url(),
        &[("main", flow)],
        json!({
            "tags":{"build":"abc"},"duration":"10s","flows":[{"flow":"main","loops":1}],
            "thresholds":[
                {"scope":"request","metric":"p95Ms","condition":"==","limit":42,"tags":{"service":"payment","scenario":"shop","build":"abc","device":"mobile","env":"test"}},
                {"scope":"request","metric":"avgMs","condition":"==","limit":23,"tags":{"service":"payment"}},
                {"scope":"request","metric":"avgMs","condition":"==","limit":12,"tags":{"service":"base"}},
                {"scope":"transaction","metric":"errorPct","condition":"==","limit":0,"tags":{"service":"payment"}},
                {"scope":"request","metric":"avgMs","condition":"==","limit":0,"tags":{"device":" missing \n\" "}}
            ]
        }),
    );
    plan["tags"] = json!({"env":"test","build":"override"});
    let run = common::run(&common::load(&dir, &plan), "test");
    assert_eq!(run.requests(), 3, "{:?}", common::reasons(&run));
    let summary = run.to_string();
    assert!(
        summary.contains(r#"tags={"service": "payment"} AvgMs"#),
        "{summary}"
    );
    assert!(
        summary.contains(r#"tags={"service": "base"} AvgMs"#),
        "{summary}"
    );
    assert!(
        summary.contains(r#"tags={"device": " missing \n\" "} AvgMs"#),
        "{summary}"
    );
    assert_eq!(
        run.thresholds
            .results
            .iter()
            .map(|r| (r.observed, r.passed))
            .collect::<Vec<_>>(),
        vec![
            (Some(42.), true),
            (Some(23.), true),
            (Some(12.), true),
            (Some(0.), true),
            (None, false)
        ]
    );
}

#[test]
fn typescript_site_rebinds_tags_on_each_iteration() {
    let server = HttpServer::start(|_| Response::ok("ok"));
    let dir = common::temp_dir("ts-tags");
    let source = r#"
    import {flow,defineProject} from 'breaktest';
    export const main=flow({name:'main',tags:{scenario:'browse'}},async vu=>{
        for (const device of ['mobile','desktop']){
            await vu.get('/shop',{tags:{device},metadata:{id:'req-'+device},
                after(_,sample){sample.setDuration(device==='mobile'?99:5)}});
        }
    });
    export default defineProject({profiles:{local:{default:true,http:{baseUrl:'URL'}}},tests:{test:{
        duration:'10s',flows:[{flow:main,loops:1}],
        thresholds:[{scope:'request',metric:'avgMs',tags:{device:'desktop',scenario:'browse'},eq:5}]
    }}});
    "#
    .replace("URL", &server.base_url());
    let path = dir.join("breaktest.config.ts");
    std::fs::write(&path, source).unwrap();
    let project = bt_plan::typescript::prepare(&path).unwrap();
    let config = bt_engine::evaluate_project(&project.evaluation_script()).unwrap();
    let loaded = project.resolve(&config).unwrap();
    let run = common::run(&loaded, "test");
    assert_eq!(run.requests(), 2);
    assert_eq!(run.thresholds.results[0].observed, Some(5.));
}

#[test]
fn transaction_tags_preserve_inherited_binary_body_and_callback() {
    let server = HttpServer::start(|_| Response::ok("ok"));
    let dir = common::temp_dir("tagged-binary");
    let flow = common::flow_on_error(
        "continue",
        r#"
        const options = Object.create({
            body: new Uint8Array([0, 255, 17]),
            after(_, sample) { sample.setDuration(53); }
        });
        await vu.transaction("purchase", async () => {
            await vu.post("/upload", options);
        }, {tags: {service: "payment"}});
        "#,
    );
    let plan = common::plan(
        &server.base_url(),
        &[("main", flow)],
        json!({
            "duration":"10s","flows":[{"flow":"main","loops":1}],
            "thresholds":[{"scope":"request","metric":"avgMs","condition":"==","limit":53,"tags":{"service":"payment"}}]
        }),
    );
    let run = common::run(&common::load(&dir, &plan), "test");
    assert_eq!(run.requests(), 1, "{:?}", common::reasons(&run));
    assert_eq!(server.requests()[0].body, [0, 255, 17]);
    assert_eq!(run.thresholds.results[0].observed, Some(53.));
}
