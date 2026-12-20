use bt_plan::typescript;
use bt_test_support::TestDir;
struct Fixture(TestDir);
impl Fixture {
    fn new() -> Self {
        Self(TestDir::new("typescript"))
    }
    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}
fn evaluate(project: &typescript::Project) -> String {
    let script = format!(
        "process.stdout.write(eval({}));",
        serde_json::to_string(&project.evaluation_script()).unwrap()
    );
    let result = std::process::Command::new("node")
        .arg("-e")
        .arg(script)
        .output()
        .expect("Node is needed for loader JS contract tests, not for the product runtime");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}
#[test]
fn modules_strip_types_resolve_imports_and_validate_native_config() {
    let f = Fixture::new();
    f.write("breaktest.config.ts",r#"import {defineProject} from 'breaktest'; import purchase from './flows/purchase'; export default defineProject({profiles:{local:{http:{baseUrl:'http://localhost'}}},tests:{smoke:{duration:'1s',profile:'local',flows:[{flow:purchase,loops:1}]}}});"#);
    f.write("flows/purchase.ts",r#"import {flow} from 'breaktest'; import {headers} from '../shared'; type ID=string; export default flow({name:'Purchase',onError:'continue'},async(vu)=>{const path:ID='/cart';await vu.get(path,{headers});});"#);
    f.write(
        "shared.ts",
        "export const headers = {Accept: 'application/json'} as const;",
    );
    let project = typescript::prepare(&f.0).unwrap();
    assert_eq!(project.files.len(), 3);
    assert!(project.files.iter().all(|m| !m.source_map.is_empty()));
    assert!(project.files.iter().any(|m| !m.calls.is_empty()));
    let loaded = project.resolve(&evaluate(&project)).unwrap();
    assert!(!loaded.has_errors());
    let plan = loaded.plan.unwrap();
    assert_eq!(plan.flows.len(), 1);
    assert_eq!(
        plan.tests["smoke"].flows[0].flow,
        "flows/purchase.ts#default"
    );
    assert_eq!(
        plan.flows["flows/purchase.ts#default"].name.as_deref(),
        Some("Purchase")
    );
}
#[test]
fn a_flow_the_configuration_imports_belongs_to_the_project_without_a_test() {
    let f = Fixture::new();
    f.write("breaktest.config.ts", "import {defineProject} from 'breaktest';\nimport {browse} from './flows/browse';\nimport type {Shape} from './types';\nimport {type Other} from './more';\nimport {Gone} from './declared';\nexport default defineProject({profiles:{local:{default:true}},tests:{}});");
    f.write(
        "flows/browse.ts",
        "import {flow} from 'breaktest';\nexport const browse = flow({name:'Browse'}, async vu => {});",
    );
    f.write("types.ts", "export interface Shape { a: string }");
    f.write("more.ts", "export interface Other { a: string }");
    // Only a declaration file: an import of its types names no module to load.
    f.write("declared.d.ts", "export interface Gone { a: string }");
    let project = typescript::prepare(&f.0).unwrap();
    let mut files: Vec<&str> = project.files.iter().map(|m| m.path.as_str()).collect();
    files.sort();
    assert_eq!(files, ["breaktest.config.ts", "flows/browse.ts"]);
    let script = format!(
        "process.stdout.write(eval({}));",
        serde_json::to_string(&project.evaluation_script_with_flows(&Default::default())).unwrap()
    );
    let result = std::process::Command::new("node")
        .arg("-e")
        .arg(script)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let loaded = project
        .resolve(std::str::from_utf8(&result.stdout).unwrap())
        .unwrap();
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    let plan = loaded.plan.unwrap();
    assert!(plan.tests.is_empty());
    assert_eq!(
        plan.flows["flows/browse.ts#browse"].name.as_deref(),
        Some("Browse")
    );
}
#[test]
fn static_check_never_evaluates_configuration() {
    let f = Fixture::new();
    f.write(
        "breaktest.config.ts",
        "throw new Error('do not execute me'); export default {};",
    );
    let checked = bt_plan::check(&f.0);
    assert!(!checked.has_errors());
    assert!(checked.plan.is_none());
    assert!(checked.diagnostics.is_empty());
}
#[test]
fn unsupported_imports_cycles_and_top_level_await_are_diagnostics() {
    let f = Fixture::new();
    for source in [
        "import fs from 'node:fs';export default fs;",
        "export default await Promise.resolve({});",
        "const x=import('./other');export default x;",
    ] {
        f.write("breaktest.config.ts", source);
        assert!(typescript::prepare(&f.0).is_err());
    }
    f.write(
        "breaktest.config.ts",
        "import {a} from './other';export default a;",
    );
    f.write("other.ts", "import a from './breaktest.config';export {a};");
    assert_eq!(
        typescript::prepare(&f.0).unwrap_err()[0].code,
        "ts-import-cycle"
    );
}
#[test]
fn unsaved_buffers_and_standalone_flow_options_work() {
    let f = Fixture::new();
    f.write("flow.ts", "broken file");
    let mut buffers = bt_plan::Buffers::new();
    buffers.insert(f.0.join("flow.ts"),"import {flow} from 'breaktest';export const options={duration:'2s'};export default flow({name:'One'},async vu=>{await vu.sleep('1ms');});".into());
    let project = typescript::prepare_buffers(&f.0.join("flow.ts"), buffers).unwrap();
    let loaded = project.resolve(&evaluate(&project)).unwrap();
    assert_eq!(
        loaded.plan.as_ref().unwrap().tests["default"]
            .duration
            .0
            .as_secs(),
        2
    );
}
#[test]
fn packed_project_lists_native_data_without_executing_configuration() {
    let f = Fixture::new();
    f.write("flow.ts","import {flow} from 'breaktest';export default flow({name:'Packed'},async vu=>{await vu.sleep('1ms');});");
    let project = typescript::prepare(&f.0.join("flow.ts")).unwrap();
    let packed = project
        .pack(&evaluate(&project), &f.0.join("project.btz"))
        .unwrap();
    let loaded = bt_plan::check(&packed.output);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    assert_eq!(
        loaded.plan.as_ref().unwrap().flows["default"]
            .name
            .as_deref(),
        Some("Packed")
    );
}
#[test]
fn invalid_resolved_configuration_is_rejected() {
    let f = Fixture::new();
    f.write("flow.ts", "export default {};");
    let project = typescript::prepare(&f.0.join("flow.ts")).unwrap();
    assert!(
        project
            .resolve(r#"{"tests":{"x":{"duration":"garbage","flows":[]}}}"#)
            .is_err()
    );
}
#[test]
fn explicit_inputs_and_assets_survive_resolved_pack() {
    let f = Fixture::new();
    f.write("breaktest.config.ts","import {defineProject,env} from 'breaktest';import flow from './flow';export default defineProject({assets:['data/extra.json'],profiles:{local:{http:{baseUrl:env('BASE_URL')}}},tests:{x:{duration:'1s',profile:'local',flows:[{flow,loops:1}]}}});");
    f.write("flow.ts","import {flow,csv} from 'breaktest';const rows=csv('data/users.csv');export default flow({name:'Rows'},async vu=>{const row=rows.next(vu);await vu.get('/'+row.id);});");
    f.write("data/users.csv", "id\n1\n");
    f.write("data/extra.json", "{\"value\":1}");
    let project = typescript::prepare(&f.0).unwrap();
    let script = project.evaluation_script_with_inputs(&std::collections::BTreeMap::from([(
        "BASE_URL".into(),
        "http://localhost".into(),
    )]));
    let output = std::process::Command::new("node")
        .arg("-e")
        .arg(format!(
            "process.stdout.write(eval({}));",
            serde_json::to_string(&script).unwrap()
        ))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let packed = project
        .pack(
            std::str::from_utf8(&output.stdout).unwrap(),
            &f.0.join("project.btz"),
        )
        .unwrap();
    assert!(packed.files.contains(&"data/users.csv".to_owned()));
    assert!(packed.files.contains(&"data/extra.json".to_owned()));
    let archive = bt_plan::archive::Archive::open(&packed.output).unwrap();
    assert!(
        archive
            .manifest
            .files
            .keys()
            .any(|p| p.ends_with("data/users.csv"))
    );
}
#[test]
fn generated_native_types_remain_current() {
    assert_eq!(
        typescript::native_declarations(),
        include_str!("../../../packages/breaktest/native.d.ts")
    );
}

#[test]
fn runtime_scripts_share_module_initialization_and_preserve_inputs_and_source() {
    let f = Fixture::new();
    f.write("breaktest.config.ts","import {defineProject} from 'breaktest'; import a from './a';import b from './b';import c from './c';export default defineProject({tests:{all:{duration:'1s',flows:[{flow:a,loops:1},{flow:b,loops:1},{flow:c,loops:1}]}}});");
    f.write("shared.ts","import {env} from 'breaktest';globalThis.__initCount=(globalThis.__initCount||0)+1;export const path=env('PATH');");
    for name in ["a", "b", "c"] {
        f.write(&format!("{name}.ts"),&format!("import {{flow}} from 'breaktest';import {{path}} from './shared';export default flow({{name:'{name}'}},async vu=>{{await vu.get(path,{{id:'{name}'}});}});"));
    }
    let project = typescript::prepare(&f.0).unwrap();
    let script = project.evaluation_script_with_inputs(&std::collections::BTreeMap::from([(
        "PATH".into(),
        "/snapshot".into(),
    )]));
    let evaluated = std::process::Command::new("node")
        .arg("-e")
        .arg(format!(
            "process.stdout.write(eval({}));",
            serde_json::to_string(&script).unwrap()
        ))
        .output()
        .unwrap();
    assert!(
        evaluated.status.success(),
        "{}",
        String::from_utf8_lossy(&evaluated.stderr)
    );
    let loaded = project
        .resolve(std::str::from_utf8(&evaluated.stdout).unwrap())
        .unwrap();
    let scripts = loaded
        .plan
        .unwrap()
        .flows
        .into_values()
        .map(|f| f.script.inline.unwrap())
        .collect::<Vec<_>>();
    let runtime = format!(
        "(async()=>{{const calls=[];const vu={{get:async(path,opts,site)=>calls.push({{path,source:site.source}})}};for(const source of {}){{const main=new Function(source+';return main;')();await main(vu);}}process.stdout.write(JSON.stringify({{count:globalThis.__initCount,calls}}));}})().catch(e=>{{console.error(e);process.exit(1)}})",
        serde_json::to_string(&scripts).unwrap()
    );
    let output = std::process::Command::new("node")
        .arg("-e")
        .arg(runtime)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["count"], 1);
    assert_eq!(result["calls"].as_array().unwrap().len(), 3);
    for call in result["calls"].as_array().unwrap() {
        assert_eq!(call["path"], "/snapshot");
        assert_eq!(call["source"][0], "@ts");
        assert_eq!(call["source"].as_array().unwrap().len(), 5);
        assert_eq!(call["source"][4].as_str().unwrap().len(), 64);
    }
    assert_eq!(
        project.recording_uses(),
        typescript::RecordingUses {
            ids: vec!["a".into(), "b".into(), "c".into()],
            uncertain: vec![]
        }
    );
}

#[test]
fn explicit_assets_reject_missing_and_escaping_paths() {
    let f = Fixture::new();
    f.write("flow.ts", "export default {};");
    let project = typescript::prepare(&f.0.join("flow.ts")).unwrap();
    for asset in ["missing.json", "../outside.json", "/etc/passwd"] {
        let json = serde_json::json!({"assets":[asset]}).to_string();
        assert!(project.resolve(&json).is_err());
    }
}

#[test]
fn only_a_final_await_in_the_flow_body_can_release_a_sleeping_user() {
    let f = Fixture::new();
    for (body, marked) in [
        ("await vu.sleep({random: {min: '5s', max: '15s'}});", true),
        ("await vu.sleep('1s'); vu.sample('after', 1);", false),
        (
            "try { await vu.sleep('1s'); } finally { vu.sample('done', 1); }",
            false,
        ),
        (
            "await vu.transaction('tx', async () => { await vu.sleep('1s'); });",
            false,
        ),
        (
            "await vu.background('bg', async bg => { await bg.sleep('1s'); });",
            false,
        ),
        (
            "const helper = async () => { await vu.sleep('1s'); }; await helper();",
            false,
        ),
    ] {
        f.write(
            "breaktest.config.ts",
            &format!("import {{ flow }} from 'breaktest'; export default flow({{}}, async vu => {{ {body} }});"),
        );
        let project = typescript::prepare(&f.0).unwrap();
        let code = &project.files[0].code;
        assert_eq!(code.contains("__btTailBody("), marked, "{code}");
    }
}

#[test]
fn receivers_follow_symbols_callbacks_and_aliases_not_spelling() {
    let f = Fixture::new();
    f.write(
        "breaktest.config.ts",
        r#"import {flow as scenario, type VU as User, csv as rows} from 'breaktest';
const data = rows('a.csv');
function helper(client: User) { return client.get('/helper'); }
export default scenario({}, async (user) => {
  const alias = user;
  await alias.get('/alias');
  await user.background('poll', async (bg) => { await bg.get('/bg'); });
  user.csv('b.csv');
  const vu = {get(path: string) {return path;}};
  vu.get('/ordinary');
});"#,
    );
    f.write("a.csv", "id\n1\n");
    f.write("b.csv", "id\n2\n");
    let project = typescript::prepare(&f.0).unwrap();
    let code = &project.files[0].code;
    assert_eq!(code.matches("__btSite(").count(), 3, "{code}");
    assert_eq!(project.files[0].assets, ["a.csv", "b.csv"]);
    let output = f.0.join("out.btz");
    let packed = project.pack(&evaluate(&project), &output).unwrap();
    assert!(packed.files.contains(&"b.csv".into()));
}

#[test]
fn only_proven_extraction_reads_get_the_http_hint() {
    let f = Fixture::new();
    f.write(
        "breaktest.config.ts",
        r#"import {flow} from 'breaktest';
export default flow({}, async vu => {
  const snapshot = await vu.get('/snapshot');
  const later = () => snapshot.extracted.token;
  const direct = (await vu.get('/direct')).extracted.token;
  const mixed = await vu.get('/mixed');
  use(mixed.extracted.token, mixed.text());
  const alias = await vu.get('/alias');
  use(alias.extracted);
  const escape = await vu.get('/escape');
  use(escape);
});
export const dynamicFlow = flow({}, async vu => {
  const dynamic = await vu.get('/eval'); eval('dynamic.text()');
});"#,
    );
    let project = typescript::prepare(&f.0).unwrap();
    // The local snapshot and the unnamed temporary are extracted-only (mask 8);
    // mixed reads body + extracted (mask 9); alias, escape, and eval keep full responses (default 15).
    let code = &project.files[0].code;
    assert_eq!(code.matches("null, 8)").count(), 2, "{code}");
    assert_eq!(code.matches("null, 9)").count(), 1, "{code}");
    assert_eq!(code.matches("null)").count(), 3, "{code}");
}

#[test]
fn secret_bindings_are_names_only_and_restored_from_archive() {
    let f = Fixture::new();
    f.write("breaktest.config.ts", r#"import {defineProject, flow, secret} from 'breaktest';
export const main = flow({}, async (vu) => {});
export default defineProject({secrets:['TOKEN'],profiles:{local:{headers:{Authorization:secret('TOKEN')}}},tests:{smoke:{profile:'local',duration:'1s',flows:[{flow:main,loops:1}]}}});"#);
    let project = typescript::prepare(&f.0).unwrap();
    let evaluated = evaluate(&project);
    let loaded = project.resolve(&evaluated).unwrap();
    assert_eq!(loaded.required_secrets, ["TOKEN"]);
    let output = f.0.join("secret.btz");
    project.pack(&evaluated, &output).unwrap();
    let loaded = bt_plan::load(&output);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    assert_eq!(loaded.required_secrets, ["TOKEN"]);
    bt_plan::archive::entry_path(&output).unwrap();
    let metadata: serde_json::Value = serde_json::from_slice(
        &bt_plan::archive::read(&output.join("breaktest.project.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        metadata["requiredSecretBindings"],
        serde_json::json!(["TOKEN"])
    );
    assert!(metadata["flows"][0]["sourceSha256"].is_string());
    assert!(
        metadata["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["role"].is_string())
    );
    let mut invalid: serde_json::Value = serde_json::from_str(&evaluated).unwrap();
    invalid["__btProject"]["secrets"] = serde_json::json!([]);
    assert!(
        project.resolve(&invalid.to_string()).err().unwrap()[0]
            .message
            .contains("must be declared")
    );
}

#[test]
fn unsupported_vu_receiver_forms_have_actionable_diagnostics() {
    for body in [
        "const {get} = user; await get('/');",
        "await user['get']('/');",
        "user = other; await user.get('/');",
    ] {
        let f = Fixture::new();
        f.write("breaktest.config.ts", &format!("import {{flow}} from 'breaktest'; export default flow({{}}, async (user) => {{{body}}});"));
        let errors = typescript::prepare(&f.0).expect_err("unsafe receiver must be diagnosed");
        assert_eq!(errors[0].code, "ts-unsupported");
        assert!(errors[0].message.contains("VU"), "{:?}", errors);
    }
}

#[test]
fn request_ids_are_read_from_the_id_option() {
    let f = Fixture::new();
    f.write("breaktest.config.ts", "import {flow} from 'breaktest'; export default flow({}, async vu => { await vu.get('/a', {id: 'a'}); await vu.get('/b', {id: 'b'}); await vu.get('/c', {json: {id: 'not-a-request'}}); });");
    let project = typescript::prepare(&f.0).unwrap();
    let uses = project.recording_uses();
    let mut ids = uses.ids.clone();
    ids.sort();
    assert_eq!(
        (ids, uses.certain()),
        (vec!["a".to_owned(), "b".to_owned()], true)
    );
}

#[test]
fn spreads_inside_headers_query_or_json_leave_the_recordings_in_use_known() {
    let f = Fixture::new();
    f.write("shared/headers.ts", "export const browserHeaders = { accept: 'text/html' };\nexport const apiHeaders = { ...browserHeaders, accept: 'application/json' };\n");
    f.write("breaktest.config.ts", "import {flow} from 'breaktest';\nimport {apiHeaders, browserHeaders} from './shared/headers';\nconst base = {q: '1'};\nexport default flow({}, async vu => {\n  await vu.get('/a', {id: 'a', headers: {...browserHeaders}});\n  await vu.post('/b', {id: `b`, headers: {...apiHeaders, 'x-token': vu.vars.t}, query: {...base}, json: {...vu.state, [vu.vars.k]: 1}});\n  await vu.get('/c');\n});\n");
    let uses = typescript::prepare(&f.0).unwrap().recording_uses();
    assert_eq!(
        uses,
        typescript::RecordingUses {
            ids: vec!["a".into(), "b".into()],
            uncertain: vec![]
        }
    );
}

#[test]
fn options_spread_from_a_constant_object_are_read_through() {
    let f = Fixture::new();
    f.write(
        "shared/options.ts",
        "export const loginOptions = { id: 'login', headers: { accept: 'application/json' } };\n",
    );
    f.write("breaktest.config.ts", "import {flow} from 'breaktest';\nimport {loginOptions} from './shared/options';\nconst common = {id: 'old'};\nconst home = {...common, name: 'Home'};\nexport default flow({}, async vu => {\n  const local = {id: 'local'};\n  await vu.post('/login', {...loginOptions, json: {}});\n  await vu.get('/', home);\n  await vu.get('/l', {...local} as const);\n  await vu.request('GET', '/x', loginOptions);\n});\n");
    let uses = typescript::prepare(&f.0).unwrap().recording_uses();
    assert!(uses.certain(), "{uses:?}");
    assert_eq!(uses.ids, ["login", "old", "local", "login"]);
}

#[test]
fn an_id_only_a_run_can_know_names_the_request() {
    let cases = [
        (
            "await vu.get('/a', {id: vu.vars.which});",
            "id: vu.vars.which",
        ),
        ("await vu.get('/a', {...options()});", "...options()"),
        ("await vu.get('/a', {[key]: 'x'});", "[key]"),
        ("await vu.get('/a', made);", "made"),
        ("await vu.get('/a', changed);", "changed"),
        ("await vu.get(...args);", "spread"),
    ];
    for (request, shown) in cases {
        let f = Fixture::new();
        f.write("flows/f.ts", &format!("import {{flow, type VU}} from 'breaktest';\nconst options = () => ({{id: 'x'}});\nconst key = 'id';\nconst args = ['/a'] as const;\nconst changed = {{id: 'a'}};\nchanged.id = 'b';\nexport default flow({{}}, async (vu: VU) => {{\n  const made = options();\n  {request}\n}});\n"));
        f.write(
            "breaktest.config.ts",
            "import f from './flows/f';\nexport default f;\n",
        );
        let uses = typescript::prepare(&f.0).unwrap().recording_uses();
        assert_eq!(uses.uncertain.len(), 1, "{request}: {uses:?}");
        assert!(
            uses.uncertain[0].starts_with("flows/f.ts:9:9: ") && uses.uncertain[0].contains(shown),
            "{request}: {:?}",
            uses.uncertain
        );
        assert!(
            uses.reason().contains("flows/f.ts:9:9"),
            "{}",
            uses.reason()
        );
    }
}

#[test]
fn two_call_sites_with_one_id_warn_naming_both_places() {
    let f = Fixture::new();
    f.write("breaktest.config.ts", "import {flow} from 'breaktest'; import {again} from './again'; export default flow({}, async vu => { for (let i = 0; i < 2; i++) { await vu.get('/a', {id: 'home'}); } await again(vu); await vu.post('/b', {id: 'other', json: {id: 'home'}}); });");
    f.write("again.ts", "import type {VU} from 'breaktest'; export async function again(vu: VU) { await vu.get('/c', {id: 'home'}); await vu.get('/d', {id: 'unique'}); }");
    let project = typescript::prepare(&f.0).unwrap();
    let found = project.duplicate_ids();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].severity, bt_plan::Severity::Warning);
    assert_eq!(found[0].code, "duplicate-id");
    // Modules are read in path order: `again.ts` has the first place, the entry the second.
    assert!(
        found[0].file.ends_with("breaktest.config.ts") && found[0].line == 1,
        "{found:?}"
    );
    assert!(
        found[0].message.contains("`home`") && found[0].message.contains("again.ts:1:"),
        "{}",
        found[0].message
    );
    // `bt check` reports it, as a warning: the project is still accepted.
    let loaded = bt_plan::check(&f.0);
    assert!(
        loaded.diagnostics.iter().any(|d| d.code == "duplicate-id"),
        "{:?}",
        loaded.diagnostics
    );
    assert!(!loaded.has_errors());
}

/// A request written directly in the array of `vu.parallel([...])` is compiled as the callback
/// `() => vu.get(…)`, so the block starts it. Nothing else is rewritten: callbacks, requests in
/// a computed array or in `Promise.all`, other calls, and methods of an ordinary object named
/// like a VU. The request keeps its place in the source.
#[test]
fn requests_written_in_a_parallel_array_become_branches() {
    let f = Fixture::new();
    let source = r#"import {flow} from 'breaktest';
export default flow({}, async (user) => {
  const other = {get(path: string) {return Promise.resolve(path);}, parallel(a: unknown[]) {return a;}};
  const alias = user;
  await user.parallel([user.get('/a'), () => user.get('/b'), alias.post('/c', {json: {}}), user.request('HEAD', '/d', {id: 'd'}), other.get('/e'), user.sleep('1s')]);
  const used = await user.parallel([user.get('/used')]);
  const computed = [user.get('/f')];
  await user.parallel(computed);
  await user.parallel([...computed, [user.get('/g')][0]], {concurrency: 1});
  await Promise.all([user.get('/h')]);
  other.parallel([user.get('/i')]);
  await user.parallel([user.parallel([user.get('/j')])]);
});"#;
    f.write("breaktest.config.ts", source);
    let project = typescript::prepare(&f.0).unwrap();
    let code = &project.files[0].code;
    for wrapped in [
        "() => user.get(\"/a\"",
        "() => alias.post(\"/c\"",
        "() => user.request(\"HEAD\", \"/d\"",
        "() => user.get(\"/j\"",
    ] {
        assert!(code.contains(wrapped), "{wrapped}: {code}");
    }
    assert_eq!(code.matches("() =>").count(), 6, "{code}");
    for kept in [
        "() => user.get(\"/b\"",
        "other.get(\"/e\")",
        "user.sleep(\"1s\")",
        "[user.get(\"/f\"",
        "[user.get(\"/g\"",
        "Promise.all([user.get(\"/h\"",
        "other.parallel([user.get(\"/i\"",
        "user.parallel([user.parallel([() => user.get(\"/j\"",
    ] {
        assert!(code.contains(kept), "{kept}: {code}");
    }
    // Mark only direct branches whose enclosing await discards the results.
    for (call, discard) in [
        ("user.get('/a')", true),
        ("alias.post('/c', {json: {}})", true),
        ("user.get('/used')", false),
        ("user.get('/b')", false),
        ("user.get('/h')", false),
    ] {
        let start = source.find(call).unwrap();
        let end = start + call.len();
        let site = format!("\"breaktest.config.ts\",\"{start}\",\"{end}\",");
        let compact = code.split_whitespace().collect::<String>();
        let (_, site_args) = compact.split_once(&site).unwrap();
        assert!(
            site_args
                .split_once(']')
                .unwrap()
                .1
                .starts_with(&format!(",{discard},")),
            "{call}: {site_args}"
        );
    }
    // The site of a wrapped request still names its place in the file as written.
    let start = source.find("user.get('/a')").unwrap();
    let end = start + "user.get('/a')".len();
    assert!(
        code.split_whitespace()
            .collect::<String>()
            .contains(&format!("\"breaktest.config.ts\",\"{start}\",\"{end}\"")),
        "{code}"
    );
}

#[test]
fn head_extractor_names_its_request_in_generated_declarations() {
    let text = bt_plan::typescript::vars_declaration([(
        "flow.ts",
        r#"vu.head("/health", { extract: { tag: { header: "etag" } } });"#,
    )]);
    assert!(text.contains("extracted by HEAD /health"));
    assert!(text.contains("tag"));
}

/// The declaration of the project's variables: all-match extractors are `string[]` (or
/// `string | string[]` next to a text source) in `ListVars`, every other known name is `string` in
/// `KnownVars` with a comment on where it comes from; a file without such words is not parsed.
#[test]
fn vars_declaration_lists_known_variables() {
    let flow = r#"await vu.get("/a", { extract: { items: { jsonpath: "$.a[*]", which: "all" }, token: { jsonpath: "$.t" }, "both": { css: "a", match: "all" } } });
await vu.get("/b", { extract: { both: { css: "b" } } });"#;
    let text = bt_plan::typescript::vars_declaration([
        ("flow.ts", flow),
        ("other.ts", "export const x = 1;"),
    ]);
    assert_eq!(
        text,
        "// Generated by bt from the project's variables.\n// `bt init-types` writes it and `bt check --typecheck` refreshes it; do not edit.\ndeclare module \"breaktest\" {\n    interface KnownVars {\n        /** extracted by GET /a, flow.ts line 1 */\n        \"token\": string;\n    }\n    interface ListVars {\n        /** extracted by GET /a, flow.ts line 1 (list: all matches); extracted by GET /b, flow.ts line 2 */\n        \"both\": string | string[];\n        /** extracted by GET /a, flow.ts line 1 (list: all matches) */\n        \"items\": string[];\n    }\n}\n"
    );
    assert!(text.starts_with(bt_plan::typescript::VARS_MARKER));
}

/// Studio's language service scans the same project and must write the same text: the fixture
/// project and its expected declaration are shared with apps/studio/tests/ts-service.test.ts.
#[test]
fn vars_declaration_of_the_shared_project_matches_studio() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/studio/tests/fixtures/vars-project");
    let expected = std::fs::read_to_string(root.join("expected-vars.d.ts")).unwrap();
    assert_eq!(bt_plan::typescript::vars_declaration_of(&root), expected);
}

#[test]
fn only_unobserved_udp_bodies_get_the_discard_hint() {
    let f = Fixture::new();
    f.write(
        "breaktest.config.ts",
        r#"import {flow} from 'breaktest';
export default flow({}, async vu => {
  await vu.udpSend({payload:"unused"});
  const size = (await vu.udpReceive({socketId:"meta"})).size;
  const local = await vu.udpReceive({socketId:"local"});
  if (local.ok) console.log(local.size);
  const body = (await vu.udpReceive({socketId:"read"})).takeBytes();
  const escaped = await vu.udpReceive({socketId:"escaped"});
  const keyed = await vu.udpReceive({socketId:"keyed"});
  return [size,body,escaped,keyed["size"]];
});
export const probe = flow({}, async vu => {
  const dynamic = await vu.udpReceive({socketId:"eval"});
  return eval("dynamic.bytes()");
});"#,
    );
    let project = typescript::prepare(&f.0).unwrap();
    let code = &project.files[0].code;
    assert_eq!(code.matches("}, \"metadata\")").count(), 3, "{code}");
    assert!(
        code.contains("\"read\" })") && code.contains("\"escaped\" })"),
        "{code}"
    );
}

#[test]
fn udp_transfers_only_a_proven_one_time_bytes_read() {
    let f = Fixture::new();
    f.write(
        "breaktest.config.ts",
        r#"import {flow} from 'breaktest';
export default flow({}, async vu => {
  const once = await vu.udpSend({payload:"one"});
  const unique = once.bytes();
  console.log(once.size, unique);
  const twice = await vu.udpReceive({socketId:"two"});
  const a = twice.bytes(), b = twice.bytes();
  const looped = await vu.udpReceive({socketId:"loop"});
  for (let i=0;i<2;i++) { const c = looped.bytes(); }
  const alias = await vu.udpReceive({socketId:"alias"});
  const d = alias.bytes(); useElsewhere(alias);
  const callback = await vu.udpReceive({socketId:"callback"});
  const read = () => { const e = callback.bytes(); return e; };
  const ordinary = {udpSend: async () => ({bytes: () => 1})};
  const mock = await ordinary.udpSend(); const custom = mock.bytes();
});"#,
    );
    let project = typescript::prepare(&f.0).unwrap();
    let code = &project.files[0].code;
    assert!(code.contains("\"one\" }, \"readOnce\")"), "{code}");
    assert_eq!(code.matches("\"readOnce\"").count(), 1, "{code}");
    assert_eq!(code.matches(".bytes()").count(), 7, "{code}");
}

#[test]
fn websocket_response_body_hints_follow_the_actual_uses() {
    let f = Fixture::new();
    f.write(
        "breaktest.config.ts",
        r#"import { flow } from "breaktest";
export default flow({}, async vu => {
    const metadata = await vu.wsSend({socketId:"ws",payload:"size"});
    console.log(metadata.size);
    const binary = await vu.wsReceive({socketId:"once"});
    const bytes = binary.bytes();
    console.log(bytes);
    const escaped = await vu.wsReceive({socketId:"keep"});
    return escaped;
});"#,
    );
    let project = typescript::prepare(&f.0).unwrap();
    let code = &project.files[0].code;
    assert_eq!(code.matches("}, \"metadata\")").count(), 1, "{code}");
    assert!(code.contains("\"once\" }, \"readOnce\")"), "{code}");
    assert!(code.contains("\"keep\" })"), "{code}");
}
/// A flow whose code calls `page`, `browserContext` or `browser` on its virtual user, in its
/// module or one it imports, is a browser flow; the `browser` option, when written, stands.
#[test]
fn browser_flows_are_found_from_their_code() {
    let f = Fixture::new();
    f.write(
        "breaktest.config.ts",
        r#"import {defineProject} from 'breaktest';
import direct from './flows/direct';
import helped from './flows/helped';
import http from './flows/http';
import declined from './flows/declined';
import declared from './flows/declared';
import named from './flows/named';
export default defineProject({tests:{all:{duration:'1s',flows:[direct,helped,http,declined,declared,named].map(flow=>({flow,loops:1}))}}});"#,
    );
    f.write("flows/direct.ts", "import {flow} from 'breaktest'; export default flow({name:'Direct'}, async vu => { const page = await vu.page(); await page.goto('/'); });");
    f.write("flows/helped.ts", "import {flow} from 'breaktest'; import {open} from '../steps/browser'; export default flow({name:'Helped'}, async vu => { await open(vu); });");
    f.write("steps/browser.ts", "import type {VU} from 'breaktest'; export async function open(vu: VU) { const context = await vu.browserContext(); return context; }");
    // An object that is not a virtual user is no browser flow.
    f.write("flows/http.ts", "import {flow} from 'breaktest'; const tab = {page: async () => 1}; export default flow({name:'Http'}, async vu => { await tab.page(); await vu.get('/'); });");
    f.write("flows/declined.ts", "import {flow} from 'breaktest'; export default flow({name:'Declined', browser: false}, async vu => { await vu.browser(); });");
    f.write("flows/declared.ts", "import {flow} from 'breaktest'; const drive = (v: any) => v.page(); export default flow({name:'Declared', browser: true}, async vu => { await drive(vu); });");
    f.write("flows/named.ts", "import {flow} from 'breaktest'; async function body(user) { const alias = user; await alias.page(); } export default flow({name:'Named'}, body);");
    let project = typescript::prepare(&f.0).unwrap();
    let loaded = project.resolve(&evaluate(&project)).unwrap();
    let plan = loaded.plan.unwrap();
    let browser = |id: &str| plan.flows[&format!("flows/{id}.ts#default")].browser;
    assert_eq!(browser("direct"), Some(true));
    assert_eq!(browser("helped"), Some(true));
    assert_eq!(browser("http"), None);
    assert_eq!(browser("declined"), Some(false));
    assert_eq!(browser("declared"), Some(true));
    assert_eq!(browser("named"), Some(true));
    assert!(project.uses_browser("flows/helped.ts"));
    assert!(!project.uses_browser("flows/http.ts"));
}
#[test]
fn the_browser_flow_option_is_a_boolean() {
    let f = Fixture::new();
    f.write(
        "breaktest.config.ts",
        "import {defineProject, flow} from 'breaktest'; const main = flow({name:'Main', browser: 'yes'} as any, async vu => {}); export default defineProject({tests:{t:{duration:'1s',flows:[{flow:main,loops:1}]}}});",
    );
    let project = typescript::prepare(&f.0).unwrap();
    let script = format!(
        "process.stdout.write(eval({}));",
        serde_json::to_string(&project.evaluation_script()).unwrap()
    );
    let result = std::process::Command::new("node")
        .arg("-e")
        .arg(script)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("flow browser must be true or false"));
}

#[test]
fn requests_whose_address_changes_without_a_name_warn_with_a_suggestion() {
    let f = Fixture::new();
    f.write(
        "breaktest.config.ts",
        r#"import {flow} from 'breaktest';
import {get} from './helper';
export default flow({}, async vu => {
    const id = vu.vars.id, q = 'x', base = 'https://shop.test', opts = {name: 'Mine'};
    await vu.get(`/users/${vu.vars.userId}/orders`);
    await vu.get(`/search?q=${q}`);
    await vu.get(`${base}/api/items`);
    await vu.get('/plain/161228022047873');
    await vu.get('https://cdn.test/v/161228022047873/a.m4s');
    await vu.get(`/users/${id}`, {name: 'User'});
    await vu.get(`/u/${id}`, opts);
    await vu.get(`/u/${id}`, {...opts});
    await vu.request("GET", "/x/" + id, {headers: {a: "b"}});
    await get(vu, `/h/${id}`, 'Helper');
});
"#,
    );
    f.write("helper.ts", "import type {VU} from 'breaktest'; export async function get(vu: VU, path: string, name: string) { await vu.get(path, { name }); }");
    let project = typescript::prepare(&f.0).unwrap();
    let found = project.unnamed_requests();
    let lines: Vec<(usize, &str)> = found.iter().map(|d| (d.line, d.message.as_str())).collect();
    assert_eq!(found.len(), 3, "{lines:#?}");
    assert!(
        found
            .iter()
            .all(|d| d.code == "request-name" && d.severity == bt_plan::Severity::Warning)
    );
    assert_eq!(found[0].line, 5);
    assert!(
        found[0]
            .message
            .contains("`name: \"/users/{userId}/orders\"`"),
        "{}",
        found[0].message
    );
    assert_eq!(found[1].line, 9);
    assert!(
        found[1].message.contains("\"/v/{id}/a.m4s\""),
        "{}",
        found[1].message
    );
    assert_eq!(found[2].line, 13);
    assert!(
        found[2].message.contains("\"/x/{id}\""),
        "{}",
        found[2].message
    );
    // `bt check` reports them as warnings: the project is accepted.
    let loaded = bt_plan::check(&f.0);
    assert_eq!(
        loaded
            .diagnostics
            .iter()
            .filter(|d| d.code == "request-name")
            .count(),
        3
    );
    assert!(!loaded.has_errors());
}
