//! The imports Studio offers, through the CLI: HAR, curl and JMX become TypeScript projects that
//! `bt check` accepts without contacting a server.
use std::{
    path::Path,
    process::{Command, Output},
};

fn bt(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bt"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

fn ok(output: &Output) {
    assert!(
        output.status.success(),
        "{} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn har_curl_and_jmx_imports_make_projects_that_check_passes() {
    let dir = bt_test_support::TestDir::new("cli-ts-import");
    let entry = |second: u32, url: &str| {
        serde_json::json!({
            "startedDateTime": format!("2026-11-10T10:00:{second:02}.000Z"), "time": 50.0, "serverIPAddress": "10.0.0.1",
            "request": {"method": "GET", "url": url, "headers": [{"name": "Accept", "value": "application/json"}]},
            "response": {"status": 200, "headers": [{"name": "Content-Type", "value": "application/json"}], "content": {"mimeType": "application/json", "text": "{}"}},
        })
    };
    let har = serde_json::json!({"log": {"entries": [entry(0, "https://shop.example.com/api/home"), entry(1, "https://shop.example.com/api/products")]}});
    std::fs::write(dir.join("shop.har"), har.to_string()).unwrap();

    ok(&bt(
        &dir,
        &["import-har", "shop.har", "--out", "har/breaktest.config.ts"],
    ));
    assert!(
        dir.join("har/recorded").is_dir() && dir.join("har/flows/shop.ts").is_file(),
        "the flow is a module, the recordings are in the project's recorded/"
    );
    ok(&bt(&dir, &["check", "har"]));
    // Without --out: a new folder beside the HAR file, laid out the same way.
    ok(&bt(&dir, &["import-har", "shop.har"]));
    assert!(
        dir.join("shop-plan/flows/shop.ts").is_file() && dir.join("shop-plan/recorded").is_dir()
    );
    ok(&bt(&dir, &["check", "shop-plan"]));
    // A plan file is not a project folder.
    assert!(
        !bt(&dir, &["import-har", "shop.har", "--out", "shop.ts"])
            .status
            .success()
    );
    assert!(!dir.join("shop.ts").exists());

    ok(&bt(
        &dir,
        &[
            "import-curl",
            "--out",
            "api",
            "--name",
            "api",
            "curl https://api.example.com/items -H 'accept: application/json'",
        ],
    ));
    assert!(dir.join("api/flows/api.ts").is_file());
    ok(&bt(&dir, &["check", "api"]));
    // And into that project as another flow.
    ok(&bt(
        &dir,
        &[
            "import-curl",
            "--into",
            "api",
            "--flow",
            "more",
            "curl https://api.example.com/more",
        ],
    ));
    assert!(dir.join("api/flows/more.ts").is_file());
    ok(&bt(&dir, &["check", "api"]));

    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../bt-import/tests/fixtures");
    std::fs::copy(fixtures.join("extractors.jmx"), dir.join("shop.jmx")).unwrap();
    ok(&bt(&dir, &["import-jmx", "shop.jmx"]));
    assert!(dir.join("shop/breaktest.config.ts").is_file());
    ok(&bt(&dir, &["check", "shop"]));
}

#[test]
fn importing_curl_keeps_transport_settings_scoped_to_the_new_flow() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    // A single existing profile has an implicit default and occupies the first-choice name.
    std::fs::write(
        dir.join("breaktest.config.ts"),
        r#"
        import { defineProject } from "breaktest";
        export default defineProject({ name: "existing", profiles: { "curl-api": {} }, tests: {} });
    "#,
    )
    .unwrap();
    ok(&bt(
        dir,
        &[
            "import-curl",
            "--into",
            ".",
            "--flow",
            "api",
            "curl --resolve api.example.com:443:127.0.0.1 --http1.1 --max-time 30 https://api.example.com/items",
        ],
    ));
    ok(&bt(dir, &["pack", ".", "-o", "project.btz"]));
    let archive = bt_plan::archive::Archive::open(&dir.join("project.btz")).unwrap();
    let plan: serde_json::Value =
        serde_json::from_slice(archive.get(&archive.manifest.entry).unwrap()).unwrap();
    let name = "curl-api-2";
    assert_eq!(plan["profiles"]["curl-api"]["default"], true);
    assert!(plan["profiles"]["curl-api"]["http"]["hosts"].is_null());
    // The flow is added without a test, and selects the transport profile itself.
    assert!(
        plan["tests"]
            .as_object()
            .is_none_or(|tests| tests.is_empty())
    );
    assert_eq!(plan["flows"]["flows/api.ts#api"]["profile"], name);
    let http = &plan["profiles"][name]["http"];
    assert_eq!(http["hosts"]["api.example.com"], "127.0.0.1");
    assert_eq!(http["version"], "1.1");
    assert_eq!(http["responseTimeout"], "30s");
}

#[test]
fn record_refuses_occupied_destinations_before_starting_the_proxy() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    ok(&bt(
        dir,
        &[
            "import-curl",
            "--out",
            "project",
            "--flow",
            "existing",
            "curl https://example.com",
        ],
    ));
    let project = dir.join("project");
    std::fs::write(project.join("saved.har"), "original capture").unwrap();
    // Keep a regression from waiting for input if it reaches proxy startup.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    for (flow, reason) in [
        ("saved", "saved.har already exists"),
        ("existing", "flows/existing.ts"),
        ("../escape", "cannot be a flow id"),
    ] {
        let out = bt(
            dir,
            &[
                "record", "--into", "project", "--flow", flow, "--ca-dir", "ca", "--port", &port,
            ],
        );
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(reason),
            "{out:?}"
        );
    }
    assert_eq!(
        std::fs::read(project.join("saved.har")).unwrap(),
        b"original capture"
    );
    assert!(!dir.join("ca").exists());
}

/// An NTLM Type 2 (challenge) message for domain `BT`, with the target information NTLMv2
/// answers need.
fn ntlm_challenge() -> Vec<u8> {
    let name: Vec<u8> = "BT".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut info = Vec::new();
    info.extend(2u16.to_le_bytes());
    info.extend((name.len() as u16).to_le_bytes());
    info.extend(&name);
    info.extend([0, 0, 0, 0]);
    let buffer = |len: usize, offset: usize| {
        let mut b = Vec::new();
        b.extend((len as u16).to_le_bytes());
        b.extend((len as u16).to_le_bytes());
        b.extend((offset as u32).to_le_bytes());
        b
    };
    let mut message = b"NTLMSSP\0".to_vec();
    message.extend(2u32.to_le_bytes());
    message.extend(buffer(name.len(), 48));
    message.extend(0x0089_8205u32.to_le_bytes());
    message.extend([1, 2, 3, 4, 5, 6, 7, 8]);
    message.extend([0; 8]);
    message.extend(buffer(info.len(), 48 + name.len()));
    message.extend(&name);
    message.extend(&info);
    message
}

/// A request a stand-in server saw: path, `Authorization`, body.
type Seen = std::sync::Arc<std::sync::Mutex<Vec<(String, String, String)>>>;

/// A stand-in for an ADFS sign-in: `/sso/` asks for NTLM (401, challenge, then the page with
/// an HTML-escaped `wresult`), anything else answers 200.
fn sign_in_server() -> (u16, Seen) {
    use base64::Engine as _;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen: Seen = Default::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            let log = log.clone();
            std::thread::spawn(move || {
                use std::io::{BufRead, BufReader, Read, Write};
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut stream = stream;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let path = line.split(' ').nth(1).unwrap_or("").to_owned();
                    let (mut authorization, mut length) = (String::new(), 0usize);
                    loop {
                        let mut header = String::new();
                        reader.read_line(&mut header).unwrap();
                        if header == "\r\n" {
                            break;
                        }
                        let (name, value) = header.split_once(':').unwrap_or((&header, ""));
                        match name.to_ascii_lowercase().as_str() {
                            "authorization" => authorization = value.trim().to_owned(),
                            "content-length" => length = value.trim().parse().unwrap_or(0),
                            _ => {}
                        }
                    }
                    let mut body = vec![0; length];
                    reader.read_exact(&mut body).unwrap();
                    log.lock().unwrap().push((
                        path.clone(),
                        authorization.clone(),
                        String::from_utf8_lossy(&body).into_owned(),
                    ));
                    let token = base64::engine::general_purpose::STANDARD
                        .decode(authorization.trim_start_matches("NTLM "))
                        .unwrap_or_default();
                    let response = if !path.starts_with("/sso/") {
                        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_owned()
                    } else if authorization.is_empty() {
                        "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: NTLM\r\nContent-Length: 0\r\n\r\n".to_owned()
                    } else if token.get(8) == Some(&1) {
                        format!(
                            "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: NTLM {}\r\nContent-Length: 0\r\n\r\n",
                            base64::engine::general_purpose::STANDARD.encode(ntlm_challenge())
                        )
                    } else {
                        let page = r#"<form><input type="hidden" name="wresult" value="&lt;t a=&quot;1&quot;&gt;x y&lt;/t&gt;"></form>"#;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{page}",
                            page.len()
                        )
                    };
                    if stream.write_all(response.as_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    (port, seen)
}

/// A JMX that signs in as JMeter does against ADFS: an HTTP Authorization Manager with domain
/// credentials from a CSV (NTLM), HTTP Request Defaults with the host in a variable, and the
/// sign-in form posting the page's `wresult` unescaped and encoded. Imported and validated
/// against a stand-in server: the user registers its credentials once (`vu.auth.add`), the
/// NTLM handshake runs on the sign-in request, and the form carries the decoded value.
#[test]
fn an_imported_ntlm_sign_in_validates() {
    let dir = bt_test_support::TestDir::new("cli-ts-import-ntlm");
    let (port, seen) = sign_in_server();
    std::fs::write(dir.join("users.csv"), "anna,secret\n").unwrap();
    let jmx = format!(
        r#"<jmeterTestPlan><hashTree><TestPlan testclass="TestPlan" testname="Sign in"><elementProp name="TestPlan.user_defined_variables" elementType="Arguments"><collectionProp name="Arguments.arguments"><elementProp name="host" elementType="Argument"><stringProp name="Argument.name">host</stringProp><stringProp name="Argument.value">127.0.0.1</stringProp></elementProp></collectionProp></elementProp></TestPlan><hashTree>
<ConfigTestElement guiclass="HttpDefaultsGui" testclass="ConfigTestElement" testname="Defaults"><stringProp name="HTTPSampler.domain">${{host}}</stringProp><stringProp name="HTTPSampler.port">{port}</stringProp><stringProp name="HTTPSampler.protocol">http</stringProp></ConfigTestElement><hashTree/>
<ThreadGroup testclass="ThreadGroup" testname="Users"><stringProp name="ThreadGroup.num_threads">1</stringProp></ThreadGroup><hashTree>
<CSVDataSet testclass="CSVDataSet" testname="Accounts"><stringProp name="filename">users.csv</stringProp><stringProp name="variableNames">user,password</stringProp><stringProp name="delimiter">,</stringProp><boolProp name="recycle">true</boolProp><stringProp name="shareMode">shareMode.all</stringProp></CSVDataSet><hashTree/>
<AuthManager testclass="AuthManager" testname="Auth"><collectionProp name="AuthManager.auth_list"><elementProp name="" elementType="Authorization"><stringProp name="Authorization.url">http://${{host}}:{port}/sso/</stringProp><stringProp name="Authorization.username">${{user}}</stringProp><stringProp name="Authorization.password">${{password}}</stringProp><stringProp name="Authorization.domain">BT</stringProp><stringProp name="Authorization.mechanism">DIGEST</stringProp></elementProp></collectionProp></AuthManager><hashTree/>
<HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="Sign in"><stringProp name="HTTPSampler.path">/sso/wia</stringProp><stringProp name="HTTPSampler.method">GET</stringProp></HTTPSamplerProxy><hashTree>
<RegexExtractor testclass="RegexExtractor" testname="wresult"><stringProp name="RegexExtractor.refname">wresult</stringProp><stringProp name="RegexExtractor.regex">name="wresult" value="(.*?)"</stringProp><stringProp name="RegexExtractor.template">$1$</stringProp><stringProp name="RegexExtractor.match_number">1</stringProp><boolProp name="RegexExtractor.fail_on_no_match">true</boolProp></RegexExtractor><hashTree/>
</hashTree>
<HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="Trust"><stringProp name="HTTPSampler.path">/trust</stringProp><stringProp name="HTTPSampler.method">POST</stringProp><elementProp name="HTTPsampler.Arguments" elementType="Arguments"><collectionProp name="Arguments.arguments">
<elementProp name="wresult" elementType="HTTPArgument"><boolProp name="HTTPArgument.always_encode">true</boolProp><stringProp name="Argument.name">wresult</stringProp><stringProp name="Argument.value">${{__unescapeHtml(${{wresult}})}}</stringProp></elementProp>
<elementProp name="wctx" elementType="HTTPArgument"><boolProp name="HTTPArgument.always_encode">false</boolProp><stringProp name="Argument.name">wctx</stringProp><stringProp name="Argument.value">http://${{host}}/home?x=1</stringProp></elementProp>
</collectionProp></elementProp></HTTPSamplerProxy><hashTree/>
<HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="Home"><stringProp name="HTTPSampler.path">/home</stringProp><stringProp name="HTTPSampler.method">GET</stringProp></HTTPSamplerProxy><hashTree/>
</hashTree></hashTree></hashTree></jmeterTestPlan>"#
    );
    std::fs::write(dir.join("signin.jmx"), jmx).unwrap();
    ok(&bt(&dir, &["import-jmx", "signin.jmx", "--out", "signin"]));
    let flows = std::fs::read_dir(dir.join("signin/flows"))
        .unwrap()
        .map(|f| std::fs::read_to_string(f.unwrap().path()).unwrap())
        .collect::<String>();
    assert_eq!(flows.matches("vu.auth.add(").count(), 1, "{flows}");
    assert!(!flows.contains("auth: ["), "{flows}");
    ok(&bt(&dir, &["validate", "signin"]));

    let seen = seen.lock().unwrap().clone();
    let paths: Vec<&str> = seen.iter().map(|(path, ..)| path.as_str()).collect();
    assert_eq!(
        paths,
        ["/sso/wia", "/sso/wia", "/sso/wia", "/trust", "/home"]
    );
    use base64::Engine as _;
    let answer = base64::engine::general_purpose::STANDARD
        .decode(seen[2].1.trim_start_matches("NTLM "))
        .unwrap();
    assert_eq!(answer[8], 3, "an NTLM Type 3 answer");
    let user: Vec<u8> = "anna".encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert!(
        answer.windows(user.len()).any(|w| w == user),
        "the CSV's user"
    );
    assert_eq!(
        seen[3].2,
        "wresult=%3Ct+a%3D%221%22%3Ex+y%3C%2Ft%3E&wctx=http://127.0.0.1/home?x=1"
    );
    // Only the sign-in URL gets credentials.
    assert_eq!((seen[3].1.as_str(), seen[4].1.as_str()), ("", ""));
}
