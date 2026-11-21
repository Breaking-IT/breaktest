//! The store of recordings: what a HAR import keeps of each request, by request `id`.

use bt_recorder::har::{self, Options};
use bt_recorder::recorded::{self, Body};
use serde_json::json;
use std::path::{Path, PathBuf};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bt-recorded-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Three exchanges: JSON with timings, a binary image as base64, and a large text page.
fn recording() -> serde_json::Value {
    let large = "<p>row</p>\n".repeat(8000);
    json!({"log": {"entries": [
        {"startedDateTime": "2026-11-10T10:00:00.000Z", "time": 51.5, "serverIPAddress": "10.0.0.1",
         "request": {"method": "post", "url": "https://shop.example.com/api/login", "httpVersion": "HTTP/2", "headers": [
            {"name": "Accept", "value": "application/json"}, {"name": "Cookie", "value": "a=1"}, {"name": "Cookie", "value": "b=2"}],
            "postData": {"mimeType": "application/json", "text": "{\"user\":\"anna\"}"}},
         "response": {"status": 200, "statusText": "OK", "httpVersion": "HTTP/2", "headers": [{"name": "Content-Type", "value": "application/json"}, {"name": "Set-Cookie", "value": "s=1"}],
            "content": {"size": 17, "mimeType": "application/json", "text": "{\"token\":\"abc\"}\n"}},
         "timings": {"blocked": -1, "dns": 2.0, "connect": 10.5, "ssl": -1, "send": 0.5, "wait": 30.0, "receive": 8.5}},
        {"startedDateTime": "2026-11-10T10:00:01.000Z", "time": 20.0, "serverIPAddress": "10.0.0.1",
         "request": {"method": "GET", "url": "https://shop.example.com/logo.png", "headers": []},
         "response": {"status": 200, "headers": [{"name": "Content-Type", "value": "image/png"}],
            "content": {"size": 6, "mimeType": "image/png", "encoding": "base64", "text": "iVBORwAB"}}},
        {"startedDateTime": "2026-11-10T10:00:02.000Z", "time": 20.0, "serverIPAddress": "10.0.0.1",
         "request": {"method": "GET", "url": "https://shop.example.com/list", "headers": []},
         "response": {"status": 200, "headers": [], "content": {"size": large.len(), "mimeType": "text/html", "text": large}}},
        {"startedDateTime": "2026-11-10T10:00:03.000Z", "time": 20.0, "serverIPAddress": "10.0.0.1",
         "request": {"method": "GET", "url": "https://shop.example.com/gone", "headers": []},
         "response": {"status": 204, "headers": [], "content": {"size": 4096, "mimeType": "text/plain"}}},
    ]}})
}

#[test]
fn a_typescript_project_has_recorded_beside_its_config_and_keeps_an_earlier_store() {
    let dir = scratch("ts-where");
    assert_eq!(
        recorded::dir_for(&dir.join("shop.ts")),
        dir.join("shop.recorded")
    );
    std::fs::write(dir.join("breaktest.config.ts"), "export default {};\n").unwrap();
    assert_eq!(
        recorded::dir_for(&dir.join("breaktest.config.ts")),
        dir.join("recorded")
    );
    assert_eq!(recorded::dir_for(&dir), dir.join("recorded"));
    // The store of earlier versions, `breaktest.config.recorded/`, is still the one in use.
    std::fs::create_dir_all(dir.join("breaktest.config.recorded")).unwrap();
    assert_eq!(
        recorded::dir_for(&dir),
        dir.join("breaktest.config.recorded")
    );
    std::fs::create_dir_all(dir.join("recorded")).unwrap();
    assert_eq!(recorded::dir_for(&dir), dir.join("recorded"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_har_import_into_a_typescript_project_stores_a_recording_for_every_request() {
    let dir = scratch("ts-import");
    let har_file = dir.join("shop.har");
    std::fs::write(&har_file, recording().to_string()).unwrap();
    // The folder does not exist yet: the import makes it.
    let out = dir.join("project/breaktest.config.ts");
    let converted = har::import(&har_file, &out, &Options::default()).unwrap();
    assert_eq!(converted.requests, 4);
    assert!(
        std::fs::read_to_string(&out)
            .unwrap()
            .contains("defineProject")
    );
    let project = bt_plan::typescript::prepare(&out).unwrap_or_else(|e| panic!("{e:?}"));
    let uses = project.recording_uses();
    assert!(uses.certain(), "{uses:?}");
    let used = uses.ids;
    assert_eq!(used.len(), 4, "{used:?}");
    let store = recorded::dir_for(&out);
    assert_eq!(store, dir.join("project/recorded"));
    let status = recorded::status(&store, &used);
    assert_eq!(status.stored.len(), 4);
    assert!(
        status.orphaned.is_empty() && status.missing.is_empty(),
        "{status:?}"
    );
    // A single `.ts` file keeps its store beside it.
    let single = dir.join("shop.ts");
    har::import(&har_file, &single, &Options::default()).unwrap();
    assert_eq!(recorded::stored(&dir.join("shop.recorded")).len(), 4);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn recordings_are_made_from_the_har_entries_and_read_back_whole() {
    let root = recording();
    let pairs: Vec<(String, usize)> = vec![
        ("ka1".into(), 0),
        ("kb2".into(), 1),
        ("kc3".into(), 2),
        ("kd4".into(), 3),
        ("none".into(), 99),
    ];
    let made = recorded::from_har(&root, &pairs, "shop.har");
    assert_eq!(
        made.len(),
        4,
        "an index the HAR does not have makes no recording"
    );

    let login = &made[0];
    assert_eq!(
        (login.version, login.id.as_str(), login.source.as_str()),
        (1, "ka1", "shop.har")
    );
    assert_eq!(login.started_at, "2026-11-10T10:00:00.000Z");
    assert_eq!(
        (
            login.request.method.as_str(),
            login.request.url.as_str(),
            login.request.http_version.as_str()
        ),
        ("POST", "https://shop.example.com/api/login", "HTTP/2")
    );
    // Headers keep their order and their repeats.
    assert_eq!(
        login.request.headers,
        ["Accept: application/json", "Cookie: a=1", "Cookie: b=2"]
    );
    assert_eq!(
        login.request.body.as_ref().unwrap().text.as_deref(),
        Some("{\"user\":\"anna\"}")
    );
    assert_eq!(
        (login.response.status, login.response.status_text.as_str()),
        (200, "OK")
    );
    assert_eq!(
        login.response.headers,
        ["Content-Type: application/json", "Set-Cookie: s=1"]
    );
    let body = login.response.body.as_ref().unwrap();
    assert_eq!(
        (body.mime_type.as_str(), body.size, body.text.as_deref()),
        ("application/json", 16, Some("{\"token\":\"abc\"}\n"))
    );
    // Phases the recording does not have (-1) are left out.
    let phases: Vec<(&str, f64)> = login
        .timings
        .iter()
        .map(|(k, v)| (k.as_str(), *v))
        .collect();
    assert_eq!(
        phases,
        [
            ("connect", 10.5),
            ("dns", 2.0),
            ("receive", 8.5),
            ("send", 0.5),
            ("total", 51.5),
            ("wait", 30.0)
        ]
    );

    // A binary body and a large text body are kept as bytes, for files of their own.
    let image = made[1].response.body.as_ref().unwrap();
    assert_eq!(
        (image.size, image.text.as_deref(), image.bytes.as_deref()),
        (6, None, Some(&[0x89, b'P', b'N', b'G', 0x00, 0x01][..]))
    );
    assert_eq!(image.as_text(), None);
    let page = made[2].response.body.as_ref().unwrap();
    assert!(
        page.text.is_none()
            && page.bytes.as_ref().is_some_and(|b| b.len() == 88_000)
            && page.as_text().is_some()
    );
    // A body the browser did not keep: only its size is known.
    let gone = made[3].response.body.as_ref().unwrap();
    assert_eq!(
        (
            gone.size,
            gone.omitted.as_deref(),
            gone.text.as_deref(),
            gone.bytes.as_deref()
        ),
        (4096, Some("not in the recording"), None, None)
    );
    assert!(made[1].request.body.is_none());

    let dir = scratch("roundtrip").join("recorded");
    recorded::save(&dir, &made).unwrap();
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "ka1.json",
            "kb2.json",
            "kb2.response.body",
            "kc3.json",
            "kc3.response.body",
            "kd4.json"
        ]
    );
    // The JSON is readable text with one header a line; the body files are the bytes as they are.
    let json = std::fs::read_to_string(dir.join("ka1.json")).unwrap();
    assert!(
        json.contains("\n      \"Cookie: a=1\",\n      \"Cookie: b=2\"\n") && json.ends_with("}\n"),
        "{json}"
    );
    assert!(!json.contains("bytes"), "{json}");
    assert_eq!(
        std::fs::read(dir.join("kb2.response.body")).unwrap(),
        [0x89, b'P', b'N', b'G', 0x00, 0x01]
    );
    assert!(
        std::fs::read_to_string(dir.join("kb2.json"))
            .unwrap()
            .contains("\"file\": \"kb2.response.body\"")
    );
    assert_eq!(
        std::fs::read(dir.join("kc3.response.body")).unwrap().len(),
        88_000
    );

    for original in &made {
        let mut read = recorded::load(&dir, &original.id).unwrap();
        // Read back, a body in a file names that file.
        for body in [&mut read.request.body, &mut read.response.body]
            .into_iter()
            .flatten()
        {
            body.file = None;
        }
        assert_eq!(&read, original);
    }
    assert!(recorded::load(&dir, "nope").is_err());
    assert!(
        recorded::load(&dir, "../ka1")
            .unwrap_err()
            .contains("cannot name a recording")
    );
    std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
}

#[test]
fn bodies_are_inline_text_or_files_or_left_out_by_size() {
    assert_eq!(
        Body::new("text/plain", b"hello".to_vec()).text.as_deref(),
        Some("hello")
    );
    // Not UTF-8, or with a NUL: bytes.
    assert!(Body::new("x", vec![0xff, 0xfe]).bytes.is_some());
    assert!(Body::new("x", b"a\0b".to_vec()).text.is_none());
    let at_limit = Body::new("text/plain", vec![b'a'; recorded::INLINE_LIMIT]);
    assert!(at_limit.text.is_some() && at_limit.bytes.is_none());
    let over = Body::new("text/plain", vec![b'a'; recorded::INLINE_LIMIT + 1]);
    assert!(over.text.is_none() && over.bytes.is_some());
    let huge = Body::new("video/mp4", vec![0; recorded::BODY_LIMIT + 1]);
    assert_eq!(
        (
            huge.size as usize,
            huge.bytes.is_none(),
            huge.omitted.as_deref()
        ),
        (recorded::BODY_LIMIT + 1, true, Some("larger than 8 MiB"))
    );
}

#[test]
fn the_store_is_compared_with_the_plan_and_orphans_are_removed() {
    let dir = scratch("status").join("recorded");
    assert_eq!(
        recorded::status(&dir, &["ka1".into()]).missing,
        ["ka1"],
        "no store yet"
    );
    recorded::save(
        &dir,
        &recorded::from_har(
            &recording(),
            &[("ka1".into(), 0), ("kb2".into(), 1), ("kc3".into(), 2)],
            "shop.har",
        ),
    )
    .unwrap();
    std::fs::write(dir.join("README.txt"), "not a recording").unwrap();
    let used: Vec<String> = ["ka1", "ka1", "kz9"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let status = recorded::status(&dir, &used);
    assert_eq!(
        status
            .stored
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        ["ka1", "kb2", "kc3"]
    );
    // The size on disk counts a recording's body file.
    assert!(status.stored[2].1 > 88_000, "{:?}", status.stored);
    assert_eq!(status.orphaned, ["kb2", "kc3"]);
    assert_eq!(status.missing, ["kz9"]);
    assert_eq!(status.shared, ["ka1"]);

    assert!(recorded::remove(&dir, &["../x".into()]).is_err());
    assert_eq!(recorded::remove(&dir, &status.orphaned).unwrap(), 2);
    assert_eq!(
        recorded::remove(&dir, &status.orphaned).unwrap(),
        0,
        "already gone"
    );
    let mut left: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(
        left,
        ["README.txt", "ka1.json"],
        "the body files went with their recordings; other files stay"
    );
    // The folder goes with its last file.
    std::fs::remove_file(dir.join("README.txt")).unwrap();
    assert_eq!(recorded::remove(&dir, &["ka1".into()]).unwrap(), 1);
    assert!(!dir.exists());
    std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
}

/// The request ids a TypeScript project's requests carry, in order.
fn rec_ids(plan: &Path) -> Vec<String> {
    let project = bt_plan::typescript::prepare(plan).unwrap_or_else(|e| panic!("{e:?}"));
    project.recording_uses().ids
}

#[test]
fn a_har_import_writes_a_recording_for_every_request_of_the_plan() {
    let dir = scratch("import");
    let har_file = dir.join("shop.har");
    std::fs::write(&har_file, recording().to_string()).unwrap();
    let out = dir.join("shop.ts");
    let converted = har::import(&har_file, &out, &Options::default()).unwrap();
    assert_eq!(converted.requests, 4);
    let ids = rec_ids(&out);
    assert_eq!(ids.len(), 4);
    let store = recorded::dir_for(&out);
    assert_eq!(store, dir.join("shop.recorded"));
    let status = recorded::status(&store, &ids);
    assert_eq!(status.stored.len(), 4);
    assert!(
        status.orphaned.is_empty() && status.missing.is_empty() && status.shared.is_empty(),
        "{status:?}"
    );
    // Each id names the exchange its request was made from.
    for (id, index) in &converted.recorded {
        let read = recorded::load(&store, id).unwrap();
        assert_eq!(
            read.request.url,
            recording()["log"]["entries"][*index]["request"]["url"]
                .as_str()
                .unwrap()
        );
        assert_eq!(read.source, "shop.har");
    }
    let login = recorded::load(&store, &converted.recorded[0].0).unwrap();
    assert_eq!(
        login.response.body.unwrap().text.as_deref(),
        Some("{\"token\":\"abc\"}\n")
    );

    // Without request ids there is nothing to keep, and no folder.
    let bare = dir.join("bare.ts");
    har::import(
        &har_file,
        &bare,
        &Options {
            record_ids: false,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!dir.join("bare.recorded").exists());

    // Into a project folder's configuration the store is `recorded/`.
    let project = dir.join("project");
    std::fs::create_dir_all(&project).unwrap();
    har::import(
        &har_file,
        &project.join("breaktest.config.ts"),
        &Options::default(),
    )
    .unwrap();
    assert_eq!(recorded::stored(&project.join("recorded")).len(), 4);
    std::fs::remove_dir_all(dir).unwrap();
}

fn listing(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| {
            (
                e.file_name().to_string_lossy().into_owned(),
                std::fs::read(e.path()).unwrap(),
            )
        })
        .collect();
    files.sort();
    files
}

#[test]
fn an_import_never_replaces_a_recording_already_in_the_store() {
    let dir = scratch("again");
    let har_file = dir.join("shop.har");
    std::fs::write(&har_file, recording().to_string()).unwrap();
    let out = dir.join("shop.ts");
    let first = har::import(&har_file, &out, &Options::default()).unwrap();
    let store = recorded::dir_for(&out);
    let before = listing(&store);
    // The plan no longer names them (replaced, or a flow that does not load): the same
    // recording imported again still gets ids of its own.
    std::fs::write(&out, "// replaced\n").unwrap();
    let second = har::import(&har_file, &out, &Options::default()).unwrap();
    let firsts: Vec<&String> = first.recorded.iter().map(|(id, _)| id).collect();
    assert!(
        second.recorded.iter().all(|(id, _)| !firsts.contains(&id)),
        "{:?} / {:?}",
        first.recorded,
        second.recorded
    );
    assert_eq!(recorded::stored(&store).len(), 8);
    let after = listing(&store);
    for file in &before {
        assert!(after.contains(file), "{} was changed", file.0);
    }
    // Writing a file that is there already is refused, before anything is written.
    let made = recorded::from_har(
        &recording(),
        &[("new1".into(), 0), (second.recorded[0].0.clone(), 1)],
        "other.har",
    );
    assert!(
        recorded::add(&store, &made)
            .unwrap_err()
            .contains("already exists")
    );
    assert!(!store.join("new1.json").exists());
    assert_eq!(listing(&store), after);
    // A user's own file with a recording's name is not replaced either.
    std::fs::write(store.join("mine.json"), "{\"mine\": true}").unwrap();
    assert!(
        recorded::add(
            &store,
            &recorded::from_har(&recording(), &[("mine".into(), 0)], "x.har")
        )
        .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(store.join("mine.json")).unwrap(),
        "{\"mine\": true}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_failed_import_leaves_no_recordings_behind() {
    let dir = scratch("failed");
    let har_file = dir.join("shop.har");
    std::fs::write(&har_file, recording().to_string()).unwrap();
    // The plan cannot be written: a folder is in the way.
    let out = dir.join("shop.ts");
    std::fs::create_dir_all(&out).unwrap();
    assert!(har::import(&har_file, &out, &Options::default()).is_err());
    assert!(
        !dir.join("shop.recorded").exists(),
        "the store it made is gone"
    );
    // Into a store that was there: what it had stays, what the import added goes.
    let other = dir.join("other.ts");
    har::import(&har_file, &other, &Options::default()).unwrap();
    let store = recorded::dir_for(&other);
    let before = listing(&store);
    std::fs::remove_file(&other).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    assert!(har::import(&har_file, &other, &Options::default()).is_err());
    assert_eq!(listing(&store), before);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn saving_a_recording_again_replaces_it_whole() {
    let dir = scratch("resave").join("recorded");
    let mut made = recorded::from_har(&recording(), &[("kc3".into(), 2)], "shop.har");
    recorded::save(&dir, &made).unwrap();
    assert!(dir.join("kc3.response.body").is_file());
    // Its body is small enough to be inline now: the body file it used goes.
    made[0].response.body = Some(Body::new("text/html", b"<p>short</p>".to_vec()));
    recorded::save(&dir, &made).unwrap();
    let names: Vec<String> = listing(&dir).into_iter().map(|(name, _)| name).collect();
    assert_eq!(
        names,
        ["kc3.json"],
        "no body file and no temporary file left"
    );
    assert_eq!(
        recorded::load(&dir, "kc3")
            .unwrap()
            .response
            .body
            .unwrap()
            .text
            .as_deref(),
        Some("<p>short</p>")
    );
    std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
}

#[test]
fn only_recordings_count_as_recordings() {
    let dir = scratch("own-files").join("recorded");
    recorded::save(
        &dir,
        &recorded::from_har(
            &recording(),
            &[("ka1".into(), 0), ("kb2".into(), 1)],
            "shop.har",
        ),
    )
    .unwrap();
    // A user's own files, named as recordings are.
    std::fs::write(dir.join("notes.json"), "{\"todo\": [1, 2]}").unwrap();
    std::fs::write(dir.join("broken.json"), "{ not json").unwrap();
    let mut renamed: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("ka1.json")).unwrap()).unwrap();
    std::fs::write(dir.join("copy.json"), renamed.to_string()).unwrap();
    std::fs::write(dir.join("copy.response.body"), "bytes").unwrap();
    renamed["id"] = json!("future");
    renamed["version"] = json!(recorded::VERSION + 1);
    std::fs::write(dir.join("future.json"), renamed.to_string()).unwrap();
    std::fs::write(dir.join("loose.response.body"), "no recording").unwrap();

    let status = recorded::status(&dir, &[]);
    assert_eq!(
        status
            .stored
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        ["ka1", "kb2"]
    );
    assert_eq!(status.orphaned, ["ka1", "kb2"]);
    let mine = ["notes", "broken", "copy", "future", "loose"].map(String::from);
    assert_eq!(recorded::remove(&dir, &mine).unwrap(), 0);
    assert_eq!(recorded::remove(&dir, &status.orphaned).unwrap(), 2);
    let left: Vec<String> = listing(&dir).into_iter().map(|(name, _)| name).collect();
    assert_eq!(
        left,
        [
            "broken.json",
            "copy.json",
            "copy.response.body",
            "future.json",
            "loose.response.body",
            "notes.json"
        ]
    );
    std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
}
