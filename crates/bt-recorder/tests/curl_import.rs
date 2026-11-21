use bt_recorder::curl;
use serde_json::{Map, Value, json};
use std::path::Path;

fn errors(plan: &Value, dir: &Path) -> Vec<String> {
    let loaded = bt_plan::from_json(&dir.join("plan.json"), plan);
    loaded
        .diagnostics
        .iter()
        .filter(|d| d.severity == bt_plan::Severity::Error)
        .map(|d| format!("{d}"))
        .collect()
}

/// The requests of the converted plan, in order.
fn requests(plan: &Value) -> Vec<&Map<String, Value>> {
    plan["flows"]["recorded"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|t| t["transaction"]["steps"].as_array().unwrap())
        .map(|step| step["request"].as_object().unwrap())
        .collect()
}

fn http(plan: &Value) -> &Value {
    &plan["profiles"]["recorded"]["http"]
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("bt-curl-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn shell_words_follow_posix_quoting() {
    let commands = curl::split_commands("curl 'a b' \"c \\\"d\\\" $x\" $'e\\n\\x41' f\\ g \\\n  -H x # comment\ncurl two && curl three; curl four").unwrap();
    assert_eq!(
        commands[0],
        vec!["curl", "a b", "c \"d\" $x", "e\nA", "f g", "-H", "x"]
    );
    assert_eq!(commands.len(), 4);
    assert_eq!(commands[3], vec!["curl", "four"]);
    assert!(curl::split_commands("curl 'open").is_err());
}

#[test]
fn a_browser_copy_becomes_a_valid_plan() {
    let dir = temp("browser");
    let command = r#"curl 'https://shop.example.com/api/orders?draft=1' \
  -H 'accept: application/json' \
  -H 'content-type: application/json' \
  -b 'session=abc123; theme=dark' \
  -A 'Mozilla/5.0 Test' \
  -e 'https://shop.example.com/cart' \
  --data-raw '{"item":7,"note":"${not_a_var}"}' \
  --compressed"#;
    let converted = curl::convert(command, &dir, "Order").unwrap();
    let plan = &converted.plan;
    assert_eq!(errors(plan, &dir), Vec::<String>::new(), "{plan:#}");
    assert_eq!(converted.requests, 1);
    let request = requests(plan)[0];
    assert_eq!(request["method"], "POST");
    assert_eq!(request["path"], "/api/orders?draft=1");
    let headers = &request["headers"];
    assert_eq!(
        headers["cookie"], "session=abc123; theme=dark",
        "the cookie is sent as given: {plan:#}"
    );
    assert!(
        headers["user-agent"] == "Mozilla/5.0 Test"
            && headers["referer"] == "https://shop.example.com/cart",
        "{plan:#}"
    );
    assert_eq!(request["body"], r#"{"item":7,"note":"$${not_a_var}"}"#);
    // Redirects are not followed unless asked, so curl without -L writes nothing.
    assert!(!plan.to_string().contains("followRedirects"), "{plan:#}");
    // A curl command is not a recording: no request ids, and no name beside the path.
    assert!(
        !request.contains_key("id") && converted.recorded.is_empty(),
        "{plan:#}"
    );
    assert!(!request.contains_key("name"), "{plan:#}");
    assert_eq!(
        plan.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["version", "name", "tests", "profiles", "flows"]
    );
    assert!(plan["version"] == 3 && plan["name"] == "Order", "{plan:#}");
    assert_eq!(
        plan["tests"],
        json!({"recorded": {"duration": "1h", "flows": [{"flow": "recorded", "loops": 1}]}})
    );
    assert_eq!(
        plan["profiles"],
        json!({"recorded": {"default": true, "http": {"baseUrl": "https://shop.example.com"}}})
    );
    assert!(converted.notes.is_empty(), "{:?}", converted.notes);
}

#[test]
fn data_options_form_encode_and_join_as_curl_does() {
    let dir = temp("data");
    std::fs::write(dir.join("payload.txt"), "line1\nline2").unwrap();
    let converted = curl::convert("curl -d a=1 --data-urlencode 'b=x y&z' --data-urlencode =solo -d @payload.txt http://localhost:8080/form", &dir, "Form").unwrap();
    let plan = &converted.plan;
    assert_eq!(errors(plan, &dir), Vec::<String>::new(), "{plan:#}");
    let form = &requests(plan)[0]["body"]["form"];
    assert_eq!(form["b"], "x y&z", "{plan:#}");
    assert!(
        form.to_string().contains("line1line2"),
        "@file drops newlines for -d: {plan:#}"
    );

    let get = curl::convert(
        "curl -G -d q=shoes -d page=2 http://localhost/search",
        &dir,
        "Get",
    )
    .unwrap();
    let request = requests(&get.plan)[0];
    assert!(
        !request.contains_key("method") && request["query"] == json!({"q": "shoes", "page": "2"}),
        "{:#}",
        get.plan
    );

    let json = curl::convert(
        r#"curl --json '{"a":1}' http://localhost/api"#,
        &dir,
        "Json",
    )
    .unwrap();
    let headers = &requests(&json.plan)[0]["headers"];
    assert!(
        headers["content-type"] == "application/json" && headers["accept"] == "application/json",
        "{:#}",
        json.plan
    );
}

#[test]
fn multipart_forms_upload_files() {
    let dir = temp("multipart");
    std::fs::write(dir.join("photo.txt"), "PIXELS").unwrap();
    let converted = curl::convert("curl -F title=Holiday -F 'file=@photo.txt;type=text/plain' -F 'note=<photo.txt' https://upload.example.com/u", &dir, "Upload").unwrap();
    let plan = &converted.plan;
    let plan_dir = temp("multipart-plan");
    for (path, bytes) in &converted.files {
        std::fs::create_dir_all(plan_dir.join(path).parent().unwrap()).unwrap();
        std::fs::write(plan_dir.join(path), bytes).unwrap();
    }
    assert_eq!(errors(plan, &plan_dir), Vec::<String>::new(), "{plan:#}");
    let multipart = &requests(plan)[0]["body"]["multipart"];
    assert!(
        multipart["fields"]["title"] == "Holiday" && multipart["fields"]["note"] == "PIXELS",
        "{plan:#}"
    );
    assert!(
        multipart["files"][0]["file"] == "files/photo.txt"
            && multipart["files"][0]["contentType"] == "text/plain",
        "{plan:#}"
    );
    assert_eq!(
        converted.files,
        vec![("files/photo.txt".to_owned(), b"PIXELS".to_vec())]
    );
}

#[test]
fn connection_options_become_profile_settings() {
    let dir = temp("connection");
    let command = "curl -sSLk -X PUT -u alice:s3cret --digest -x http://bob:pw@proxy.local:3128 --noproxy internal,.corp \
        --resolve api.example.com:443:127.0.0.1 --connect-timeout 2.5 --max-time 30 --http2 \
        --cert client.pem --key client.key -H 'X-Trace: 1' https://api.example.com/v1/items/9 -o /dev/null -w '%{http_code}'";
    let converted = curl::convert(command, &dir, "Api").unwrap();
    let plan = &converted.plan;
    let http = http(plan);
    assert_eq!(http["followRedirects"], true, "{plan:#}");
    assert!(
        http["connectTimeout"] == "2500ms" && http["responseTimeout"] == "30000ms",
        "{plan:#}"
    );
    assert_eq!(http["version"], "2");
    assert_eq!(
        http["proxy"],
        json!({"url": "http://proxy.local:3128", "username": "bob", "password": "pw", "exclude": ["internal", ".corp"]})
    );
    assert_eq!(http["hosts"], json!({"api.example.com": "127.0.0.1"}));
    assert_eq!(http["auth"][0]["username"], "alice");
    assert_eq!(http["auth"][0]["url"], "https://api.example.com/");
    assert!(
        http["auth"][0]["password"] == "s3cret" && http["auth"][0]["mechanism"] == "digest",
        "{plan:#}"
    );
    assert_eq!(
        http["clientCertificate"],
        json!({"cert": "client.pem", "key": "client.key"})
    );
    let request = requests(plan)[0];
    assert!(
        request["method"] == "PUT" && request["headers"]["x-trace"] == "1",
        "{plan:#}"
    );
    assert!(
        converted.notes.iter().any(|n| n.contains("--insecure")),
        "{:?}",
        converted.notes
    );
    // The certificate files do not exist here; everything else checks clean.
    let other: Vec<_> = errors(plan, &dir)
        .into_iter()
        .filter(|e| !e.contains("client."))
        .collect();
    assert_eq!(other, Vec::<String>::new(), "{plan:#}");
}

#[test]
fn several_commands_make_several_requests_and_others_are_reported() {
    let dir = temp("several");
    let text = "curl 'https://a.example.com/one' ;\ncurl 'https://a.example.com/two' -X DELETE\necho done\ncurl -I https://a.example.com/three --frobnicate";
    let converted = curl::convert(text, &dir, "Many").unwrap();
    assert_eq!(converted.requests, 3);
    assert_eq!(converted.transactions, 1);
    let methods: Vec<&Value> = requests(&converted.plan)
        .iter()
        .filter_map(|r| r.get("method"))
        .collect();
    assert!(
        methods.contains(&&json!("DELETE")) && methods.contains(&&json!("HEAD")),
        "{:#}",
        converted.plan
    );
    assert!(
        converted.notes.iter().any(|n| n.contains("echo done")),
        "{:?}",
        converted.notes
    );
    assert!(
        converted.notes.iter().any(|n| n.contains("--frobnicate")),
        "{:?}",
        converted.notes
    );
    assert_eq!(
        errors(&converted.plan, &dir),
        Vec::<String>::new(),
        "{:#}",
        converted.plan
    );
    assert!(curl::convert("wget http://x", &dir, "x").is_err());
    assert!(curl::convert("curl -s", &dir, "x").is_err());
}

#[test]
fn unsupported_auth_never_installs_profile_credentials() {
    for command in [
        "--ntlm -u name:private",
        "-u name:private --negotiate",
        "--anyauth -uname:private",
    ] {
        let text = format!("curl {command} https://shop.example/cart");
        let imported = curl::convert_without_files(&text, "shop").unwrap();
        assert!(http(&imported.plan)["auth"].is_null());
        assert!(!imported.plan.to_string().contains("private"));
        assert!(imported.notes.iter().any(|line| line.contains("command 1") && line.contains("credentials were omitted")));
        let mixed = format!("{text}; curl -u other:secret https://SHOP.EXAMPLE:443/profile");
        assert!(curl::convert_without_files(&mixed, "shop").is_err());
    }
}
