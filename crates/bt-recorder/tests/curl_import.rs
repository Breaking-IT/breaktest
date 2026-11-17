use bt_recorder::curl;
use std::path::Path;

fn errors(yaml: &str, dir: &Path) -> Vec<String> {
    let loaded = bt_plan::check_text(&dir.join("plan.yaml"), yaml);
    loaded.diagnostics.iter().filter(|d| d.severity == bt_plan::Severity::Error).map(|d| format!("{d}")).collect()
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("bt-curl-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn shell_words_follow_posix_quoting() {
    let commands = curl::split_commands("curl 'a b' \"c \\\"d\\\" $x\" $'e\\n\\x41' f\\ g \\\n  -H x # comment\ncurl two && curl three; curl four").unwrap();
    assert_eq!(commands[0], vec!["curl", "a b", "c \"d\" $x", "e\nA", "f g", "-H", "x"]);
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
    let yaml = &converted.yaml;
    assert_eq!(errors(yaml, &dir), Vec::<String>::new(), "{yaml}");
    assert_eq!(converted.requests, 1);
    assert!(yaml.starts_with("# Imported from a curl command."), "{yaml}");
    assert!(yaml.contains("method: POST"), "{yaml}");
    assert!(yaml.contains("baseUrl: https://shop.example.com"), "{yaml}");
    assert!(yaml.contains("path: \"/api/orders?draft=1\""), "{yaml}");
    assert!(yaml.contains("cookie: session=abc123; theme=dark"), "the cookie is sent as given: {yaml}");
    assert!(yaml.contains("user-agent: Mozilla/5.0 Test") && yaml.contains("referer: https://shop.example.com/cart"), "{yaml}");
    assert!(yaml.contains(r#"body: "{\"item\":7,\"note\":\"$${not_a_var}\"}""#), "{yaml}");
    // Redirects are not followed unless asked, so curl without -L writes nothing.
    assert!(!yaml.contains("followRedirects"), "{yaml}");
    // A curl command is not a recording: no request ids, and no name beside the path.
    assert!(!yaml.contains("id:") && converted.recorded.is_empty(), "{yaml}");
    assert!(!yaml.contains("name: /") && yaml.contains("version: 3\nname: Order\n\ntests:\n  recorded:\n    duration: 1h\n    flows:\n      - flow: recorded\n        loops: 1\n\nprofiles:\n  recorded:\n    default: true\n    http:\n      baseUrl: https://shop.example.com\n"), "{yaml}");
    assert!(converted.notes.is_empty(), "{:?}", converted.notes);
}

#[test]
fn data_options_form_encode_and_join_as_curl_does() {
    let dir = temp("data");
    std::fs::write(dir.join("payload.txt"), "line1\nline2").unwrap();
    let converted = curl::convert("curl -d a=1 --data-urlencode 'b=x y&z' --data-urlencode =solo -d @payload.txt http://localhost:8080/form", &dir, "Form").unwrap();
    let yaml = &converted.yaml;
    assert_eq!(errors(yaml, &dir), Vec::<String>::new(), "{yaml}");
    assert!(yaml.contains("form:"), "{yaml}");
    assert!(yaml.contains("b: x y&z") || yaml.contains("b: \"x y&z\""), "{yaml}");
    assert!(yaml.contains("line1line2"), "@file drops newlines for -d: {yaml}");

    let get = curl::convert("curl -G -d q=shoes -d page=2 http://localhost/search", &dir, "Get").unwrap();
    assert!(!get.yaml.contains("method:") && get.yaml.contains("q: shoes") && get.yaml.contains("page: \"2\""), "{}", get.yaml);

    let json = curl::convert(r#"curl --json '{"a":1}' http://localhost/api"#, &dir, "Json").unwrap();
    assert!(json.yaml.contains("content-type: application/json") && json.yaml.contains("accept: application/json"), "{}", json.yaml);
}

#[test]
fn multipart_forms_upload_files() {
    let dir = temp("multipart");
    std::fs::write(dir.join("photo.txt"), "PIXELS").unwrap();
    let converted = curl::convert("curl -F title=Holiday -F 'file=@photo.txt;type=text/plain' -F 'note=<photo.txt' https://upload.example.com/u", &dir, "Upload").unwrap();
    let yaml = &converted.yaml;
    let plan_dir = temp("multipart-plan");
    for (path, bytes) in &converted.files {
        std::fs::create_dir_all(plan_dir.join(path).parent().unwrap()).unwrap();
        std::fs::write(plan_dir.join(path), bytes).unwrap();
    }
    assert_eq!(errors(yaml, &plan_dir), Vec::<String>::new(), "{yaml}");
    assert!(yaml.contains("multipart:") && yaml.contains("title: Holiday") && yaml.contains("note: PIXELS"), "{yaml}");
    assert!(yaml.contains("file: files/photo.txt") && yaml.contains("contentType: text/plain"), "{yaml}");
    assert_eq!(converted.files, vec![("files/photo.txt".to_owned(), b"PIXELS".to_vec())]);
}

#[test]
fn connection_options_become_profile_settings() {
    let dir = temp("connection");
    let command = "curl -sSLk -X PUT -u alice:s3cret --digest -x http://bob:pw@proxy.local:3128 --noproxy internal,.corp \
        --resolve api.example.com:443:127.0.0.1 --connect-timeout 2.5 --max-time 30 --http2 \
        --cert client.pem --key client.key -H 'X-Trace: 1' https://api.example.com/v1/items/9 -o /dev/null -w '%{http_code}'";
    let converted = curl::convert(command, &dir, "Api").unwrap();
    let yaml = &converted.yaml;
    assert!(yaml.contains("followRedirects: true"), "{yaml}");
    assert!(yaml.contains("connectTimeout: 2500ms") && yaml.contains("responseTimeout: 30000ms"), "{yaml}");
    assert!(yaml.contains("version: \"2\""), "{yaml}");
    assert!(yaml.contains("proxy:\n        url: \"http://proxy.local:3128\"") || yaml.contains("proxy:\n        url: http://proxy.local:3128"), "{yaml}");
    assert!(yaml.contains("username: bob") && yaml.contains("- internal") && yaml.contains("- .corp"), "{yaml}");
    assert!(yaml.contains("api.example.com: 127.0.0.1"), "{yaml}");
    assert!(yaml.contains("username: alice") && yaml.contains("password: s3cret") && yaml.contains("mechanism: digest"), "{yaml}");
    assert!(yaml.contains("cert: client.pem") && yaml.contains("key: client.key"), "{yaml}");
    assert!(yaml.contains("method: PUT") && yaml.contains("x-trace: \"1\""), "{yaml}");
    assert!(converted.notes.iter().any(|n| n.contains("--insecure")), "{:?}", converted.notes);
    // The certificate files do not exist here; everything else checks clean.
    let other: Vec<_> = errors(yaml, &dir).into_iter().filter(|e| !e.contains("client.")).collect();
    assert_eq!(other, Vec::<String>::new(), "{yaml}");
}

#[test]
fn several_commands_make_several_requests_and_others_are_reported() {
    let dir = temp("several");
    let text = "curl 'https://a.example.com/one' ;\ncurl 'https://a.example.com/two' -X DELETE\necho done\ncurl -I https://a.example.com/three --frobnicate";
    let converted = curl::convert(text, &dir, "Many").unwrap();
    assert_eq!(converted.requests, 3);
    assert_eq!(converted.transactions, 1);
    assert!(converted.yaml.contains("method: DELETE") && converted.yaml.contains("method: HEAD"));
    assert!(converted.notes.iter().any(|n| n.contains("echo done")), "{:?}", converted.notes);
    assert!(converted.notes.iter().any(|n| n.contains("--frobnicate")), "{:?}", converted.notes);
    assert_eq!(errors(&converted.yaml, &dir), Vec::<String>::new(), "{}", converted.yaml);
    assert!(curl::convert("wget http://x", &dir, "x").is_err());
    assert!(curl::convert("curl -s", &dir, "x").is_err());
}
