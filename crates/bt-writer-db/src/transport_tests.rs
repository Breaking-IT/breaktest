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
        native: false,
        native_v2: false,
        native_plain: false,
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
    assert!(!lane.native);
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
        native: false,
        native_v2: false,
        native_plain: false,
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
    assert!(!lane.native);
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

#[test]
fn native_retry_keeps_the_frame_sequence_and_watermark() {
    check_native_retry(false);
    check_native_retry(true);
}

fn native_lane(listener: &TcpListener) -> Lane {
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

    Lane {
        native: false,
        native_v2: false,
        native_plain: true,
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
    }
}

fn native_transaction(lane: &Lane) -> Vec<TypedBatch> {
    let mut rows = Rows::new(&lane.config);
    rows.native = Some(Box::default());
    rows.transaction(
        SystemTime::now(),
        "test",
        true,
        10,
        20,
        Duration::from_millis(5),
    );
    rows.native.as_mut().unwrap().take()
}

#[test]
fn forwarding_endpoint_negotiates_encoded_native_batches_with_legacy_fallback() {
    use serde_json::{Value, json};

    #[derive(Debug)]
    struct Forwarder(bool);
    impl LocalEndpoint for Forwarder {
        fn forwards_native(&self) -> bool {
            true
        }
        fn post(
            &self,
            path: &str,
            headers: &HashMap<String, String>,
            body: &[u8],
        ) -> Result<Value, String> {
            if path == "/runs/run/hello" {
                return Ok(json!({"native_v1":self.0,"incarnation":"a","sealed":false,
                    "accepted_sequence":0,"checkpoint_sequence":0}));
            }
            assert_eq!(path, "/runs/run/ingest/batch");
            assert_eq!(headers["content-type"], bt_ingest::CONTENT_TYPE);
            assert_eq!(headers["x-watermark-us"], "123");
            assert_eq!(bt_ingest::decode(body)?.tables[0].0, "transactions");
            Ok(json!({"accepted":1,"watermark_us":123}))
        }
    }

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut lane = native_lane(&listener);
    lane.config.local = Some(Arc::new(Forwarder(false)));
    lane.hello().unwrap();
    assert!(!lane.native);
    lane.config.local = Some(Arc::new(Forwarder(true)));
    lane.hello().unwrap();
    assert!(lane.native);
    let groups = native_transaction(&lane);
    native::Pipeline::run(std::slice::from_mut(&mut lane), |pipeline| {
        pipeline.enqueue(1, groups, Some(123), None, 0, false)
    })
    .unwrap();
    assert_eq!(lane.sequence, 1);
    assert!(lane.totals.wire_bytes > 0);
}

#[test]
fn idle_remote_lanes_advance_once_per_second_and_at_the_final_barrier() {
    use serde_json::json;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut lane = native_lane(&listener);
    let server = std::thread::spawn(move || {
        exchange(
            &listener,
            200,
            json!({"native_v1":true, "incarnation":"a",
            "accepted_sequence":0, "checkpoint_sequence":0, "sealed":false}),
        );
        let advance = |seq: u64, t: i64| {
            let req = exchange(
                &listener,
                200,
                json!({"accepted_sequence":seq,"watermark_us":t}),
            );
            assert_eq!(req.path, "/runs/run/watermark");
            assert_eq!(req.headers["x-sequence"], seq.to_string());
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&req.body).unwrap()["before_us"],
                t
            );
        };
        advance(0, 100_000);
        advance(0, 1_000_000);
        let batch = exchange(
            &listener,
            200,
            json!({"accepted":1,"watermark_us":1_200_000}),
        );
        assert_eq!(batch.path, "/runs/run/ingest/batch");
        assert_eq!(batch.headers["x-watermark-us"], "1200000");
        advance(1, 1_400_000);
    });
    lane.hello().unwrap();
    lane.state.queued.store(70, Ordering::Relaxed);
    native::Pipeline::run(std::slice::from_mut(&mut lane), |pipeline| {
        for t in [100_000, 200_000, 999_999] {
            pipeline.enqueue(1, vec![], Some(t), Some(t), 10, false)?;
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(lane.watermark, 100_000);
    assert_eq!(lane.state.queued.load(Ordering::Relaxed), 40);
    let groups = native_transaction(&lane);
    native::Pipeline::run(std::slice::from_mut(&mut lane), |pipeline| {
        pipeline.enqueue(1, vec![], Some(1_000_000), None, 10, false)?;
        pipeline.enqueue(1, groups, Some(1_200_000), None, 10, false)?;
        pipeline.enqueue(1, vec![], Some(1_300_000), None, 10, false)?;
        pipeline.enqueue(1, vec![], Some(1_400_000), None, 10, true)
    })
    .unwrap();
    assert_eq!(lane.watermark, 1_400_000);
    assert_eq!(lane.state.queued.load(Ordering::Relaxed), 0);
    server.join().unwrap();
}

fn check_native_retry(plain: bool) {
    use serde_json::json;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut lane = native_lane(&listener);
    let server = std::thread::spawn(move || {
        exchange(
            &listener,
            200,
            json!({"native_v1":true, "native_v1_plain":plain, "incarnation":"a",
            "accepted_sequence":0, "checkpoint_sequence":0, "sealed":false}),
        );
        let first = exchange(&listener, 503, json!({}));
        let retry = exchange(&listener, 200, json!({"accepted":1,"watermark_us":123}));
        assert_eq!(first.path, "/runs/run/ingest/batch");
        for msg in [&first, &retry] {
            assert_eq!(msg.headers["content-type"], bt_ingest::CONTENT_TYPE);
            assert!(!msg.headers.contains_key("content-encoding"));
            assert_eq!(msg.headers["x-sequence"], "1");
            assert_eq!(msg.headers["x-watermark-us"], "123");
        }
        assert_eq!(first.body, retry.body);
        assert_eq!(first.body.starts_with(b"BTI1"), plain);
        assert_eq!(
            bt_ingest::decode(&first.body).unwrap().tables[0].0,
            "transactions"
        );
    });
    lane.hello().unwrap();

    assert!(lane.native);
    assert_eq!(lane.native_plain, plain);
    let groups = native_transaction(&lane);
    native::Pipeline::run(std::slice::from_mut(&mut lane), |pipeline| {
        pipeline.enqueue(1, groups, Some(123), None, 0, false)
    })
    .unwrap();
    assert_eq!(lane.sequence, 1);
    assert_eq!(lane.totals.retries, 1);
    assert_eq!(lane.watermark, 123);
    server.join().unwrap();
}

#[test]
fn pipeline_overlaps_sources_but_commits_each_flush_in_order() {
    #[derive(Debug)]
    struct Probe {
        wait: Mutex<Receiver<()>>,
        ready: Queue<()>,
        committed: Mutex<Vec<i64>>,
        threads: Mutex<HashMap<String, std::thread::ThreadId>>,
    }
    impl LocalEndpoint for Probe {
        fn post(
            &self,
            path: &str,
            headers: &HashMap<String, String>,
            body: &[u8],
        ) -> Result<serde_json::Value, String> {
            assert_eq!(path, "/runs/run/watermark");
            let seq = headers["x-sequence"].parse::<u64>().unwrap();
            let request: serde_json::Value = serde_json::from_slice(body).unwrap();
            Ok(serde_json::json!({"accepted_sequence":seq, "watermark_us":request["before_us"]}))
        }
        fn ingest_typed(
            &self,
            _: &str,
            h: &HashMap<String, String>,
            _: &TypedBatch,
        ) -> Result<serde_json::Value, String> {
            let token = &h["authorization"];
            let id = std::thread::current().id();
            assert_eq!(
                *self
                    .threads
                    .lock()
                    .unwrap()
                    .entry(token.clone())
                    .or_insert(id),
                id
            );
            let seq = h["x-sequence"].parse::<u64>().unwrap();
            if token == "Bearer slow" && seq == 1 {
                self.wait
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap();
            }
            if token == "Bearer fast" && seq == 2 {
                self.ready.send(()).unwrap();
            }
            Ok(serde_json::json!({"accepted":seq,"watermark_us":seq*100}))
        }
        fn committed(&self, through: i64) {
            self.committed.lock().unwrap().push(through);
        }
    }
    let (release, wait) = channel();
    let (ready, event) = channel();
    let probe = Arc::new(Probe {
        wait: Mutex::new(wait),
        ready,
        committed: Mutex::new(vec![]),
        threads: Mutex::default(),
    });
    let state = Arc::new(State::new(Arc::new(AtomicBool::new(false)), 100, false));
    state.queued.store(100, Ordering::Relaxed);
    let mut lanes = ["slow", "fast"].map(|token| Lane {
        native: true,
        native_v2: false,
        native_plain: false,
        agent: agent(),
        config: Config {
            local: Some(probe.clone()),
            url: String::new(),
            run_id: "run".into(),
            token: token.into(),
            location: "local".into(),
            node_name: "test".into(),
            error_details: false,
            response_bodies: false,
            queue_bytes: DEFAULT_QUEUE_BYTES,
        },
        incarnation: "test".into(),
        sequence: 0,
        watermark: i64::MIN,
        precision: TimestampPrecision::default(),
        totals: Totals::default(),
        state: state.clone(),
    });
    native::Pipeline::run(&mut lanes, |pipeline| {
        for t in [100, 200] {
            pipeline.enqueue(
                2,
                vec![TypedBatch::default(); 2],
                Some(t),
                Some(t),
                50,
                false,
            )?;
        }
        event.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(state.queued.load(Ordering::Relaxed), 100);
        assert!(probe.committed.lock().unwrap().is_empty());
        release.send(()).unwrap();
        Ok(())
    })
    .unwrap();
    assert_eq!(state.queued.load(Ordering::Relaxed), 0);
    assert_eq!(*probe.committed.lock().unwrap(), [100, 200]);
    // Embedded consumers still see exact subsecond progress on idle lanes.
    native::Pipeline::run(&mut lanes, |pipeline| {
        pipeline.enqueue(1, vec![], Some(250), Some(250), 0, false)
    })
    .unwrap();
    assert_eq!(*probe.committed.lock().unwrap(), [100, 200, 250]);
    assert!(
        lanes
            .iter()
            .all(|lane| lane.sequence == 2 && lane.watermark == 250)
    );
}
