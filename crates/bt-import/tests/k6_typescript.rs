use bt_import::k6;
#[test]
fn converts_async_calls_and_deferred_groups_without_executing_source() {
    let source = "import http from 'k6/http'; import {group, sleep} from 'k6'; export const options={vus:1,duration:'1s'}; export default function(){group('Page',()=>{http.get('http://localhost/',{tags:{name:'Home'}});});sleep(1);}";
    let converted = k6::convert(source).unwrap();
    assert!(converted.source.contains("await vu.transaction"));
    assert!(converted.source.contains("await __request(vu, \"GET\""));
    let dir = std::env::temp_dir().join(format!("bt-k6-convert-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("flow.ts");
    std::fs::write(&path, &converted.source).unwrap();
    let project = bt_plan::typescript::prepare(&path).unwrap();
    let script = format!(
        "process.stdout.write(eval({}));",
        serde_json::to_string(&project.evaluation_script()).unwrap()
    );
    let output = std::process::Command::new("node")
        .arg("-e")
        .arg(script)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !project
            .resolve(&String::from_utf8(output.stdout).unwrap())
            .unwrap()
            .has_errors()
    );
    let _ = std::fs::remove_dir_all(dir);
}
#[test]
fn rejects_post_request_checks_and_shared_mutation() {
    assert!(
        k6::convert("import {check} from 'k6'; export default function(){check({},{});}").is_err()
    );
    assert!(
        k6::convert("const state={count:0}; export default function(){state.count++;}")
            .unwrap_err()
            .iter()
            .any(|s| s.contains("Mutable module state"))
    );
}
