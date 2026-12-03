//! A flow entry of a test may name its own profile: it runs with that one, the other entries
//! with the test's, TLS settings included. `--profile` still runs every flow with the profile
//! it names.

mod common;

use bt_engine::{Kind, Options};
use bt_test_support::HttpServer;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Two profiles on one server, told apart by the base URL's path (settings compiled into the
/// requests), a variable (set on each user) and a header: `acc` (the default) and `prod`.
fn plan(base: &str, test: Value) -> Value {
    let profile = |name: &str| {
        json!({
            "http": {"baseUrl": format!("{base}/{name}")},
            "headers": {"X-Env": name},
            "variables": {"env": name},
        })
    };
    let mut acc = profile("acc");
    acc["default"] = json!(true);
    json!({
        "version": 3,
        "name": "Entry profiles",
        "profiles": {"acc": acc, "prod": profile("prod")},
        "flows": {"main": common::flow("await vu.get(`/page/${vu.vars.env}`, {name: 'Page'});")},
        "tests": {"load": test},
    })
}

/// Runs test `load` once per entry, with `profile` as `--profile`, and returns what the server
/// saw: path and `X-Env` header, sorted.
fn run(name: &str, test: Value, profile: Option<&str>) -> Vec<String> {
    let server = HttpServer::ok();
    let dir = common::temp_dir(&format!("entry-profile-{name}"));
    let loaded = common::load(&dir, &plan(&server.base_url(), test));
    let program = bt_engine::compile_for(
        &loaded,
        &bt_engine::Target {
            proxy: None,
            test: Some("load"),
            profile,
            validate: false,
        },
    )
    .unwrap_or_else(|e| panic!("{e:?}"));
    let summary = bt_engine::run(Arc::new(program), &common::options("load")).unwrap();
    assert_eq!(summary.errors(), 0, "{:?}", common::reasons(&summary));
    let mut seen: Vec<String> = server
        .requests()
        .iter()
        .map(|r| format!("{} {}", r.target, r.header("x-env").unwrap_or("")))
        .collect();
    seen.sort();
    seen
}

fn entries(first: Value, second: Value) -> Vec<Value> {
    let mut a = json!({"flow": "main", "name": "First", "loops": 1});
    let mut b = json!({"flow": "main", "name": "Second", "loops": 1});
    for (entry, more) in [(&mut a, first), (&mut b, second)] {
        for (key, value) in more.as_object().unwrap() {
            entry[key] = value.clone();
        }
    }
    vec![a, b]
}

#[test]
fn an_entry_without_a_profile_runs_with_the_tests() {
    let test =
        json!({"duration": "10s", "profile": "prod", "flows": entries(json!({}), json!({}))});
    assert_eq!(
        run("fallback", test, None),
        ["/prod/page/prod prod", "/prod/page/prod prod"]
    );
    // A test that names none runs with the default profile.
    let test = json!({"duration": "10s", "flows": entries(json!({}), json!({}))});
    assert_eq!(
        run("default", test, None),
        ["/acc/page/acc acc", "/acc/page/acc acc"]
    );
}

#[test]
fn an_entry_with_a_profile_runs_with_it() {
    let test = json!({"duration": "10s", "flows": entries(json!({}), json!({"profile": "prod"}))});
    assert_eq!(
        run("override", test, None),
        ["/acc/page/acc acc", "/prod/page/prod prod"]
    );
    // The test's own profile, named again on an entry, changes nothing.
    let test = json!({"duration": "10s", "profile": "prod", "flows": entries(json!({"profile": "acc"}), json!({"profile": "prod"}))});
    assert_eq!(
        run("both", test, None),
        ["/acc/page/acc acc", "/prod/page/prod prod"]
    );
}

#[test]
fn the_command_line_profile_runs_every_entry() {
    let test = json!({"duration": "10s", "flows": entries(json!({}), json!({"profile": "prod"}))});
    assert_eq!(
        run("command-line", test, Some("acc")),
        ["/acc/page/acc acc", "/acc/page/acc acc"]
    );
}

// --- TLS: each entry connects with its own profile's settings ---------------------------

/// An HTTPS server for localhost with a self-signed certificate that answers `ok`. With
/// `client_ca`, it takes only clients that present a certificate that CA signed.
fn https_server(client_ca: Option<rustls::pki_types::CertificateDer<'static>>) -> String {
    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let made = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(made.signing_key.serialize_der()));
    let builder = rustls::ServerConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap();
    let builder = match client_ca {
        Some(ca) => {
            let mut roots = rustls::RootCertStore::empty();
            roots.add(ca).unwrap();
            let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
                Arc::new(roots),
                provider,
            )
            .build()
            .unwrap();
            builder.with_client_cert_verifier(verifier)
        }
        None => builder.with_no_client_auth(),
    };
    let mut config = builder
        .with_single_cert(vec![made.cert.der().clone()], key)
        .unwrap();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                tx.send(listener.local_addr().unwrap().port()).unwrap();
                loop {
                    let Ok((tcp, _)) = listener.accept().await else {
                        return;
                    };
                    let acceptor = acceptor.clone();
                    tokio::spawn(async move {
                        let Ok(mut socket) = acceptor.accept(tcp).await else {
                            return;
                        };
                        loop {
                            let mut head = Vec::new();
                            let mut byte = [0];
                            while !head.ends_with(b"\r\n\r\n") {
                                if socket.read_exact(&mut byte).await.is_err() {
                                    return;
                                }
                                head.push(byte[0]);
                            }
                            let reply = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
                            if socket.write_all(reply).await.is_err()
                                || socket.flush().await.is_err()
                            {
                                return;
                            }
                        }
                    });
                }
            })
    });
    format!("https://localhost:{}", rx.recv().unwrap())
}

/// Runs test `load`, whose profiles are `profiles` (each sets `env` to its name), of a flow
/// that requests `/` as `home <env>`, from `dir`; returns each request name's count and
/// errors, with the reasons.
fn run_tls(dir: &std::path::Path, base: &str, profiles: Value, test: Value) -> Vec<String> {
    let mut profiles = profiles;
    for (name, profile) in profiles.as_object_mut().unwrap() {
        profile["http"]["baseUrl"] = json!(base);
        profile["variables"] = json!({"env": name});
    }
    let plan = json!({
        "version": 3,
        "name": "Entry TLS",
        "profiles": profiles,
        "flows": {"main": common::flow("await vu.get('/', {name: `home ${vu.vars.env}`});")},
        "tests": {"load": test},
    });
    let loaded = common::load(dir, &plan);
    let program = bt_engine::compile_for(
        &loaded,
        &bt_engine::Target {
            proxy: None,
            test: Some("load"),
            profile: None,
            validate: false,
        },
    )
    .unwrap_or_else(|e| panic!("{e:?}"));
    let summary = bt_engine::run(Arc::new(program), &common::options("load")).unwrap();
    let mut seen: Vec<String> = summary
        .entries
        .iter()
        .filter(|((kind, _), _)| *kind == Kind::Request)
        .map(|((_, name), stats)| {
            let reasons: Vec<&str> = stats.reasons.keys().map(String::as_str).collect();
            format!(
                "{name}: {} of {} failed {reasons:?}",
                stats.errors, stats.count
            )
        })
        .collect();
    seen.sort();
    seen
}

/// Two entries in one test against a server with a self-signed certificate: the one whose
/// profile checks certificates fails on it, the other accepts it, whichever is the test's.
#[test]
fn each_entry_checks_certificates_as_its_profile_says() {
    let base = https_server(None);
    let dir = common::temp_dir("entry-profile-verify");
    let profiles = json!({"lax": {"default": true, "http": {}}, "strict": {"http": {"verifyCertificates": true}}});
    for (test_profile, entry_profile) in [("lax", "strict"), ("strict", "lax")] {
        let test = json!({"duration": "10s", "profile": test_profile, "flows": entries(json!({}), json!({"profile": entry_profile}))});
        let seen = run_tls(&dir, &base, profiles.clone(), test);
        assert_eq!(seen.len(), 2, "{seen:?}");
        assert!(seen[0].starts_with("home lax: 0 of 1 failed"), "{seen:?}");
        assert!(
            seen[1].starts_with("home strict: 1 of 1 failed") && seen[1].contains("UnknownIssuer"),
            "{seen:?}"
        );
    }
}

/// Two entries in one test against a server that takes only clients with a certificate: the
/// entry whose profile has the client certificate gets in, the other does not.
#[test]
fn each_entry_presents_its_profiles_client_certificate() {
    let ca_key = rcgen::KeyPair::generate().unwrap();
    let mut ca = rcgen::CertificateParams::default();
    ca.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    ca.key_usages = vec![rcgen::KeyUsagePurpose::KeyCertSign];
    let ca_cert = ca.self_signed(&ca_key).unwrap();
    let issuer = rcgen::Issuer::new(ca, ca_key);
    let client_key = rcgen::KeyPair::generate().unwrap();
    let mut client = rcgen::CertificateParams::new(vec!["client".to_owned()]).unwrap();
    client.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ClientAuth];
    let client_cert = client.signed_by(&client_key, &issuer).unwrap();

    let base = https_server(Some(ca_cert.der().clone()));
    let dir = common::temp_dir("entry-profile-client-certificate");
    std::fs::create_dir_all(dir.join("certs")).unwrap();
    std::fs::write(dir.join("certs/client.pem"), client_cert.pem()).unwrap();
    std::fs::write(dir.join("certs/client.key"), client_key.serialize_pem()).unwrap();
    let profiles = json!({
        "anonymous": {"default": true, "http": {}},
        "mtls": {"http": {"clientCertificate": {"cert": "certs/client.pem", "key": "certs/client.key"}}},
    });
    for (test_profile, entry_profile) in [("anonymous", "mtls"), ("mtls", "anonymous")] {
        let test = json!({"duration": "10s", "profile": test_profile, "flows": entries(json!({}), json!({"profile": entry_profile}))});
        let seen = run_tls(&dir, &base, profiles.clone(), test);
        assert_eq!(seen.len(), 2, "{seen:?}");
        assert!(
            seen[0].starts_with("home anonymous: 1 of 1 failed"),
            "{seen:?}"
        );
        assert!(seen[1].starts_with("home mtls: 0 of 1 failed"), "{seen:?}");
    }
}

// --- Another test's entries do not stop the selected one --------------------------------

fn compile(loaded: &bt_plan::Loaded, test: Option<&str>, validate: bool) -> bt_engine::Program {
    bt_engine::compile_for(
        loaded,
        &bt_engine::Target {
            proxy: None,
            test,
            profile: None,
            validate,
        },
    )
    .unwrap_or_else(|e| panic!("{e:?}"))
}

/// Test `other` has an entry naming a profile that does not exist: `bt check` reports it, and
/// test `load` still compiles and runs; `other` itself does not compile.
#[test]
fn another_tests_entry_with_a_missing_profile_does_not_stop_this_one() {
    let server = HttpServer::ok();
    let dir = common::temp_dir("entry-profile-missing-elsewhere");
    let mut plan = plan(
        &server.base_url(),
        json!({"duration": "10s", "flows": entries(json!({}), json!({"profile": "prod"}))}),
    );
    plan["tests"]["other"] =
        json!({"duration": "10s", "flows": [{"flow": "main", "loops": 1, "profile": "gone"}]});
    let loaded = bt_plan::from_json(&dir.join("plan.json"), &plan);
    assert!(loaded.has_errors(), "bt check flags the missing profile");
    let program = compile(&loaded, Some("load"), false);
    let summary = bt_engine::run(Arc::new(program), &common::options("load")).unwrap();
    assert_eq!(summary.errors(), 0, "{:?}", common::reasons(&summary));
    assert_eq!(server.requests().len(), 2);
    let Err(error) = bt_engine::compile_for(
        &loaded,
        &bt_engine::Target {
            proxy: None,
            test: Some("other"),
            profile: None,
            validate: false,
        },
    ) else {
        panic!("test `other` compiled with a missing profile");
    };
    assert!(
        format!("{error:?}").contains("profile `gone` does not exist"),
        "{error:?}"
    );
}

/// A program compiled for one test does not run another test's entries with the wrong
/// profile: their flows were not compiled for that profile.
#[test]
fn a_program_compiled_for_one_test_refuses_anothers_entry_profiles() {
    let server = HttpServer::ok();
    let dir = common::temp_dir("entry-profile-other-test");
    let mut plan = plan(
        &server.base_url(),
        json!({"duration": "10s", "flows": entries(json!({}), json!({}))}),
    );
    plan["tests"]["other"] =
        json!({"duration": "10s", "flows": [{"flow": "main", "loops": 1, "profile": "prod"}]});
    let loaded = common::load(&dir, &plan);
    let program = compile(&loaded, Some("load"), false);
    let Err(error) = bt_engine::run(Arc::new(program), &common::options("other")) else {
        panic!("test `other` ran from a program compiled for `load`");
    };
    assert!(
        format!("{error}").contains("compile it for this test"),
        "{error}"
    );
    assert!(server.requests().is_empty());
}

/// Profile `mtls` names a client certificate that is not on this machine. Only test `secure`
/// and flow `secured` use it: test `load` runs, and a validation of flow `main` too, without
/// reading it.
#[test]
fn a_client_certificate_only_another_test_or_flow_uses_is_not_read() {
    let server = HttpServer::ok();
    let base = server.base_url();
    let dir = common::temp_dir("entry-profile-missing-certificate");
    let mut secured = common::flow("await vu.get('/secured', {name: 'Secured'});");
    secured["profile"] = json!("mtls");
    let plan = json!({
        "version": 3,
        "name": "Missing certificate",
        "profiles": {
            "local": {"default": true, "http": {"baseUrl": base}},
            "mtls": {"http": {"baseUrl": base, "clientCertificate": {"cert": "certs/absent.pem", "key": "certs/absent.key"}}},
        },
        "flows": {
            "main": common::flow("await vu.get('/main', {name: 'Main'});"),
            "secured": secured,
        },
        "tests": {
            "load": {"duration": "10s", "flows": [{"flow": "main", "loops": 1}]},
            "secure": {"duration": "10s", "flows": [{"flow": "main", "loops": 1, "profile": "mtls"}]},
        },
    });
    // `bt check` reports the missing files, as it would on this machine; the engine runs what
    // does not need them.
    let loaded = bt_plan::from_json(&dir.join("plan.json"), &plan);
    assert!(
        loaded.diagnostics.iter().all(|d| d.code == "missing-file"),
        "{:?}",
        loaded.diagnostics
    );
    // Compiled without a selected test, the program holds `secure`'s entry flow too.
    for program in [
        compile(&loaded, Some("load"), false),
        compile(&loaded, None, false),
    ] {
        let summary = bt_engine::run(Arc::new(program), &common::options("load"))
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(summary.errors(), 0, "{:?}", common::reasons(&summary));
    }
    let validation = Options::new().validate(true).workers(1).quiet(true);
    let program = compile(&loaded, None, true);
    let summary = bt_engine::run_selected(Arc::new(program), &validation, Some("main"), false)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(summary.errors(), 0, "{:?}", common::reasons(&summary));
    let targets: Vec<String> = server.requests().iter().map(|r| r.target.clone()).collect();
    assert_eq!(targets, ["/main", "/main", "/main"]);
    // The test that uses the certificate does read it.
    let program = compile(&loaded, Some("secure"), false);
    let Err(error) = bt_engine::run(Arc::new(program), &common::options("secure")) else {
        panic!("test `secure` ran without its client certificate");
    };
    assert!(format!("{error}").contains("absent"), "{error}");
}
