//! Exercise retries and restart recovery against a store with scripted responses.
use super::*;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

struct Request {
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn exchange(listener: &TcpListener, status: u16, json: serde_json::Value) -> Request {
    let (mut socket, _) = listener.accept().unwrap();
    let mut reader = BufReader::new(&socket);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let path = line.split_whitespace().nth(1).unwrap().to_owned();
    let mut headers = HashMap::new();
    loop {
        line.clear();
        assert!(reader.read_line(&mut line).unwrap() > 0);
        if line == "\r\n" {
            break;
        }
        let (name, value) = line.split_once(':').unwrap();
        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
    }
    let mut body = vec![
        0;
        headers
            .get("content-length")
            .map_or(0, |s| s.parse().unwrap())
    ];
    reader.read_exact(&mut body).unwrap();
    let reply = json.to_string();
    write!(socket, "HTTP/1.1 {status} reply\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
    Request {
        path,
        headers,
        body,
    }
}

#[test]
fn provisioning_uses_the_application_profile_and_only_falls_back_for_a_missing_route() {
    use serde_json::json;
    let profile: serde_json::Value =
        serde_json::from_str(include_str!("run-profile.json")).unwrap();
    let mut calls = Vec::new();
    provision_run("test", "one, two", |path, body| {
        calls.push((path.to_owned(), body.clone()));
        if path == "/profiles/create" {
            return Err("404 route".into());
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(calls.len(), 2);
    let (path, body) = &calls[0];
    assert_eq!(path, "/profiles/create");
    assert_eq!(body["profile"], profile);
    assert_eq!(body["source_tokens"], json!(["one", "two"]));
    let (path, legacy) = &calls[1];
    assert_eq!(path, "/runs/create");
    assert_eq!(
        legacy,
        &json!({"run_id":"test", "origin_us":body["origin_us"],
            "source_tokens":["one", "two"], "block_seconds":10})
    );
    for reason in ["400 invalid profile", "404 run", "409 already exists"] {
        let error = provision_run("test", "one", |path, _| {
            assert_eq!(path, "/profiles/create");
            Err(reason.into())
        })
        .unwrap_err();
        assert_eq!(error, reason);
    }
}

#[test]
fn retries_identical_batches_and_finishes_with_the_rebased_sequence() {
    use serde_json::json;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let config = Config {
        local: None,
        url: format!("http://{}", listener.local_addr().unwrap()),
        run_id: "run".into(),
        token: "source".into(),
        location: "local".into(),
        node_name: "test".into(),
        error_details: true,
        response_bodies: false,
        queue_bytes: DEFAULT_QUEUE_BYTES,
    };
    let server = std::thread::spawn(move || {
        let hello = |inc, seq| json!({"incarnation":inc, "accepted_sequence":seq, "checkpoint_sequence":seq, "sealed":false});
        let registered = exchange(&listener, 200, hello("first", 8));
        assert_eq!(registered.path, "/runs/run/hello");
        assert_eq!(registered.headers["authorization"], "Bearer source");
        let first = exchange(&listener, 429, json!({}));
        let retried = exchange(&listener, 409, json!({}));
        assert_eq!(retried.headers["x-sequence"], "9");
        assert_eq!(retried.body, first.body);
        assert_eq!(
            retried.headers["content-type"],
            first.headers["content-type"]
        );
        assert_eq!(
            exchange(&listener, 200, hello("second", 2)).path,
            registered.path
        );
        let rebased = exchange(&listener, 200, json!({"accepted":3, "watermark_us":100}));
        assert_eq!(rebased.path, "/runs/run/ingest/batch");
        assert_eq!(rebased.headers["x-sequence"], "3");
        assert_eq!(rebased.headers["x-incarnation"], "second");
        assert_eq!(rebased.headers["x-watermark-us"], "100");
        assert_eq!(rebased.headers["content-encoding"], "zstd");
        assert_eq!(rebased.body, first.body);
        // Losing the finish ACK across a restart requires a new finish barrier
        // even if the checkpoint already covers the final batch.
        assert_eq!(exchange(&listener, 409, json!({})).path, "/runs/run/finish");
        exchange(&listener, 200, hello("third", 3));
        let finish = exchange(
            &listener,
            200,
            json!({"accepted_sequence":3, "finished":true}),
        );
        assert_eq!(finish.path, "/runs/run/finish");
        assert_eq!(finish.headers["x-sequence"], "3");
        assert_eq!(finish.headers["x-incarnation"], "third");
    });
    let mut lane = Lane {
        agent: agent(),
        config,
        incarnation: String::new(),
        sequence: 0,
        watermark: i64::MIN,
        precision: TimestampPrecision::default(),
        totals: Totals::default(),
        state: Arc::new(State::new(
            Arc::new(AtomicBool::new(false)),
            DEFAULT_QUEUE_BYTES,
            true,
        )),
    };
    lane.hello().unwrap();
    let mut rows = Rows::new(&lane.config);
    rows.transaction(
        SystemTime::now(),
        "test",
        true,
        10,
        20,
        Duration::from_millis(5),
    );
    lane.send(
        batches(vec![("transactions", rows.transactions)]),
        Some(100),
    )
    .unwrap();
    assert_eq!(lane.sequence, 3);
    lane.post(
        "/finish",
        b"",
        "application/octet-stream",
        lane.sequence,
        None,
    )
    .unwrap();
    server.join().unwrap();
}

#[test]
fn a_duplicate_batch_on_the_same_incarnation_counts_as_delivered() {
    use serde_json::json;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let config = Config {
        local: None,
        url: format!("http://{}", listener.local_addr().unwrap()),
        run_id: "run".into(),
        token: "source".into(),
        location: "local".into(),
        node_name: "test".into(),
        error_details: true,
        response_bodies: false,
        queue_bytes: DEFAULT_QUEUE_BYTES,
    };
    let server = std::thread::spawn(move || {
        let hello = |seq| json!({"incarnation":"same", "accepted_sequence":seq, "checkpoint_sequence":0, "sealed":false});
        exchange(&listener, 200, hello(0));
        // The store took the batch, but its acknowledgement never arrived: the retry is a duplicate.
        let first = exchange(&listener, 409, json!({}));
        assert_eq!(first.path, "/runs/run/ingest/batch");
        assert_eq!(first.headers["x-sequence"], "1");
        assert_eq!(exchange(&listener, 200, hello(1)).path, "/runs/run/hello");
        let finish = exchange(
            &listener,
            200,
            json!({"accepted_sequence":1, "finished":true}),
        );
        assert_eq!(finish.path, "/runs/run/finish");
        assert_eq!(finish.headers["x-sequence"], "1");
    });
    let mut lane = Lane {
        agent: agent(),
        config,
        incarnation: String::new(),
        sequence: 0,
        watermark: i64::MIN,
        precision: TimestampPrecision::default(),
        totals: Totals::default(),
        state: Arc::new(State::new(
            Arc::new(AtomicBool::new(false)),
            DEFAULT_QUEUE_BYTES,
            true,
        )),
    };
    lane.hello().unwrap();
    let mut rows = Rows::new(&lane.config);
    rows.transaction(
        SystemTime::now(),
        "test",
        true,
        10,
        20,
        Duration::from_millis(5),
    );
    lane.send(batches(vec![("transactions", rows.transactions)]), None)
        .unwrap();
    assert_eq!(lane.sequence, 1);
    lane.post(
        "/finish",
        b"",
        "application/octet-stream",
        lane.sequence,
        None,
    )
    .unwrap();
    server.join().unwrap();
}
