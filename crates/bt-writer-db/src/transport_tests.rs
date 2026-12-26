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
        replay: None,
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
        replay: None,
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
        replay: None,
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
        replay: None,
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

mod checkpoint_replay {
    use super::*;
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};

    // Local endpoints also cover embedded stores that ordinarily negotiate
    // typed (unencoded) batches. This test store only accepts encoded posts.
    #[derive(Debug)]
    struct Store(Mutex<Script>);

    #[derive(Debug, Default)]
    struct Script {
        steps: std::collections::VecDeque<Step>,
        frames: Vec<(Vec<u8>, String, Option<String>)>,
        request_counts: Vec<u64>,
    }

    #[derive(Debug)]
    enum Step {
        Hello(&'static str, usize, i64),
        DeferredHello(&'static str),
        LostStageAck,
        Stage(usize, usize),
        RecoveredStage,
        Batch(usize, usize, i64),
        CopyRequests(usize, u64),
        BadFinish,
        Conflict(&'static str),
        Checkpoint(usize),
        Watermark(usize, i64, usize),
        Finish(usize, usize),
        FinishedHello(usize),
        InvalidSeal(&'static str, Value),
        MalformedFinish,
    }
    use Step::*;

    impl Script {
        fn receipt(&self, accepted: usize, checkpoint: usize) -> Value {
            let mut prefix = [0u8; 32];
            for (i, (frame, _, _)) in self.frames[..accepted].iter().enumerate() {
                prefix = Sha256::new()
                    .chain_update(prefix)
                    .chain_update((i as u64 + 1).to_le_bytes())
                    .chain_update(Sha256::digest(frame))
                    .finalize()
                    .into();
            }
            let hash: String = prefix.iter().map(|b| format!("{b:02x}")).collect();
            let rows = self.request_counts[..accepted].iter().sum::<u64>();
            json!({"accepted_sequence":accepted,"checkpoint_sequence":checkpoint,"replay_hash":hash,
                "replay_request_rows":rows})
        }

        fn hello(&self, incarnation: &str, through: usize, watermark: i64) -> Value {
            let mut reply = self.receipt(through, through);
            reply.as_object_mut().unwrap().extend(json!({
                "incarnation":incarnation,"sealed":false,"finished":false,"checkpoint_replay":true,
                "run_generation":"r1","source":0,"epoch":1,"watermark_us":watermark,
                "native_v1":true,"native_v2":true,"native_v1_plain":true
            }).as_object().unwrap().clone());
            reply
        }
    }

    impl LocalEndpoint for Store {
        fn supports_typed(&self) -> bool {
            true
        }

        fn post(
            &self,
            path: &str,
            headers: &HashMap<String, String>,
            body: &[u8],
        ) -> Result<Value, String> {
            let mut script = self.0.lock().unwrap();
            let path = path.strip_prefix("/runs/run").unwrap();
            let step = script.steps.pop_front().expect("unexpected extra request");
            let mut seq = 0;
            assert_eq!(headers["x-checkpoint-replay"], "1");
            if path == "/hello" {
                assert_eq!(
                    serde_json::from_slice::<Value>(body).unwrap()["checkpoint_replay"],
                    true
                );
            } else {
                seq = headers["x-sequence"].parse::<usize>().unwrap();
            }
            if path == "/ingest/batch" {
                let frame = (
                    body.to_vec(),
                    headers["content-type"].clone(),
                    headers.get("x-watermark-us").cloned(),
                );
                let count = if frame.1.starts_with("multipart/") {
                    assert_eq!(headers["content-encoding"], "zstd");
                    if let CopyRequests(_, rows) = step {
                        rows
                    } else {
                        0
                    }
                } else {
                    assert!(!headers.contains_key("content-encoding"));
                    let batch = bt_ingest::decode(body)?;
                    assert_eq!(batch.content_type(), frame.1);
                    batch.requests.len() as u64
                };
                if seq == script.frames.len() + 1 {
                    script.frames.push(frame);
                    script.request_counts.push(count);
                } else {
                    assert_eq!(
                        script.frames[seq - 1],
                        frame,
                        "replay mutated the original frame"
                    );
                }
            }
            Ok(match step {
                Hello(inc, through, watermark) => {
                    assert_eq!(path, "/hello");
                    script.hello(inc, through, watermark)
                }
                DeferredHello(inc) => {
                    assert_eq!(path, "/hello");
                    let mut reply = script.hello(inc, 0, 0);
                    reply["deferred_finish"] = true.into();
                    reply
                }
                RecoveredStage => {
                    assert_eq!(path, "/hello");
                    let mut reply = script.hello("recovered", 0, 0);
                    reply["finished"] = true.into();
                    reply
                }
                FinishedHello(through) => {
                    assert_eq!(path, "/hello");
                    let mut reply = script.hello("sealed", through, 200);
                    reply["sealed"] = true.into();
                    reply["finished"] = true.into();
                    reply
                }
                InvalidSeal(key, value) => {
                    assert_eq!(path, "/hello");
                    let mut reply = script.hello("sealed", script.frames.len(), 200);
                    reply["sealed"] = true.into();
                    reply["finished"] = true.into();
                    reply[key] = value;
                    reply
                }
                MalformedFinish => {
                    assert_eq!(path, "/finish");
                    let mut reply = script.receipt(seq, seq);
                    reply["finished"] = true.into();
                    reply["finish_deferred"] = "true".into();
                    reply
                }
                Conflict(expected) => {
                    assert_eq!(path, expected);
                    return Err("409 conflict".into());
                }
                CopyRequests(expected, _) => {
                    assert_eq!((path, seq), ("/ingest/batch", expected));
                    script.receipt(seq, seq)
                }
                BadFinish => {
                    assert_eq!(path, "/finish");
                    let mut reply = script.receipt(seq, seq);
                    reply["replay_request_rows"] = 0.into();
                    reply["finished"] = true.into();
                    reply
                }
                Batch(expected, checkpoint, watermark) => {
                    assert_eq!((path, seq), ("/ingest/batch", expected));
                    let mut reply = script.receipt(seq, checkpoint);
                    reply["watermark_us"] = watermark.into();
                    reply
                }
                Checkpoint(expected) => {
                    assert_eq!((path, seq), ("/checkpoint-replay", expected));
                    script.receipt(seq, seq)
                }
                Watermark(expected, wanted, checkpoint) => {
                    assert_eq!((path, seq), ("/watermark", expected));
                    assert_eq!(
                        serde_json::from_slice::<Value>(body).unwrap()["before_us"],
                        wanted
                    );
                    let mut reply = script.receipt(seq, checkpoint);
                    reply["watermark_us"] = wanted.into();
                    reply
                }
                Stage(_, _) | LostStageAck => {
                    assert_eq!(path, "/finish");
                    assert_eq!(headers["content-type"], "application/json");
                    assert_eq!(body, br#"{"defer_checkpoint":true}"#);
                    let Stage(expected, checkpoint) = step else {
                        return Err("503 lost response".into());
                    };
                    assert_eq!(seq, expected);
                    let mut reply = script.receipt(seq, checkpoint);
                    reply["finished"] = true.into();
                    reply["finish_deferred"] = true.into();
                    reply
                }
                Finish(expected, checkpoint) => {
                    assert_eq!((path, seq), ("/finish", expected));
                    assert_eq!(headers["content-type"], "application/octet-stream");
                    assert!(body.is_empty());
                    let mut reply = script.receipt(seq, checkpoint);
                    reply["finished"] = true.into();
                    reply
                }
            })
        }
    }

    fn lane(limit: usize, steps: impl IntoIterator<Item = Step>) -> (Lane, Arc<Store>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut lane = native_lane(&listener);
        let store = Arc::new(Store(Mutex::new(Script {
            steps: steps.into_iter().collect(),
            ..Default::default()
        })));
        lane.config.local = Some(store.clone());
        lane.replay = Some(reconcile::Replay::new(limit));
        lane.hello().unwrap();
        (lane, store)
    }

    fn finish(lane: &mut Lane) -> Result<(), String> {
        lane.post(
            "/finish",
            b"",
            "application/octet-stream",
            lane.sequence,
            None,
        )
    }

    #[test]
    fn replay_survives_a_second_restart_and_restores_standalone_watermarks() {
        let (mut lane, store) = lane(
            8192,
            [
                Hello("a", 0, 0),
                Batch(1, 0, 100),
                Batch(2, 0, 100),
                Watermark(2, 125, 0),
                Conflict("/ingest/batch"),
                Hello("b", 0, 0),
                Batch(1, 0, 100),
                Conflict("/ingest/batch"),
                Hello("c", 1, 100),
                Batch(2, 1, 100),
                Batch(3, 1, 100),
                // This standalone watermark is reissued after the entire suffix.
                // Simulate a lost finish ACK with durable publication.
                Watermark(3, 125, 1),
                Conflict("/finish"),
                FinishedHello(3),
            ],
        );
        for i in 1..=3 {
            lane.send(
                vec![vec![("transactions", vec![i; 7])]],
                (i == 1).then_some(100),
            )
            .unwrap();
            if i == 2 {
                lane.advance(125).unwrap();
            }
        }
        assert_eq!((lane.sequence, lane.watermark), (3, 125));
        finish(&mut lane).unwrap();
        assert_eq!(lane.totals.replayed_batches, 4);
        assert_eq!(lane.totals.reconciliations, 3);
        assert!(store.0.lock().unwrap().steps.is_empty());
    }

    #[test]
    fn replay_forces_wire_for_tagged_embedded_batches_and_skips_a_verified_ack_loss() {
        for plain in [false, true] {
            let (mut lane, store) = lane(
                8192,
                [
                    Hello("a", 0, 0),
                    Conflict("/ingest/batch"),
                    Hello("b", 1, 100),
                    Batch(2, 1, 200),
                    Conflict("/finish"),
                    Hello("c", 1, 100),
                    Batch(2, 1, 200),
                    Finish(2, 2),
                ],
            );
            lane.native_plain = plain;
            let batch = TypedBatch {
                tag_sets: vec![vec![("device".into(), "phone".into())]],
                series: vec![bt_ingest::Series {
                    run_id: "run".into(),
                    tag_set: 1,
                    ..Default::default()
                }],
                requests: vec![bt_ingest::Request::default()],
                ..Default::default()
            };
            native::Pipeline::run(std::slice::from_mut(&mut lane), |pipeline| {
                pipeline.enqueue(1, vec![batch.clone()], Some(100), None, 0, false)?;
                pipeline.enqueue(1, vec![batch], Some(200), None, 0, true)
            })
            .unwrap();
            finish(&mut lane).unwrap();
            let script = store.0.lock().unwrap();
            assert!(script.steps.is_empty());
            assert_eq!(script.frames.len(), 2);
            assert_eq!(script.frames[0].1, bt_ingest::CONTENT_TYPE_V2);
            assert_eq!(script.frames[0].0.starts_with(b"BTI2"), plain);
            assert_eq!(lane.replay.as_ref().unwrap().verified_request_rows, 2);
            assert_eq!(lane.totals.replayed_request_rows, 1);
            assert_eq!(lane.totals.replayed_batches, 1);
        }
    }

    #[test]
    fn full_window_requires_verified_publication_and_oversize_never_sends() {
        let (mut source, store) = lane(
            1024,
            [
                Hello("a", 0, 0),
                Batch(1, 0, 0),
                Checkpoint(1),
                Batch(2, 1, 0),
                Finish(2, 1),
            ],
        );
        for seq in 1..=2 {
            source
                .post("/ingest/batch", &[0; 600], "multipart/mixed", seq, None)
                .unwrap();
        }
        assert!(finish(&mut source).unwrap_err().contains("does not cover"));
        assert_eq!(source.totals.replay_checkpoints, 1);
        assert!(source.totals.replay_peak_bytes <= 1024);
        assert!(store.0.lock().unwrap().steps.is_empty());
        let (mut source, _) = lane(1, [Hello("a", 0, 0)]);
        assert!(
            source
                .post("/ingest/batch", b"x", "multipart/mixed", 1, None)
                .unwrap_err()
                .contains("exceeding")
        );
    }

    #[test]
    fn replay_rejects_conflicts_identity_changes_unsupported_servers_and_unknown_prefixes() {
        let (mut source, store) = lane(
            8192,
            [
                Hello("a", 0, 0),
                Conflict("/ingest/batch"),
                Hello("a", 0, 0),
            ],
        );
        assert!(
            source
                .post("/ingest/batch", b"x", "multipart/mixed", 1, None)
                .unwrap_err()
                .contains("same incarnation")
        );
        let script = store.0.lock().unwrap();
        for (key, bad) in [
            ("run_generation", json!("r2")),
            ("source", json!(1)),
            ("epoch", json!(3)),
            ("checkpoint_replay", json!(false)),
            ("replay_request_rows", json!(1)),
            ("replay_hash", json!("f".repeat(64))),
            ("accepted_sequence", json!(2)),
        ] {
            let mut reply = script.hello("b", 1, 0);
            reply[key] = bad;
            assert!(
                source.register(&reply, false).is_err(),
                "accepted {key} mismatch"
            );
            assert_eq!(source.sequence, 0);
        }
        source.replay = Some(reconcile::Replay::new(8192));
        assert!(
            source
                .register(&script.hello("b", 1, 0), false)
                .unwrap_err()
                .contains("fresh source")
        );
    }

    #[test]
    fn replay_checks_durable_counts_including_copy_requests_across_checkpoints() {
        let (mut lane, store) = lane(
            8192,
            [
                Hello("a", 0, 0),
                CopyRequests(1, 2),
                CopyRequests(2, 3),
                BadFinish,
            ],
        );
        for count in [2, 3] {
            let mut rows = Rows::new(&lane.config);
            for _ in 0..count {
                rows.request(
                    &RequestRow {
                        end: SystemTime::now(),
                        transaction: None,
                        name: "load",
                        ok: true,
                        sent: 1,
                        received: 2,
                        code: "200",
                        connect: None,
                        latency: Duration::ZERO,
                        elapsed: Duration::ZERO,
                    },
                    None,
                );
            }
            lane.send(
                vec![vec![
                    ("requests_raw", rows.requests),
                    ("transactions", vec![0; 2]),
                ]],
                None,
            )
            .unwrap();
        }
        assert_eq!(lane.replay.as_ref().unwrap().verified_request_rows, 5);
        assert!(
            finish(&mut lane)
                .unwrap_err()
                .contains("request count mismatch")
        );
        let mut reply = store.0.lock().unwrap().hello("b", 2, 0);
        reply["finished"] = true.into();
        reply["replay_request_rows"] = 4.into();
        assert!(
            lane.register(&reply, true)
                .unwrap_err()
                .contains("request count mismatch")
        );
    }

    #[test]
    fn replay_requires_distinct_sources_in_one_generation() {
        let (first, store) = lane(8192, [Hello("a", 0, 0)]);
        let previous = [first];
        let mut other = reconcile::Replay::new(8192);
        let mut hello = store.0.lock().unwrap().hello("a", 0, 0);
        other.hello(&hello, 0, false).unwrap();
        assert!(other.check_lane(&previous).is_err());
        hello["source"] = 1.into();
        let mut other = reconcile::Replay::new(8192);
        other.hello(&hello, 0, false).unwrap();
        other.check_lane(&previous).unwrap();
        hello["run_generation"] = "r2".into();
        let mut other = reconcile::Replay::new(8192);
        other.hello(&hello, 0, false).unwrap();
        assert!(other.check_lane(&previous).is_err());
    }

    #[test]
    fn restart_during_pressure_keeps_the_unsent_batch_and_pending_watermark_ordered() {
        let (mut source, store) = lane(
            1024,
            [
                Hello("a", 0, 0),
                Batch(1, 0, 0),
                Conflict("/checkpoint-replay"),
                Hello("b", 0, 0),
                Batch(1, 0, 0),
                Checkpoint(1),
                Batch(2, 1, 0),
                Conflict("/watermark"),
                Hello("c", 1, 0),
                Batch(2, 1, 0),
                Watermark(2, 100, 1),
                Finish(2, 2),
            ],
        );
        for seq in 1..=2 {
            source
                .post(
                    "/ingest/batch",
                    &[seq as u8; 600],
                    "multipart/mixed",
                    seq,
                    None,
                )
                .unwrap();
        }
        source.advance(100).unwrap();
        finish(&mut source).unwrap();
        assert_eq!(source.totals.replay_checkpoints, 2);
        assert_eq!(source.totals.replayed_batches, 2);
        assert_eq!(source.totals.reconciliations, 2);
        assert!(store.0.lock().unwrap().steps.is_empty());
    }

    #[test]
    fn deferred_finish_retries_identically_and_recovers_a_lost_stage_before_confirmation() {
        let (mut first, first_store) = lane(
            8192,
            [
                DeferredHello("a"),
                Batch(1, 0, 100),
                LostStageAck,
                Stage(1, 0),
                // Crash before the synchronous finish on the last lane. This
                // lane learns that its staged data was lost at confirmation.
                Conflict("/finish"),
                DeferredHello("b"),
                Batch(1, 0, 100),
                Finish(1, 1),
            ],
        );
        first
            .post("/ingest/batch", b"x", "multipart/mixed", 1, Some(100))
            .unwrap();
        let (last, last_store) = lane(
            8192,
            [
                DeferredHello("a"),
                Conflict("/finish"),
                DeferredHello("b"),
                Finish(0, 0),
            ],
        );
        let mut lanes = [first, last];
        for lane in &lanes {
            *lane.state.shutdown_progress.lock().unwrap() = Some(0);
        }
        finish_lanes(&mut lanes).unwrap();
        assert_eq!(lanes[0].totals.replayed_batches, 1);
        assert_eq!(lanes[0].totals.retries, 2);
        // Only one progress event per durable finish plus the replayed batch.
        assert_eq!(*lanes[0].state.shutdown_progress.lock().unwrap(), Some(2));
        assert_eq!(*lanes[1].state.shutdown_progress.lock().unwrap(), Some(1));
        assert!(first_store.0.lock().unwrap().steps.is_empty());
        assert!(last_store.0.lock().unwrap().steps.is_empty());
    }

    #[test]
    fn deferred_finish_recovery_reports_progress_only_at_confirmation() {
        let (first, store) = lane(
            8192,
            [
                DeferredHello("a"),
                Conflict("/finish"),
                RecoveredStage,
                Finish(0, 0),
            ],
        );
        let (last, _) = lane(8192, [DeferredHello("a"), Finish(0, 0)]);
        *first.state.shutdown_progress.lock().unwrap() = Some(0);
        let mut lanes = [first, last];
        finish_lanes(&mut lanes).unwrap();
        assert_eq!(*lanes[0].state.shutdown_progress.lock().unwrap(), Some(1));
        assert!(store.0.lock().unwrap().steps.is_empty());
        let mut stale = store.0.lock().unwrap().hello("b", 0, 0);
        stale["finished"] = true.into();
        stale["finish_deferred"] = true.into();
        assert!(
            lanes[0]
                .register(&stale, true)
                .unwrap_err()
                .contains("deferred")
        );
    }

    #[test]
    fn single_lane_or_mixed_capability_always_uses_synchronous_barriers() {
        let (first, first_store) = lane(8192, [DeferredHello("a"), Finish(0, 0)]);
        let (older, older_store) = lane(8192, [Hello("a", 0, 0), Finish(0, 0)]);
        finish_lanes(&mut [first, older]).unwrap();
        assert!(first_store.0.lock().unwrap().steps.is_empty());
        assert!(older_store.0.lock().unwrap().steps.is_empty());
        let (single, store) = lane(8192, [DeferredHello("a"), Finish(0, 0)]);
        finish_lanes(&mut [single]).unwrap();
        assert!(store.0.lock().unwrap().steps.is_empty());
    }

    #[test]
    fn stage_renegotiates_a_synchronous_finish_after_server_downgrade() {
        let (first, store) = lane(
            8192,
            [
                DeferredHello("a"),
                Conflict("/finish"),
                Hello("b", 0, 0),
                Finish(0, 0),
                Finish(0, 0),
            ],
        );
        let (last, _) = lane(8192, [DeferredHello("a"), Finish(0, 0)]);
        finish_lanes(&mut [first, last]).unwrap();
        assert!(store.0.lock().unwrap().steps.is_empty());
    }

    #[test]
    fn seal_between_publication_and_confirmation_requires_a_verified_final_receipt() {
        let (mut first, store) = lane(
            8192,
            [
                DeferredHello("sealed"),
                Batch(1, 0, 100),
                Stage(1, 0),
                Conflict("/finish"),
                FinishedHello(1),
            ],
        );
        first
            .post("/ingest/batch", b"x", "multipart/mixed", 1, Some(100))
            .unwrap();
        let (last, _) = lane(8192, [DeferredHello("sealed"), Finish(0, 0)]);
        *first.state.shutdown_progress.lock().unwrap() = Some(0);
        let mut lanes = [first, last];
        finish_lanes(&mut lanes).unwrap();
        assert_eq!(*lanes[0].state.shutdown_progress.lock().unwrap(), Some(1));
        assert_eq!(lanes[0].totals.reconciliations, 0);
        assert!(store.0.lock().unwrap().steps.is_empty());

        for (key, bad) in [
            ("sealed", json!(false)),
            ("finished", json!(false)),
            ("run_generation", json!("different")),
            ("source", json!(1)),
            ("epoch", json!(2)),
            ("accepted_sequence", json!(0)),
            ("checkpoint_sequence", json!(0)),
            ("replay_hash", json!("e".repeat(64))),
            ("replay_request_rows", json!(11)),
            ("finish_deferred", json!(true)),
            ("finish_deferred", json!("true")),
            ("finish_deferred", Value::Null),
        ] {
            let (mut source, _) = lane(
                8192,
                [
                    Hello("sealed", 0, 0),
                    Batch(1, 0, 0),
                    Conflict("/finish"),
                    InvalidSeal(key, bad),
                ],
            );
            source
                .post("/ingest/batch", b"x", "multipart/mixed", 1, None)
                .unwrap();
            assert!(finish(&mut source).is_err(), "accepted {key} mismatch");
        }
    }

    #[test]
    fn malformed_durable_ack_and_same_incarnation_ingest_conflict_are_rejected() {
        let (mut source, _) = lane(8192, [Hello("a", 0, 0), MalformedFinish]);
        assert!(finish(&mut source).unwrap_err().contains("finish_deferred"));
        let (mut source, _) = lane(
            8192,
            [
                Hello("sealed", 0, 0),
                Conflict("/ingest/batch"),
                FinishedHello(1),
            ],
        );
        assert!(
            source
                .post("/ingest/batch", b"x", "multipart/mixed", 1, None)
                .unwrap_err()
                .contains("same incarnation")
        );
    }
}
