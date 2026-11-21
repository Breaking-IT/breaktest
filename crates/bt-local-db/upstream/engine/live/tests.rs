use super::*;
fn wire(rows: &[(u8, i64, u32, Option<i32>, Option<bool>)]) -> Vec<u8> {
    let mut b = b"BTL1".to_vec();
    b.extend(u32b(rows.len()));
    for &(kind, t, name, value, ok) in rows {
        b.push(kind);
        b.extend(t.to_be_bytes());
        b.extend(name.to_be_bytes());
        b.push(value.is_some() as u8);
        b.extend(value.unwrap_or(0).to_be_bytes());
        b.push(ok.map_or(2, |v| v as u8));
    }
    let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), 1).unwrap();
    encoder.window_log(18).unwrap();
    encoder.write_all(&b).unwrap();
    encoder.finish().unwrap()
}
fn setup() -> (PathBuf, State) {
    let p = std::env::temp_dir().join(format!("bt-live-{}", now_inc()));
    fs::create_dir(&p).unwrap();
    let mut s = State::empty(
        &p,
        json!({
"epochs":[1,
1],
"grace_ms":10000,
"recovery_contract":"receipt-ledger-v1"}),
    )
    .unwrap();
    s.checkpoint().unwrap();
    (p, s)
}
fn mark(s: &mut State, i: usize, t: i64) -> Result<Value> {
    s.control(
        "/watermark",
        json!({
"incarnation":s.inc,
"source":i,
"epoch":1,
"through":s.sources[i].seq,
"before_us":t}),
    )
}
#[test]
fn provisional_updates_once_and_finalizes_without_raw_rescan() {
    let (p, mut s) = setup();
    let q = json!({
"start_second":0,
"end_second":1,
"include_provisional":true});
    assert_eq!(s.chart(&q).unwrap()["buckets"][0]["status"], "pending");
    let a = wire(&[(0, 1, 7, Some(10), Some(true))]);
    s.accept(0, 1, 1, &a).unwrap();
    s.accept(0, 1, 1, &a).unwrap();
    let x = s.chart(&q).unwrap();
    assert_eq!(x["rows"][0], json!([0, 7, 1, 0, 10, 1]));
    assert_eq!(x["raw_rows"], 0);
    assert_eq!(x["buckets"][0]["status"], "provisional");
    mark(&mut s, 0, 1000000).unwrap();
    assert_eq!(
        s.chart(&q).unwrap()["buckets"][0]["missing_sources"],
        json!([1])
    );
    s.accept(1, 1, 1, &wire(&[(0, 2, 7, None, Some(false))]))
        .unwrap();
    let before = s.chart(&q).unwrap();
    assert_eq!(before["rows"][0], json!([0, 7, 2, 1, 10, 1]));
    s.checkpoint().unwrap();
    let mut recovered = State::restore(&p, s.config.clone()).unwrap();
    assert_eq!(recovered.chart(&q).unwrap()["rows"], before["rows"]);
    for source in &mut recovered.sources {
        source.reconciled = true;
    }
    mark(&mut recovered, 1, 1000000).unwrap();
    let after = recovered.chart(&q).unwrap();
    assert_eq!(after["rows"], before["rows"]);
    assert_eq!(after["buckets"][0]["status"], "final");
    assert!(recovered.open_groups.is_empty());
    fs::remove_dir_all(p).unwrap();
}
#[test]
fn provisional_grace_correction_keeps_coverage_explicit() {
    let (p, mut s) = setup();
    let q = json!({
"start_second":0,
"end_second":1,
"include_provisional":true});
    s.accept(0, 1, 1, &wire(&[(0, 1, 7, Some(1), Some(true))]))
        .unwrap();
    mark(&mut s, 0, 1000000).unwrap();
    s.close(0, vec![1]).unwrap();
    assert_eq!(s.chart(&q).unwrap()["buckets"][0]["status"], "incomplete");
    s.accept(1, 1, 1, &wire(&[(0, 2, 7, Some(2), Some(true))]))
        .unwrap();
    assert_eq!(s.chart(&q).unwrap()["rows"][0], json!([0, 7, 2, 0, 3, 2]));
    mark(&mut s, 1, 1000000).unwrap();
    assert_eq!(s.chart(&q).unwrap()["buckets"][0]["status"], "final");
    s.unknown = true;
    assert_eq!(s.chart(&q).unwrap()["buckets"][0]["status"], "incomplete");
    fs::remove_dir_all(p).unwrap();
}
#[test]
fn chart_cache_tracks_corrections_and_evicts_old_seconds() {
    let (p, mut s) = setup();
    s.accept(0, 1, 1, &wire(&[(0, 0, 7, Some(10), Some(true))]))
        .unwrap();
    s.close(0, vec![1]).unwrap();
    s.accept(1, 1, 1, &wire(&[(0, 1, 7, Some(20), Some(false))]))
        .unwrap();
    let v = json!({
"start_second":0,
"end_second":1});
    let cached = s.chart(&v).unwrap();
    assert_eq!(cached["rows"][0], json!([0, 7, 2, 1, 30, 2]));
    s.chart_cache.clear();
    s.evict();
    assert_eq!(s.chart(&v).unwrap()["rows"], cached["rows"]);
    for sec in 1..70 {
        s.close(sec, vec![1]).unwrap();
    }
    assert!(s.chart_cache.len() <= 64);
    assert!(!s.chart_cache.contains_key(&0));
    assert_eq!(s.chart(&v).unwrap()["rows"], cached["rows"]);
    fs::remove_dir_all(p).unwrap();
}
#[test]
fn chart_watermark_and_raw_tail_match_without_double_counting() {
    let (p, mut s) = setup();
    for sec in 0..3 {
        s.accept(
            0,
            1,
            sec as u64 + 1,
            &wire(&[
                (0, sec * 1000000, 7, Some(10), Some(false)),
                (0, sec * 1000000 + 1, 7, None, None),
            ]),
        )
        .unwrap();
        mark(&mut s, 0, (sec + 1) * 1000000).unwrap();
        mark(&mut s, 1, (sec + 1) * 1000000).unwrap();
    }
    s.evict();
    let a = s
        .chart(&json!({
"start_second":0,
"end_second":3}))
        .unwrap();
    let b = s
        .chart(&json!({
"start_second":0,
"end_second":3,
"raw_tail_seconds":2}))
        .unwrap();
    assert_eq!(a["rows"], b["rows"]);
    assert_eq!(a["raw_rows"], 0);
    assert_eq!(b["raw_rows"], 4);
    assert_eq!(a["rows"][0], json!([0, 7, 2, 1, 10, 1]));
    assert!(
        s.chart(&json!({
"start_second":0,
"end_second":4}))
            .is_err()
    );
    fs::remove_dir_all(p).unwrap();
}
#[test]
fn sequence_barriers_and_complete_second_once() {
    let (p, mut s) = setup();
    let b = wire(&[
        (0, 999999, 7, Some(10), Some(true)),
        (1, 1000000, 7, None, None),
    ]);
    s.accept(0, 1, 1, &b).unwrap();
    assert!(
        s.accept(0, 1, 1, &b).unwrap()["duplicate"]
            .as_bool()
            .unwrap()
    );
    assert!(s.accept(0, 1, 1, &wire(&[(0, 0, 7, None, None)])).is_err());
    assert!(
        s.control(
            "/watermark",
            json!({
"incarnation":s.inc,
"source":0,
"epoch":1,
"through":2,
"before_us":1000000})
        )
        .is_err()
    );
    mark(&mut s, 0, 1000000).unwrap();
    assert_eq!(s.frontier, 0);
    mark(&mut s, 1, 1000000).unwrap();
    assert_eq!(s.frontier, 1);
    assert_eq!(s.normal_closures, 1);
    assert_eq!(s.closed[&0].groups[&7].count, 1);
    mark(&mut s, 1, 1000000).unwrap();
    assert_eq!(s.normal_closures, 1);
    assert!(s.accept(0, 1, 2, &wire(&[(0, 0, 7, None, None)])).is_err());
    fs::remove_dir_all(p).unwrap();
}
#[test]
fn whole_batch_checkpoint_restores_open_rows_and_finalized_state() {
    let (p, mut s) = setup();
    let b = wire(&[
        (0, 0, 1, Some(-3), Some(false)),
        (0, 1000000, 1, None, None),
    ]);
    s.accept(0, 1, 1, &b).unwrap();
    mark(&mut s, 0, 1000000).unwrap();
    mark(&mut s, 1, 1000000).unwrap();
    s.checkpoint().unwrap();
    let original = s.closed[&0].file.clone().unwrap();
    let digest = hash(&p.join(&original)).unwrap();
    s.accept(0, 1, 2, &wire(&[(0, 1000001, 1, Some(88), Some(true))]))
        .unwrap();
    let old = s.inc.clone();
    let mut recovered = State::restore(&p, s.config.clone()).unwrap();
    assert_ne!(recovered.inc, old);
    assert_eq!(recovered.pending[&1], 1);
    assert_eq!(recovered.sources[0].seq, 1);
    assert_eq!(hash(&p.join(original)).unwrap(), digest);
    for i in 0..2 {
        recovered
            .control(
                "/reconcile",
                json!({
"incarnation":recovered.inc,
"source":i,
"epoch":1,
"accepted_through":recovered.sources[i].seq,
"lost":[]}),
            )
            .unwrap();
    }
    assert!(
        recovered.accept(0, 1, 1, &b).unwrap()["duplicate"]
            .as_bool()
            .unwrap()
    );
    mark(&mut recovered, 0, 2000000).unwrap();
    mark(&mut recovered, 1, 2000000).unwrap();
    assert_eq!(recovered.closed[&1].groups[&1].count, 1);
    assert_eq!(recovered.closed[&1].groups[&1].n[0], 0);
    fs::remove_dir_all(p).unwrap();
}
#[test]
fn grace_revision_is_immutable_and_never_double_counts() {
    let (p, mut s) = setup();
    s.config["grace_ms"] = json!(0);
    s.accept(0, 1, 1, &wire(&[(0, 0, 0, Some(1), Some(true))]))
        .unwrap();
    mark(&mut s, 0, 1000000).unwrap();
    assert_eq!(s.closed[&0].missing, vec![1]);
    let old = s.closed[&0].file.clone().unwrap();
    let before = hash(&p.join(&old)).unwrap();
    let late = wire(&[(0, 0, 0, Some(9), Some(false))]);
    s.accept(1, 1, 1, &late).unwrap();
    s.accept(1, 1, 1, &late).unwrap();
    assert_eq!(s.closed[&0].groups[&0].count, 2);
    assert_eq!(s.corrections, 1);
    assert_eq!(hash(&p.join(old)).unwrap(), before);
    assert_ne!(s.closed[&0].revision, 0);
    mark(&mut s, 1, 1000000).unwrap();
    assert!(s.closed[&0].missing.is_empty());
    fs::remove_dir_all(p).unwrap();
}
#[test]
fn sources_far_ahead_are_not_rejected_by_a_fixed_time_limit() {
    let (p, mut s) = setup();
    s.accept(0, 1, 1, &wire(&[(0, 640_000_000, 1, Some(1), Some(true))])).unwrap();
    assert_eq!(s.sources[0].seq,1);
    fs::remove_dir_all(p).unwrap();
}
#[test]
fn exposure_is_accounted_until_checkpoint_but_never_rejects_valid_data() {
    let (p, mut s) = setup();
    s.config["exposure_bytes"] = json!(512);
    let b = wire(&[(0, 0, 1, Some(1), Some(true))]);
    s.accept(0, 1, 1, &b).unwrap();
    mark(&mut s, 0, 1000000).unwrap();
    mark(&mut s, 1, 1000000).unwrap();
    assert_eq!(s.exposure, 512);
    s.accept(0, 1, 2, &wire(&[(0, 1000000, 1, None, None)])).unwrap();
    assert_eq!(s.exposure,1024);
    s.checkpoint().unwrap();
    assert_eq!(s.exposure, 0);
    fs::remove_dir_all(p).unwrap();
}
#[test]
fn empty_unknown_run_cannot_seal_as_complete() {
    let (p, mut s) = setup();
    s.unknown = true;
    assert!(
        s.control(
            "/seal",
            json!({
"incarnation":s.inc,
"before_us":0})
        )
        .is_err()
    );
    let result = s
        .control(
            "/seal",
            json!({
"incarnation":s.inc,
"before_us":0,
"allow_incomplete":true}),
        )
        .unwrap();
    assert_eq!(result["run_complete"], false);
    fs::remove_dir_all(p).unwrap();
}
#[test]
fn oversized_and_truncated_wire_never_decode() {
    assert!(decode(&vec![0; WIRE + 1], 0, 1).is_err());
    assert!(
        decode(
            &zstd::encode_all(&vec![0; DECODED + 1][..], 1).unwrap(),
            0,
            1
        )
        .is_err()
    );
    let mut b = wire(&[(0, 0, 1, None, None)]);
    b.truncate(b.len() / 2);
    assert!(decode(&b, 0, 1).is_err());
}

#[test]
fn checkpoint_gap_resume_needs_no_source_ledger_or_reconciliation() {
    let root = std::env::temp_dir().join(format!("bt-gap-{}", now_inc()));
    fs::create_dir(&root).unwrap();
    let config = json!({
"epochs":[1,
1],
"grace_ms":0});
    let mut first = State::empty(&root, config.clone()).unwrap();
    first
        .accept(0, 1, 1, &wire(&[(0, 0, 7, Some(10), Some(true))]))
        .unwrap();
    mark(&mut first, 0, 1_000_000).unwrap();
    mark(&mut first, 1, 1_000_000).unwrap();
    first.checkpoint().unwrap();
    first
        .accept(0, 1, 2, &wire(&[(0, 1_000_000, 7, Some(99), Some(true))]))
        .unwrap();
    let mut resumed = State::restore(&root, config.clone()).unwrap();
    assert!(resumed.sources.iter().all(|s| s.reconciled));
    assert_eq!(
        resumed.snapshot()["generator_receipt_ledger_required"],
        false
    );
    assert!(!resumed.loss(0));
    assert!(resumed.loss(1));
    // Rebase only the unacknowledged batch; acknowledged lost value 99 is not replayed.
    resumed
        .accept(0, 1, 2, &wire(&[(0, 2_000_000, 7, Some(20), Some(true))]))
        .unwrap();
    mark(&mut resumed, 0, 3_000_000).unwrap();
    resumed.advance().unwrap();
    assert_eq!(resumed.frontier, 3); // the absent source does not block progress
    mark(&mut resumed, 1, 3_000_000).unwrap();
    assert!(resumed.loss(1));
    assert!(resumed.loss(2));
    assert!(resumed.loss(3)); // no ledger means the lost tail has no proven upper bound
    let q = json!({
"start_second":0,
"end_second":3});
    let chart = resumed.chart(&q).unwrap();
    assert_eq!(
        chart["rows"],
        json!([[0, 7, 1, 0, 10, 1], [2, 7, 1, 0, 20, 1]])
    );
    resumed.checkpoint().unwrap();
    let again = State::restore(&root, config).unwrap();
    assert!(again.loss(1));
    assert_eq!(again.chart(&q).unwrap()["rows"], chart["rows"]);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn reconnect_clock_bounds_only_its_source_gap() {
    let p = std::env::temp_dir().join(format!("bt-clock-{}", now_inc()));
    fs::create_dir(&p).unwrap();
    let config = json!({"epochs":[1,1],"grace_ms":0});
    let mut s = State::empty(&p, config.clone()).unwrap();
    s.accept(0, 1, 1, &wire(&[(0, 0, 7, Some(10), Some(true))]))
        .unwrap();
    mark(&mut s, 0, 1_000_000).unwrap();
    mark(&mut s, 1, 1_000_000).unwrap();
    s.checkpoint().unwrap();
    drop(s);
    let mut s = State::restore(&p, config).unwrap();
    for source in 0..2 {
        assert!(s.control("/hello",json!({"incarnation":s.inc,"source":source,"epoch":1,"source_clock_us":999_999,"clock_contract":"sample-end-monotonic-v1"})).is_err());
        s.control("/hello",json!({"incarnation":s.inc,"source":source,"epoch":1,"source_clock_us":2_999_999,"clock_contract":"sample-end-monotonic-v1"})).unwrap();
        if source == 0 {
            assert!(s.loss(3));
        } // other source still unbounded
    }
    assert!(!s.loss(0));
    assert!(s.loss(1));
    assert!(s.loss(2));
    assert!(!s.loss(3));
    s.accept(0, 1, 2, &wire(&[(0, 3_000_000, 7, Some(30), Some(true))]))
        .unwrap();
    mark(&mut s, 0, 4_000_000).unwrap();
    mark(&mut s, 1, 4_000_000).unwrap();
    let q = s.chart(&json!({"start_second":0,"end_second":4})).unwrap();
    assert_eq!(q["buckets"][3]["status"], "final");
    assert_eq!(q["buckets"][1]["status"], "incomplete");
    assert!(
        s.control("/seal", json!({"incarnation":s.inc,"before_us":4_000_000}))
            .is_err()
    );
    s.control(
        "/seal",
        json!({"incarnation":s.inc,"before_us":4_000_000,"allow_incomplete":true}),
    )
    .unwrap();
    assert_eq!(s.snapshot()["run_complete"], false);
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn unified_blocks_immediate_watermarks_split_batches_recovery_and_copied_reader() {
    for block in storage::live::BLOCK_SECONDS {
        let next = block.max(10);
        let end_us = (next + 1) * 1_000_000;
        let p = std::env::temp_dir().join(format!("bt-block-{}", now_inc()));
        fs::create_dir(&p).unwrap();
        let cfg = json!({"epochs":[1],"block_seconds":block});
        let mut s = State::empty(&p, cfg.clone()).unwrap();
        // A whole accepted batch crosses a physical-block boundary, with an open second at checkpoint.
        s.accept(
            0,
            1,
            1,
            &wire(&[
                (0, 0, 7, Some(10), Some(true)),
                (0, next * 1_000_000, 7, Some(30), Some(false)),
            ]),
        )
        .unwrap();
        mark(&mut s, 0, 1_000_000).unwrap();
        let q = json!({"start_second":0,"end_second":1});
        let live = s.chart(&q).unwrap();
        assert_eq!(live["rows"], json!([[0, 7, 1, 0, 10, 1]]));
        assert_eq!(live["buckets"][0]["status"], "final");
        assert_eq!(live["raw_rows"], 0);
        if block > 1 {
            assert!(
                s.engine.as_ref().unwrap().files.blocks.is_empty(),
                "visibility must not wait for physical block"
            );
        }
        s.checkpoint().unwrap();
        drop(s);
        let mut s = State::restore(&p, cfg).unwrap();
        assert_eq!(s.checkpoint_seq, vec![1]);
        s.control("/hello",json!({"incarnation":s.inc,"source":0,"epoch":1,"source_clock_us":end_us,"clock_contract":"sample-end-monotonic-v1"})).unwrap();
        mark(&mut s, 0, end_us).unwrap();
        assert_eq!(
            s.chart(&json!({"start_second":next,"end_second":next+1}))
                .unwrap()["rows"],
            json!([[next, 7, 1, 1, 30, 1]])
        );
        s.control(
            "/seal",
            json!({"incarnation":s.inc,"before_us":end_us,"allow_incomplete":true}),
        )
        .unwrap();
        drop(s);
        let copy = p.with_extension("copy");
        fs::create_dir(&copy).unwrap();
        for e in fs::read_dir(&p).unwrap() {
            let e = e.unwrap();
            if e.file_type().unwrap().is_file() {
                fs::copy(e.path(), copy.join(e.file_name())).unwrap();
            }
        }
        fs::remove_dir_all(&p).unwrap();
        let reader = indexed::Reader::open(&copy);
        let answer = reader.query(
            &json!({"start_us":0,"end_us":end_us,"granularity_seconds":1,"by_sampler":true}),
        );
        assert_eq!(answer["rows"].as_array().unwrap().len(), 2);
        assert_eq!(answer["rows"][0]["count"], 1);
        assert_eq!(answer["rows"][1]["sums"][0], 30);
        fs::remove_dir_all(copy).unwrap();
    }
}

#[test]
fn unified_multi_hour_metadata_stays_bounded() {
    let p = std::env::temp_dir().join(format!("bt-hours-{}", now_inc()));
    fs::create_dir(&p).unwrap();
    let mut s = State::empty(&p, json!({"epochs":[1],"block_seconds":10})).unwrap();
    for sec in 0..7200 {
        s.accept(
            0,
            1,
            sec as u64 + 1,
            &wire(&[(0, sec * 1_000_000, 7, Some(10), Some(true))]),
        )
        .unwrap();
        s.sources[0].watermark = (sec + 1) * 1_000_000;
        s.advance().unwrap();
        if (sec + 1) % 10 == 0 {
            s.checkpoint().unwrap();
            assert!(s.engine.as_ref().unwrap().files.blocks.is_empty());
        }
        assert!(s.closed.len() <= 64);
        assert!(s.receipts.len() <= 42);
        assert!(s.raw.is_empty());
    }
    assert_eq!(s.frontier, 7200);
    let data_files=fs::read_dir(&p).unwrap().flatten().filter(|e|e.path().extension().is_some_and(|x|x=="breaktest-db")).count();
    assert_eq!(data_files,1,"two hours of low-volume data share a segment across 720 checkpoints");
    let old = s.chart(&json!({"start_second":0,"end_second":1})).unwrap();
    assert_eq!(old["rows"], json!([[0, 7, 1, 0, 10, 1]]));
    let first = fs::metadata(p.join("delta-000000000010.json.zstd"))
        .unwrap()
        .len();
    let last = fs::metadata(p.join("delta-000000000719.json.zstd"))
        .unwrap()
        .len();
    assert!(
        last < first * 2,
        "checkpoint metadata must not grow with run duration"
    );
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn unified_late_correction_is_additive_and_copied_reader_matches() {
    let p = std::env::temp_dir().join(format!("bt-correction-{}", now_inc()));
    fs::create_dir(&p).unwrap();
    let mut s = State::empty(&p, json!({"epochs":[1,1],"block_seconds":5,"grace_ms":0})).unwrap();
    s.accept(0, 1, 1, &wire(&[(0, 0, 7, Some(10), Some(true))]))
        .unwrap();
    mark(&mut s, 0, 1_000_000).unwrap();
    s.checkpoint().unwrap();
    s.accept(1, 1, 1, &wire(&[(0, 1, 7, Some(20), Some(false))]))
        .unwrap();
    mark(&mut s, 1, 1_000_000).unwrap();
    assert_eq!(
        s.chart(&json!({"start_second":0,"end_second":1})).unwrap()["rows"],
        json!([[0, 7, 2, 1, 30, 2]])
    );
    s.checkpoint().unwrap();
    let groups = s.engine.as_ref().unwrap().groups(0);
    assert_eq!(groups[&7].count, 2);
    assert_eq!(groups[&7].errors, 1);
    let r = indexed::Reader::open(&p)
        .query(&json!({"start_us":0,"end_us":1_000_000,"granularity_seconds":1,"by_sampler":true}));
    assert_eq!(r["rows"][0]["count"], 2);
    assert_eq!(r["rows"][0]["sums"][0], 30);
    fs::remove_dir_all(p).unwrap();
}

pub(super) fn full_batch(run: &str, time: i64) -> Vec<u8> {
    full_batch_with(run, time, &["requests_raw","requests_error","transactions","virtual_users","runtime_metrics"])
}
fn full_batch_with(run: &str, time: i64, tables: &[&str]) -> Vec<u8> {
    let schema: Value = serde_json::from_str(include_str!("wire-schema.json")).unwrap();
    let mut wire = vec![];
    for &table in tables {
        wire.extend(
            format!("--test-boundary\r\nX-Table: public.{table}\r\nX-Format: binary\r\n\r\n")
                .as_bytes(),
        );
        wire.extend(b"PGCOPY\n\xff\r\n\0\0\0\0\0\0\0\0\0");
        let columns = cols(&schema, table);
        wire.extend((columns.len() as i16).to_be_bytes());
        for (name, kind) in columns {
            let value = match name.as_str() {
                "time" => time.to_be_bytes().to_vec(),
                "run_id" => run.as_bytes().to_vec(),
                _ => match kind.as_str() {
                    "integer" => 17i32.to_be_bytes().to_vec(),
                    "bigint" => 19i64.to_be_bytes().to_vec(),
                    "timestamp with time zone" => time.to_be_bytes().to_vec(),
                    "boolean" => vec![1],
                    "uuid" => vec![42; 16],
                    "double precision" => 2.5f64.to_be_bytes().to_vec(),
                    _ => name.as_bytes().to_vec(),
                },
            };
            wire.extend((value.len() as i32).to_be_bytes());
            wire.extend(value);
        }
        wire.extend((-1i16).to_be_bytes());
        wire.extend(b"\r\n");
    }
    wire.extend(b"--test-boundary--\r\n");
    let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), 1).unwrap();
    encoder.window_log(18).unwrap();
    encoder.write_all(&wire).unwrap();
    encoder.finish().unwrap()
}
#[test]
fn full_schema_batch_is_atomic_idempotent_and_recovers_all_streams() {
    let p = std::env::temp_dir().join(format!("bt-full-{}", now_inc()));
    fs::create_dir(&p).unwrap();
    let origin = 800_000_000_000_000i64;
    let config = json!({"epochs":[1],"run_id":"full-test","origin_us":origin,"block_seconds":10});
    let mut s = State::empty(&p, config.clone()).unwrap();
    s.checkpoint().unwrap();
    let body = full_batch("full-test", origin + 123);
    s.accept_full(0, 1, 1, "test-boundary", &body).unwrap();
    let query = json!({"table":"requests_aggregated_1s","start_us":origin,"end_us":origin+1_000_000,"histograms":true});
    let before = s.read(&query).unwrap()["rows"].clone();
    assert_eq!(before[0][3], 1);
    assert_eq!(before[0][6], json!([17, 17, 17, 17, 17]));
    s.exposure = 4 * 1024 * 1024;
    assert_eq!(
        s.accept_full(0, 1, 1, "test-boundary", &body).unwrap()["duplicate"],
        true
    );
    s.exposure = 0;
    assert!(
        s.accept_full(
            0,
            1,
            2,
            "test-boundary",
            &full_batch("other-run", origin + 123)
        )
        .is_err()
    );
    assert_eq!(s.sources[0].seq, 1);
    s.checkpoint().unwrap();
    drop(s);
    let restored = State::restore(&p, config).unwrap();
    assert_eq!(restored.read(&query).unwrap()["rows"], before);
    let mut reduction=json!({"table":"requests_reduced","start_us":origin,"end_us":origin+1_000_000,"bucket_us":500000});
    let reduced=restored.read(&reduction).unwrap();
    assert_eq!(reduced["rows"][0][3],1);
    assert_eq!(reduced["rows"][0][6],json!([17,17,17,17,17]));
    reduction["metrics_bucket_us"]=json!(500000);
    let metrics=restored.read(&reduction).unwrap();
    assert_eq!(metrics["rows"][0][1],1);
    assert_eq!(metrics["rows"][0][2].as_str().unwrap().parse::<f64>().unwrap(),17.0);
    reduction["filters"]=json!({"location":["not-this-location"]});
    assert!(restored.read(&reduction).unwrap()["rows"].as_array().unwrap().is_empty());
    let mut collapsed=query.clone();collapsed["collapse_time"]=json!(true);collapsed["final_statistics"]=json!(true);
    let totals=restored.read(&collapsed).unwrap();
    assert_eq!(totals["rows"][0][2],1);
    assert_eq!(totals["rows"][0][6],17.0);

    for table in [
        "requests_error",
        "transactions",
        "virtual_users",
        "runtime_metrics",
    ] {
        let q = json!({"table":table,"start_us":origin,"end_us":origin+1_000_000});
        assert_eq!(
            restored.read(&q).unwrap()["rows"].as_array().unwrap().len(),
            1,
            "{table}"
        );
    }
    assert!(!restored.gaps.is_empty());
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn closing_empty_seconds_never_reads_historical_blocks() {
    let root = std::env::temp_dir().join(format!("bt-empty-seconds-{}", now_inc()));
    fs::create_dir(&root).unwrap();
    let mut state = State::empty(&root, json!({"epochs":[1],"run_id":"empty","block_seconds":10})).unwrap();
    // A matching block whose payload is unavailable makes an accidental lookup observable.
    state.engine.as_mut().unwrap().files.blocks.push(json!({
        "stream": "aggregate_state", "min_time": 0, "max_time": 4_000_000,
        "file": "unavailable.breaktest-db", "offset": 0, "length": 1
    }));
    mark(&mut state, 0, 5_000_000).unwrap();
    assert_eq!(state.frontier, 5);
    assert_eq!(state.chart_cache.len(), 5);
    assert!(state.chart_cache.values().all(BTreeMap::is_empty));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn late_data_in_an_empty_second_survives_recovery() {
    let root = std::env::temp_dir().join(format!("bt-empty-correction-{}", now_inc()));
    fs::create_dir(&root).unwrap();
    let config = json!({"epochs":[1], "block_seconds":10});
    let mut state = State::empty(&root, config.clone()).unwrap();
    state.close(0, vec![0]).unwrap();
    state.close(1, vec![0]).unwrap();
    state.accept(0, 1, 1, &wire(&[(0, 1, 7, Some(20), Some(true))])).unwrap();
    state.checkpoint().unwrap();
    drop(state);

    let recovered = State::restore(&root, config).unwrap();
    assert!(recovered.closed[&1].file.is_none());
    assert_eq!(recovered.groups(&recovered.closed[&0])[&7].count, 1);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn typed_recent_cache_matches_disk_and_does_not_resurrect_evicted_holes() {
    let p = std::env::temp_dir().join(format!("bt-typed-cache-{}", now_inc()));
    fs::create_dir(&p).unwrap();
    let mut s = State::empty(
        &p,
        json!({"epochs":[1],"run_id":"cache","block_seconds":10}),
    )
    .unwrap();
    s.checkpoint().unwrap();
    for second in 0..70 {
        s.accept_full(
            0,
            1,
            second as u64 + 1,
            "test-boundary",
            &full_batch("cache", second * 1_000_000 + 100),
        )
        .unwrap();
        mark(&mut s, 0, (second + 1) * 1_000_000).unwrap();
    }
    s.checkpoint().unwrap();
    let q = json!({"table":"requests_aggregated_1s","start_us":60_000_000,"end_us":70_000_000});
    let cached = s.read(&q).unwrap()["rows"].clone();
    assert_eq!(cached.as_array().unwrap().len(), 10);
    let before = s.chart_cache.first_key_value().unwrap().0.to_owned();
    s.cache_chart(0);
    assert_eq!(*s.chart_cache.first_key_value().unwrap().0, before);
    s.chart_cache.clear();
    assert_eq!(s.read(&q).unwrap()["rows"], cached);
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn request_reductions_exclude_negative_connect_times_and_preserve_zero() {
    let root=std::env::temp_dir().join(format!("bt-reduced-null-{}",now_inc()));
    fs::create_dir(&root).unwrap();
    let mut s=State::empty(&root,json!({"epochs":[1],"run_id":"null-test","origin_us":0,"block_seconds":1})).unwrap();
    let engine=s.engine.as_mut().unwrap();
    let label=vec![Some(b"sampler".to_vec()),Some(b"transaction".to_vec())];
    let id=engine.label(label.clone()).unwrap();
    for (i,connect) in [Some(-1),Some(0),Some(10),None].iter().enumerate() {
        engine.raw_full(id,0,&vec![i64cell(100+i as i64),Some(b"null-test".to_vec()),Some(b"east".to_vec()),label[1].clone(),label[0].clone(),Some(vec![1]),i32cell(1),i32cell(2),Some(b"200".to_vec()),connect.and_then(i32cell),i32cell(3),i32cell(4)]);
    }
    let query=json!({"table":"requests_reduced","start_us":0,"end_us":1000000,"bucket_us":500000});
    let before=s.read(&query).unwrap();
    assert_eq!(before["rows"][0][6][2],10);
    assert_eq!(before["rows"][0][7][2],2);
    s.engine.as_mut().unwrap().checkpoint(json!({}));
    assert_eq!(s.read(&query).unwrap(),before);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn sealed_summary_is_portable_checked_and_old_bundles_fall_back() {
    let p=std::env::temp_dir().join(format!("bt-seal-summary-{}",now_inc()));fs::create_dir(&p).unwrap();
    let origin=800_000_000_000_000i64;
    let cfg=json!({"epochs":[1],"run_id":"summary-test","origin_us":origin,"block_seconds":1});
    let mut s=State::empty(&p,cfg.clone()).unwrap();
    s.accept_full(0,1,1,"test-boundary",&full_batch("summary-test",origin+123)).unwrap();
    mark(&mut s,0,origin+1_000_000).unwrap();
    s.control("/seal",json!({"incarnation":s.inc,"before_us":origin+1_000_000,"allow_incomplete":true,"compact":true})).unwrap();
    let q=json!({"table":"requests_aggregated_1s","start_us":origin,"end_us":origin+1_000_000,"histograms":true,"collapse_time":true,"final_statistics":true});
    let before=s.read(&q).unwrap();
    let txq=json!({"table":"transactions_run_aggregated","start_us":origin,"end_us":origin+1_000_000,"final_statistics":true});
    let tx_before=s.read(&txq).unwrap();
    assert!(!tx_before["rows"].as_array().unwrap().is_empty());
    let metrics=json!({"table":"requests_aggregated_1s","start_us":origin,"end_us":origin+1_000_000,"metrics_bucket_us":2_000_000,"correct_connect":true});
    let metric_before=s.read(&metrics).unwrap();
    let peaks_q=json!({"table":"run_peaks"});
    let peaks_before=s.read(&peaks_q).unwrap();
    // aggregate_state stores whole seconds; the request at origin+123 is second origin.
    assert_eq!(peaks_before["requests_bounds"],json!([origin,origin]));
    assert_eq!(peaks_before["requests"]["rows"].as_array().unwrap().len(),1);
    let window=json!({"table":"window_statistics","source":"requests","start_us":origin,"end_us":origin+1_000_000});
    let window_before=s.read(&window).unwrap();
    assert_eq!(window_before["rows"][0][2],1);
    assert_eq!(s.read(&json!({"table":"window_statistics","source":"requests","start_us":origin+124,"end_us":origin+1_000_000})).unwrap()["rows"],json!([]));
    fs::write(p.join("summary-v1.json.zstd.tmp"),b"interrupted publication").unwrap();
    assert_eq!(s.read(&json!({"table":"summary_bounds"})).unwrap(),json!({}));
    sealed_summary::publish(&s).unwrap();
    assert_eq!(s.read(&json!({"table":"summary_bounds"})).unwrap(),json!({"min_us":origin+123,"max_us":origin+123,"total_requests":1,"total_errors":0}));
    assert_eq!(s.read(&q).unwrap(),before);
    assert_eq!(s.read(&txq).unwrap(),tx_before);
    assert_eq!(s.read(&metrics).unwrap(),metric_before);
    assert_eq!(s.read(&peaks_q).unwrap(),peaks_before);
    let saved:Value=serde_json::from_slice(&zstd::decode_all(fs::read(p.join(sealed_summary::NAME)).unwrap().as_slice()).unwrap()).unwrap();
    assert_eq!(saved["run_peaks"],peaks_before);
    assert_eq!(s.read(&window).unwrap(),window_before);
    // Simulate failure after summary rename but before marker publication.
    let hash_before=hash(&p.join(sealed_summary::NAME)).unwrap();
    s=State::restore(&p,cfg.clone()).unwrap();
    bundle::publish(&s).unwrap();bundle::publish(&s).unwrap();
    assert_eq!(hash(&p.join(sealed_summary::NAME)).unwrap(),hash_before);
    let copy=p.with_extension("copied");fs::create_dir(&copy).unwrap();
    for f in fs::read_dir(&p).unwrap() {let f=f.unwrap();if f.file_type().unwrap().is_file() {fs::copy(f.path(),copy.join(f.file_name())).unwrap();}}
    bundle::inspect(&copy,"summary-test").unwrap();
    let restored=State::restore_mode(&copy,cfg,false).unwrap();
    assert_eq!(restored.read(&q).unwrap(),before);
    assert_eq!(restored.read(&txq).unwrap(),tx_before);
    fs::remove_file(copy.join(sealed_summary::NAME)).unwrap();
    assert!(bundle::inspect(&copy,"summary-test").is_err());
    assert_eq!(restored.read(&txq).unwrap(),tx_before);
    assert_eq!(restored.read(&q).unwrap(),before); // legacy bundle read-time path
    assert_eq!(restored.read(&peaks_q).unwrap(),peaks_before); // calculated, never rewritten
    let compact=json!({"table":"requests_aggregated_1s","start_us":origin,"end_us":origin+1_000_000,"sampler_bucket_us":1000000,"compact_series":true});
    let response=restored.read(&compact).unwrap();
    assert_eq!(response["encoding"],"series-columns-v1");
    assert_eq!(response["data"][2][0],1);
    assert_eq!(response["series"]["0"][0],"sampler_name");
    fs::remove_dir_all(p).unwrap();fs::remove_dir_all(copy).unwrap();
}


#[test]
fn chart_aggregates_watermark_late_retry_restart_and_raw_edges() {
    for block in storage::live::BLOCK_SECONDS {
        let p=std::env::temp_dir().join(format!("bt-chart-{}-{block}",now_inc()));fs::create_dir(&p).unwrap();
        let cfg=json!({"epochs":[1,1],"run_id":"chart","origin_us":0,"block_seconds":block});
        let mut s=State::empty(&p,cfg.clone()).unwrap();s.checkpoint().unwrap();
        s.accept_full(0,1,1,"test-boundary",&full_batch("chart",123)).unwrap();
        let q=json!({"table":"request_locations","start_us":0,"end_us":1_000_000,"bucket_us":1_000_000});
        assert_eq!(s.read(&q).unwrap()["read_stats"]["raw_rows"],1);
        // A graceful closure with a missing producer; its subsequent batch adds a correction.
        s.close(0,vec![1]).unwrap();
        assert_eq!(s.read(&q).unwrap()["read_stats"]["raw_rows"],0);
        let body=full_batch("chart",456);s.accept_full(1,1,1,"test-boundary",&body).unwrap();
        assert_eq!(s.accept_full(1,1,1,"test-boundary",&body).unwrap()["duplicate"],true);
        s.accept_full(0,1,2,"test-boundary",&full_batch("chart",1_500_000)).unwrap();
        let check=|s:&State| {
            let exact=s.read(&json!({"table":"request_locations","start_us":0,"end_us":1_500_001,"bucket_us":100_000})).unwrap();
            assert_eq!(exact["rows"],json!([[0,"location",34,2],[1_500_000,"location",17,1]]));
            let zoom=s.read(&json!({"table":"request_locations","start_us":124,"end_us":1_500_000,"bucket_us":100_000})).unwrap();
            assert_eq!(zoom["rows"],json!([[0,"location",17,1]]));
            for table in ["request_locations","transaction_charts"] {
                for (start,end,width) in [(0,1_000_000,1_000_000),(123,1_500_001,1_000_000),(0,2_000_000,2_000_000),(0,2_000_000,100_000)] {
                    let mut q=json!({"table":table,"start_us":start,"end_us":end,"bucket_us":width});
                    let aggregate=s.read(&q).unwrap();q["force_raw"]=json!(true);
                    assert_eq!(aggregate["rows"],s.read(&q).unwrap()["rows"]);
                }
            }
            for mode in ["stats","response-times-per-sampler"] {
                for (start,end,width) in [(0,1_000_000,1_000_000),(123,1_500_001,1_000_000),(0,2_000_000,2_000_000),(0,2_000_000,100_000)] {
                    for locations in [json!([]),json!(["absent"])] {
                        let mut q=json!({"table":"transaction_analysis","mode":mode,"transaction":"transaction_name","locations":locations,"start_us":start,"end_us":end,"bucket_us":width});
                        let aggregate=s.read(&q).unwrap();q["force_raw"]=json!(true);
                        assert_eq!(aggregate,s.read(&q).unwrap(),"{mode} {start} {end} {width}");
                    }
                }
            }
        };
        let sampler=|s:&State| {
            let q=json!({"table":"sampler_response","start_us":0,"end_us":2_000_000,"bucket_us":1_000_000,"domain":[[0,"first"],[1_000_000,"second"]]});
            let r=s.read(&q).unwrap();
            assert_eq!(r["successful_requests_by_sampler"][0]["samplers"]["sampler_name"],2.0);
            assert_eq!(r["successful_requests_by_sampler"][1]["samplers"]["sampler_name"],1.0);
            assert_eq!(r["response_times_by_sampler"][0]["samplers"]["sampler_name"],17);
            assert_eq!(r["response_times_by_request"][1]["requests"]["transaction_name::sampler_name"],17);
        };
        check(&s);sampler(&s);s.checkpoint().unwrap();s=State::restore(&p,cfg).unwrap();check(&s);sampler(&s);
        mark(&mut s,0,2_000_000).unwrap();mark(&mut s,1,2_000_000).unwrap();check(&s);
        let mut q=q;q["end_us"]=json!(2_000_000);assert_eq!(s.read(&q).unwrap()["read_stats"]["raw_rows"],0);
        s.control("/seal",json!({"incarnation":s.inc,"before_us":2_000_000,"allow_incomplete":true,"compact":true})).unwrap();
        bundle::publish(&s).unwrap();
        let copy=p.with_extension("copy");fs::create_dir(&copy).unwrap();
        for f in fs::read_dir(&p).unwrap() {let f=f.unwrap();if f.file_type().unwrap().is_file(){fs::copy(f.path(),copy.join(f.file_name())).unwrap();}}
        let restored=State::restore_mode(&copy,s.config.clone(),false).unwrap();check(&restored);sampler(&restored);
        fs::remove_dir_all(p).unwrap();fs::remove_dir_all(copy).unwrap();
    }
}

#[test]
fn aligned_checkpoint_keeps_each_second_visible_and_restores_whole_batches() {
    let p=std::env::temp_dir().join(format!("bt-aligned-{}",now_inc()));fs::create_dir(&p).unwrap();
    let config=json!({"epochs":[1],"run_id":"aligned","recovery_contract":"checkpoint-gap-v1","origin_us":0,"block_seconds":10,"aligned_checkpoints":true,"block_buffer_bytes":1048576});
    let mut s=State::empty(&p,config.clone()).unwrap();s.checkpoint().unwrap();let initial=s.generation;
    for second in 0..10 {
        s.accept_full(0,1,second as u64+1,"test-boundary",&full_batch("aligned",second*1_000_000+100)).unwrap();
        mark(&mut s,0,(second+1)*1_000_000).unwrap();
        let q=json!({"table":"requests_aggregated_1s","start_us":second*1_000_000,"end_us":(second+1)*1_000_000});
        assert!(!s.read(&q).unwrap()["rows"].as_array().unwrap().is_empty());
        assert_eq!(s.normal_closures,(second+1) as u64);
        assert_eq!(s.generation,initial+u64::from(second==9));
    }
    assert_eq!(s.checkpoint_seq,vec![10]);
    let before=s.verify_full();
    // An acknowledged eleventh second is visible but not durable yet. A crash
    // must retain precisely the checkpointed ten batches, with unknown coverage.
    s.accept_full(0,1,11,"test-boundary",&full_batch("aligned",10_000_100)).unwrap();
    mark(&mut s,0,11_000_000).unwrap();
    assert_eq!(s.checkpoint_seq,vec![10]);
    assert_ne!(s.verify_full(),before);
    drop(s);
    let restored=State::restore(&p,config).unwrap();
    assert_eq!(restored.verify_full(),before);
    assert_eq!(restored.checkpoint_seq,vec![10]);
    assert!(restored.gaps.iter().any(|g|g["kind"]=="restart_unknown_tail" && g["after_checkpoint_sequence"]==10 && g["min_second"]==10 && g["max_second"].is_null()));
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn clearing_streams_keeps_every_other_stream_and_all_statistics() {
    let p=std::env::temp_dir().join(format!("bt-clear-{}",now_inc()));fs::create_dir(&p).unwrap();
    let origin=800_000_000_000_000i64;
    let cfg=json!({"epochs":[1],"run_id":"clear-test","origin_us":origin,"block_seconds":1});
    let mut s=State::empty(&p,cfg.clone()).unwrap();
    let unsealed=p.with_extension("unsealed");
    assert!(optimize::clear(&p,&unsealed,"clear-test",&["requests_raw".into()]).unwrap_err().starts_with("409"));
    assert!(!unsealed.exists(),"a failed clear leaves no partial copy");
    for second in 0..3 {s.accept_full(0,1,second as u64+1,"test-boundary",&full_batch("clear-test",origin+second*1_000_000+123)).unwrap();}
    mark(&mut s,0,origin+3_000_000).unwrap();
    s.control("/seal",json!({"incarnation":s.inc,"before_us":origin+3_000_000,"allow_incomplete":true,"compact":true})).unwrap();
    bundle::publish(&s).unwrap();
    let stats=json!({"table":"requests_aggregated_1s","start_us":origin,"end_us":origin+3_000_000,"histograms":true,"collapse_time":true,"final_statistics":true});
    let tx=json!({"table":"transactions_run_aggregated","start_us":origin,"end_us":origin+3_000_000,"final_statistics":true});
    let before=(s.verify_full(),s.read(&stats).unwrap(),s.read(&tx).unwrap(),s.read(&json!({"table":"run_peaks"})).unwrap());
    assert!(before.0["requests_error"]["rows"].as_u64().unwrap()>0 && before.0["requests_raw"]["rows"].as_u64().unwrap()>0);
    assert!(optimize::clear(&p,&p.with_extension("bad"),"clear-test",&["transactions".into()]).unwrap_err().starts_with("400"));
    // The staged copy must fit with headroom, or nothing is written.
    let errors=vec!["requests_error".to_string()];
    let needed=optimize::retained_bytes(&p,"clear-test",&errors)+optimize::CLEAR_HEADROOM_BYTES;
    assert!(optimize::retained_bytes(&p,"clear-test",&errors)>optimize::retained_bytes(&p,"clear-test",&["requests_raw".into(),"requests_error".into()]));
    let full=p.with_extension("full-disk");
    assert!(optimize::clear_with_space(&p,&full,"clear-test",&errors,needed-1).unwrap_err().starts_with("507"));
    assert!(!full.exists(),"a refused clear writes nothing");
    for cleared in [vec!["requests_error"],vec!["requests_raw","requests_error"]] {
        let dest=p.with_extension(format!("cleared-{}",cleared.len()));
        let streams:Vec<String>=cleared.iter().map(|x|x.to_string()).collect();
        let marker=optimize::clear(&p,&dest,"clear-test",&streams).unwrap();
        assert_eq!(marker["sealed"],true);
        let after=State::restore_mode(&dest,storage::live::sealed_config(&dest),false).unwrap();
        let fingerprints=after.verify_full();
        let compressed_hashes=|root:&Path| {
            let man=storage::live::reader_manifest(root,serde_json::from_slice(&fs::read(root.join("manifest.json")).unwrap()).unwrap()).0;
            let mut hashes=BTreeMap::<String,Vec<String>>::new();
            for block in man["blocks"].as_array().unwrap() {
                hashes.entry(block["stream"].as_str().unwrap().into()).or_default().push(storage::live::range_hash(&root.join(block["file"].as_str().unwrap()),block["offset"].as_u64().unwrap(),block["offset"].as_u64().unwrap()+block["length"].as_u64().unwrap()));
            }
            hashes
        };
        let mut expected_encoded=compressed_hashes(&p);
        for stream in &cleared {expected_encoded.remove(*stream);}
        assert_eq!(compressed_hashes(&dest),expected_encoded,"clearing must preserve encoded blocks byte for byte");
        for (name,fingerprint) in before.0.as_object().unwrap() {
            if cleared.contains(&name.as_str()) {assert_eq!(fingerprints[name]["rows"],0,"{name}");}
            else {assert_eq!(&fingerprints[name],fingerprint,"{name}");}
        }
        // Statistics, transaction summaries and peaks never depend on the cleared streams.
        assert_eq!(after.read(&stats).unwrap(),before.1);
        assert_eq!(after.read(&tx).unwrap(),before.2);
        assert_eq!(after.read(&json!({"table":"run_peaks"})).unwrap(),before.3);
        let errors=after.read(&json!({"table":"requests_error","start_us":origin,"end_us":origin+3_000_000})).unwrap();
        assert_eq!(errors["rows"],json!([]));
        fs::remove_dir_all(dest).unwrap();
    }
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn clean_shutdown_resumes_without_a_gap_and_only_once() {
    let p=std::env::temp_dir().join(format!("bt-clean-restart-{}",now_inc()));fs::create_dir(&p).unwrap();
    let config=json!({"epochs":[1],"run_id":"clean","origin_us":0,"block_seconds":1});
    let mut s=State::empty(&p,config.clone()).unwrap();s.checkpoint().unwrap();
    for second in 0..3 {
        s.accept_full(0,1,second as u64+1,"test-boundary",&full_batch("clean",second*1_000_000+100)).unwrap();
        mark(&mut s,0,(second+1)*1_000_000).unwrap();
    }
    // The service's shutdown path: final checkpoint, then the marker.
    s.checkpoint().unwrap();s.mark_clean_shutdown().unwrap();
    let before=s.verify_full();drop(s);
    let restored=State::restore(&p,config.clone()).unwrap();
    assert_eq!(restored.verify_full(),before);
    assert_eq!(restored.checkpoint_seq,vec![3]);
    assert!(restored.gaps.is_empty(),"{:?}",restored.gaps);
    assert!(restored.sources.iter().all(|x|x.reconciled && !x.retired),"sources resume as after any restore");
    assert!(!p.join(CLEAN_SHUTDOWN).exists(),"marker is consumed by the first restore");
    drop(restored);
    // A crash after that restart is conservative again.
    let crashed=State::restore(&p,config.clone()).unwrap();
    assert!(crashed.gaps.iter().any(|g|g["kind"]=="restart_unknown_tail"));
    drop(crashed);
    // A marker from another checkpoint never suppresses a gap.
    let p2=p.with_extension("stale");fs::create_dir(&p2).unwrap();
    let mut s=State::empty(&p2,config.clone()).unwrap();s.checkpoint().unwrap();
    s.accept_full(0,1,1,"test-boundary",&full_batch("clean",100)).unwrap();mark(&mut s,0,1_000_000).unwrap();
    s.mark_clean_shutdown().unwrap();s.checkpoint().unwrap();drop(s);
    assert!(State::restore(&p2,config).unwrap().gaps.iter().any(|g|g["kind"]=="restart_unknown_tail"));
    fs::remove_dir_all(p).unwrap();fs::remove_dir_all(p2).unwrap();
}

/// The lock-free dashboard path must give exactly the locked answer.
fn assert_deferred_matches(s:&State,q:&Value) {
    let deferred=s.read_deferred(q).unwrap().expect("hot live table is deferred");
    assert_eq!(deferred().unwrap(),s.read(q).unwrap(),"{q}");
}

#[test]
fn live_transaction_buckets_start_at_requested_origin() {
    let p=std::env::temp_dir().join(format!("bt-live-tx-origin-{}",now_inc()));fs::create_dir(&p).unwrap();
    let cfg=json!({"epochs":[1],"run_id":"tx","origin_us":0,"block_seconds":10});
    let mut s=State::empty(&p,cfg).unwrap();s.checkpoint().unwrap();
    for (seq,t) in [(1,123),(2,456),(3,1_000_000),(4,1_600_000)] {
        s.accept_full(0,1,seq,"test-boundary",&full_batch("tx",t)).unwrap();
    }
    // Buckets of 1s starting at 0.5s: [-0.5,0.5) holds 123 and 456; [0.5,1.5) holds 1.0s; [1.5,2.5) holds 1.6s.
    let q=json!({"table":"transaction_live","start_us":0,"end_us":2_000_000,"bucket_us":1_000_000,"bucket_origin_us":500_000});
    let times:Vec<i64>=s.read(&q).unwrap()["rows"].as_array().unwrap().iter().map(|r|r[0].as_i64().unwrap()).collect();
    assert_eq!(times,vec![-500_000,500_000,1_500_000]);
    let counts:Vec<i64>=s.read(&q).unwrap()["rows"].as_array().unwrap().iter().map(|r|r[2].as_i64().unwrap()).collect();
    assert_eq!(counts,vec![2,1,1]);
    assert_deferred_matches(&s,&q);
    // Whole-second origins may use the 1s index and must match the raw answer.
    for origin in [0,1_000_000,-3_000_000,250_000] {
        for width in [0,1_000_000,2_000_000,300_000] {
            assert_deferred_matches(&s,&json!({"table":"transaction_live","start_us":0,"end_us":2_000_000,"bucket_us":width,"bucket_origin_us":origin}));
        }
    }
    assert!(s.read(&json!({"table":"transaction_live","start_us":0,"end_us":1,"bucket_us":1_000_000,"bucket_origin_us":"x"})).is_err());
}
#[test]
fn live_transaction_reduction_survives_checkpoint_and_filters_half_open_range() {
    let p=std::env::temp_dir().join(format!("bt-live-tx-{}",now_inc()));fs::create_dir(&p).unwrap();
    let cfg=json!({"epochs":[1],"run_id":"tx","origin_us":0,"block_seconds":10});
    let mut s=State::empty(&p,cfg.clone()).unwrap();s.checkpoint().unwrap();
    for (seq,t) in [(1,123),(2,456),(3,1_000_000)] {
        s.accept_full(0,1,seq,"test-boundary",&full_batch("tx",t)).unwrap();
    }
    let q=json!({"table":"transaction_live","start_us":0,"end_us":1_000_000,"bucket_us":1_000_000});
    let before=s.read(&q).unwrap();
    assert_eq!(before["rows"],json!([[0,"transaction_name",2,34,2,17,17,2,0]]));
    assert_deferred_matches(&s,&q);
    // Exact edges, subsecond fallback, collapsed tables and buckets wider than 1s.
    for (start,end) in [(0,2_000_000),(100,1_000_001),(124,456),(123,457),(1_000_000,1_000_001)] {
        for width in [0,100_000,1_000_000,2_000_000] {assert_deferred_matches(&s,&json!({"table":"transaction_live","start_us":start,"end_us":end,"bucket_us":width}));}
    }
    // The read plan owns a consistent index/tail snapshot while new data arrives.
    let old=s.read_deferred(&q).unwrap().unwrap();
    s.accept_full(0,1,4,"test-boundary",&full_batch("tx",900)).unwrap();
    assert_eq!(old().unwrap(),before);
    assert_deferred_matches(&s,&q);
    s.transaction_index=None; // Budget fallback retains exactly the raw answer.
    assert_deferred_matches(&s,&q);
    let before=s.read(&q).unwrap();
    s.checkpoint().unwrap();let mut recovered=State::restore(&p,cfg).unwrap();
    assert_eq!(recovered.read(&q).unwrap()["rows"],before["rows"]);
    assert_deferred_matches(&recovered,&q);
    assert_eq!(recovered.read(&json!({"table":"transaction_live","start_us":0,"end_us":2_000_000,"bucket_us":0})).unwrap()["rows"][0][2],4);
    // Rows on disk and still buffered in memory at the same time.
    recovered.accept_full(0,1,5,"test-boundary",&full_batch("tx",789)).unwrap();
    for q in [q.clone(),json!({"table":"transaction_live","start_us":0,"end_us":2_000_000,"bucket_us":0})] {assert_deferred_matches(&recovered,&q);}
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn summary_subsecond_projection_and_error_counts_survive_checkpoint() {
    let p=std::env::temp_dir().join(format!("bt-summary-{}",now_inc()));fs::create_dir(&p).unwrap();
    let cfg=json!({"epochs":[1],"run_id":"summary","origin_us":0,"block_seconds":10});
    let mut s=State::empty(&p,cfg.clone()).unwrap();s.checkpoint().unwrap();
    for (seq,t) in [(1,123),(2,456),(3,150000)] {s.accept_full(0,1,seq,"test-boundary",&full_batch("summary",t)).unwrap();}
    let base=json!({"table":"requests_reduced","start_us":0,"end_us":1_000_000,"bucket_us":100000,"metrics_bucket_us":100000});
    let before=s.read(&base).unwrap();assert_eq!(before["rows"][0][1],2);
    assert_eq!(before["rows"][0][2].as_str().unwrap().parse::<f64>().unwrap(),17.0);
    assert_eq!(before["rows"][0][3].as_str().unwrap().parse::<f64>().unwrap(),17.0);
    let q=json!({"table":"error_groups","start_us":0,"end_us":1_000_000,"bucket_us":100000});
    let errors=s.read(&q).unwrap();assert_eq!(errors["rows"].as_array().unwrap().len(),2);assert_eq!(errors["rows"][0][6],2);
    assert_deferred_matches(&s,&q);
    s.checkpoint().unwrap();let restored=State::restore(&p,cfg).unwrap();
    assert_eq!(restored.read(&base).unwrap()["rows"],before["rows"]);
    assert_eq!(restored.read(&q).unwrap()["rows"],errors["rows"]);
    assert_deferred_matches(&restored,&q);
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn latest_errors_matches_full_sort_across_empty_windows_and_filters() {
    let p=std::env::temp_dir().join(format!("bt-latest-errors-{}",now_inc()));fs::create_dir(&p).unwrap();
    let cfg=json!({"epochs":[1],"run_id":"errors","origin_us":0,"block_seconds":10});
    let mut s=State::empty(&p,cfg.clone()).unwrap();s.checkpoint().unwrap();
    for i in 0..150 {s.accept_full(0,1,i+1,"test-boundary",&full_batch("errors",i as i64*100000+123)).unwrap();}
    let q=json!({"table":"requests_error","start_us":0,"end_us":20_000_000,"columns":["time","sampler_name","id","response_code"]});
    let mut expected=s.read(&q).unwrap()["rows"].as_array().unwrap().clone();expected.reverse();expected.truncate(100);
    let mut latest=q.clone();latest["latest"]=json!(true);latest["limit"]=json!(100);
    assert_eq!(s.read(&latest).unwrap()["rows"],json!(expected));
    for q in [&q,&latest] {assert_deferred_matches(&s,q);}
    s.checkpoint().unwrap();let mut restored=State::restore(&p,cfg).unwrap();
    assert_eq!(restored.read(&latest).unwrap()["rows"],json!(expected));
    latest["error_types"]=json!(["response_code - response_message"]);
    assert_eq!(restored.read(&latest).unwrap()["rows"],json!(expected));
    latest["filters"]=json!({"sampler_name":["absent"]});
    assert_eq!(restored.read(&latest).unwrap()["rows"],json!([]));
    // Rows on disk and still buffered in memory at the same time.
    restored.accept_full(0,1,151,"test-boundary",&full_batch("errors",15_000_123)).unwrap();
    latest["filters"]=json!({});
    let mut distinct=json!({"table":"requests_error","start_us":0,"end_us":20_000_000,"columns":["sampler_name"],"distinct":true});
    for q in [q.clone(),latest.clone(),distinct.clone()] {assert_deferred_matches(&restored,&q);}
    distinct["filters"]=json!({"response_code":["response_code"]});assert_deferred_matches(&restored,&distinct);
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn transaction_analysis_filters_and_reductions_match_raw_across_restore() {
    let p=std::env::temp_dir().join(format!("bt-analysis-{}",now_inc()));fs::create_dir(&p).unwrap();
    let cfg=json!({"epochs":[1],"run_id":"analysis","origin_us":0,"block_seconds":10});
    let mut s=State::empty(&p,cfg.clone()).unwrap();s.checkpoint().unwrap();
    for (i,t) in [(1,123),(2,456),(3,1_000_123)] {s.accept_full(0,1,i,"test-boundary",&full_batch("analysis",t)).unwrap();}
    let q=json!({"table":"transaction_analysis","start_us":0,"end_us":1_000_000,"bucket_us":100000,"transaction":"transaction_name","mode":"stats"});
    let result=s.read(&q).unwrap();assert_eq!(result["count"],2);assert_eq!(result["sum"],34);assert_eq!(result["histogram"]["17"],2);assert_eq!(result["size_sum"],34);
    let mut tps=q.clone();tps["mode"]=json!("tps");assert_eq!(s.read(&tps).unwrap()["rows"],json!([[0,2,0]]));
    let mut sampler=q.clone();sampler["mode"]=json!("response-times-per-sampler");assert_eq!(s.read(&sampler).unwrap()["rows"],json!([[0,"sampler_name",34,2]]));
    let mut scatter=q.clone();scatter["mode"]=json!("scatter");assert_eq!(s.read(&scatter).unwrap()["ok"],json!([[946684800000i64,17],[946684800000i64,17]]));
    s.checkpoint().unwrap();let restored=State::restore(&p,cfg).unwrap();assert_eq!(restored.read(&q).unwrap(),result);
    scatter["locations"]=json!(["absent"]);assert_eq!(restored.read(&scatter).unwrap()["ok"],json!([]));
    sampler["transaction"]=json!("absent");assert_eq!(restored.read(&sampler).unwrap()["rows"],json!([]));
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn raw_metrics_weight_samples_and_exclude_unavailable_connect() {
    let p=std::env::temp_dir().join(format!("bt-weighted-{}",now_inc()));fs::create_dir(&p).unwrap();
    let cfg=json!({"epochs":[1],"run_id":"weighted","origin_us":0,"block_seconds":10});
    let mut s=State::empty(&p,cfg.clone()).unwrap();s.checkpoint().unwrap();
    let schema:Value=serde_json::from_str(include_str!("wire-schema.json")).unwrap();
    for (seq,sampler,rt,tcp) in [(1,"a",10,Some(0)),(2,"a",10,Some(-1)),(3,"b",100,None)] {
        let mut wire=b"--test-boundary\r\nX-Table: public.requests_raw\r\nX-Format: binary\r\n\r\nPGCOPY\n\xff\r\n\0\0\0\0\0\0\0\0\0".to_vec();
        let columns=cols(&schema,"requests_raw");wire.extend((columns.len() as i16).to_be_bytes());
        for (name,kind) in columns {
            let value=match name.as_str() {
                "time"=>Some(123i64.to_be_bytes().to_vec()),"run_id"=>Some(b"weighted".to_vec()),"sampler_name"=>Some(sampler.as_bytes().to_vec()),
                "response_time"=>Some((rt as i32).to_be_bytes().to_vec()),"response_connect_time"=>tcp.map(|n:i32|n.to_be_bytes().to_vec()),
                _=>Some(match kind.as_str() {"integer"=>0i32.to_be_bytes().to_vec(),"boolean"=>vec![1],_=>name.as_bytes().to_vec()})};
            if let Some(value)=value {wire.extend((value.len() as i32).to_be_bytes());wire.extend(value);}else{wire.extend((-1i32).to_be_bytes());}
        }
        wire.extend(b"\xff\xff\r\n--test-boundary--\r\n");
        let mut z=zstd::stream::write::Encoder::new(Vec::new(),1).unwrap();z.window_log(18).unwrap();z.write_all(&wire).unwrap();
        s.accept_full(0,1,seq,"test-boundary",&z.finish().unwrap()).unwrap();
    }
    let q=json!({"table":"requests_reduced","start_us":0,"end_us":100000,"bucket_us":100000,"metrics_bucket_us":100000});
    for restored in [false,true] {
        if restored {s.checkpoint().unwrap();s=State::restore(&p,cfg.clone()).unwrap();}
        let answer=s.read(&q).unwrap();assert_eq!(answer["rows"][0][1],3);
        assert_eq!(answer["rows"][0][2].as_str().unwrap().parse::<f64>().unwrap(),40.0);
        assert_eq!(answer["rows"][0][3].as_str().unwrap().parse::<f64>().unwrap(),0.0);
        let mut filtered=q.clone();filtered["filters"]=json!({"sampler_name":"b"});
        let answer=s.read(&filtered).unwrap();assert_eq!(answer["rows"][0][1],1);assert_eq!(answer["rows"][0][3],Value::Null);
        for (sampler,count,connect_count) in [("a",2,1),("b",1,0)] {
            let analysis=json!({"table":"request_analysis","start_us":0,"end_us":100000,"bucket_us":100000,
                "sampler":sampler,"mode":"response-times-over-time"});
            let answer=s.read(&analysis).unwrap();assert_eq!(answer["rows"][0][2],count);
            assert_eq!(answer["rows"][0][4][1],0);assert_eq!(answer["rows"][0][5][1],connect_count);
        }
    }
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn request_analysis_reductions_match_raw_across_restore() {
    let p=std::env::temp_dir().join(format!("bt-request-analysis-{}",now_inc()));fs::create_dir(&p).unwrap();
    let cfg=json!({"epochs":[1],"run_id":"analysis","origin_us":0,"block_seconds":10});
    let mut s=State::empty(&p,cfg.clone()).unwrap();s.checkpoint().unwrap();
    for (i,t) in [(1,123),(2,456),(3,100_000),(4,1_000_123)] {s.accept_full(0,1,i,"test-boundary",&full_batch("analysis",t)).unwrap();}
    for restored in [false,true] {
        if restored {s.checkpoint().unwrap();s=State::restore(&p,cfg.clone()).unwrap();}
        for mode in ["rps","response-size","response-times-over-time","rps-by-response-code","response-times-by-location","scatter"] {
            let mut q=json!({"table":"request_analysis","start_us":0,"end_us":100_000,"bucket_us":100000,"sampler":"sampler_name","transaction":"transaction_name","mode":mode});
            let answer=s.read(&q).unwrap();
            if mode=="scatter" {assert_eq!(answer["ok"],json!([[946684800000i64,17],[946684800000i64,17]]));}
            else {assert_eq!(answer["rows"].as_array().unwrap().len(),1);assert_eq!(answer["rows"][0][2],2);assert_eq!(answer["rows"][0][3],0);
                if mode=="response-size" {assert_eq!(answer["rows"][0][4][0],34);assert_eq!(answer["rows"][0][6],17);}
                if mode=="response-times-over-time" {assert_eq!(answer["rows"][0][4],json!([34,34,34,34]));}}
            q["locations"]=json!(["absent"]);let absent=s.read(&q).unwrap();assert_eq!(absent[if mode=="scatter" {"ok"} else {"rows"}],json!([]));
            q["locations"]=json!([]);q["sampler"]=json!("absent");let absent=s.read(&q).unwrap();assert_eq!(absent[if mode=="scatter" {"ok"} else {"rows"}],json!([]));
        }
    }
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn retry_history_budget_accounts_for_each_source() {
    let root = std::env::temp_dir().join(format!("bt-source-receipts-{}", now_inc()));
    fs::create_dir(&root).unwrap();
    let config = json!({"epochs":vec![1;300],"max_pending_records":100000,
        "exposure_bytes":67108864,"max_pending_groups":1000000});
    let mut state = State::empty(&root,config.clone()).unwrap();
    let batch=wire(&[(0,0,7,Some(10),Some(true))]);
    for seq in 1..=70 {
        for source in 0..300 {
            state.accept(source,1,seq,&batch).unwrap();
        }
    }
    assert!(state.receipts.len() < MAX_RECEIPTS + 300*32);
    state.checkpoint().unwrap();
    drop(state);
    let mut restored=State::restore(&root,config).unwrap();
    assert!(restored.sources.iter().all(|s|s.seq==70));
    assert_eq!(restored.accept(299,1,70,&batch).unwrap()["duplicate"],true);
    drop(restored);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn many_late_histogram_deltas_remain_exact_without_materializing_old_groups() {
    let root=std::env::temp_dir().join(format!("bt-late-deltas-{}",now_inc()));
    fs::create_dir(&root).unwrap();
    let config=json!({"epochs":[1,1],"block_seconds":5,"grace_ms":0});
    let mut s=State::empty(&root,config.clone()).unwrap();
    let initial:Vec<_>=(0..20).flat_map(|g|(0..32).map(move |v|(0,0,g,Some(v),Some(true)))).collect();
    s.accept(0,1,1,&wire(&initial)).unwrap();
    mark(&mut s,0,1_000_000).unwrap();s.checkpoint().unwrap();
    for v in 0..32 {
        let delta:Vec<_>=(0..20).map(|g|(0,1,g,Some(v),Some(v%2==0))).collect();
        s.accept(1,1,(v+1) as u64,&wire(&delta)).unwrap();
        assert!(s.closed[&0].groups.is_empty(),"late delta reconstructed historical histograms");
    }
    let chart=s.chart(&json!({"start_second":0,"end_second":1})).unwrap();
    for g in s.engine.as_ref().unwrap().groups(0).values() {
        assert_eq!((g.count,g.errors,g.successful),(64,16,48));
        assert_eq!(g.sum[0],992);

    }
    let histogram=|state:&State| {
        let mut h=BTreeMap::<i32,u64>::new();
        state.engine.as_ref().unwrap().scan_range("success_histograms",0,1_000_000,|r| {
            if i32v(r[1].as_ref().unwrap())==0 {for (v,n) in stats::hist_decode(r[3].as_ref().unwrap()) {*h.entry(v).or_default()+=n;}}
        });h
    };
    let expected:BTreeMap<_,_>=(0..32).map(|v|(v,if v%2==0 {2}else{1})).collect();
    assert_eq!(histogram(&s),expected);
    s.checkpoint().unwrap();drop(s);
    let restored=State::restore(&root,config).unwrap();
    assert_eq!(restored.chart(&json!({"start_second":0,"end_second":1})).unwrap()["rows"],chart["rows"]);
    assert_eq!(histogram(&restored),expected);
    drop(restored);fs::remove_dir_all(root).unwrap();
}

#[test]
fn grouped_request_projections_preserve_counts_histograms_and_boundaries() {
    let p=std::env::temp_dir().join(format!("bt-grouped-requests-{}",now_inc()));fs::create_dir(&p).unwrap();
    let cfg=json!({"epochs":[1],"run_id":"groups","origin_us":0,"block_seconds":10});
    let mut s=State::empty(&p,cfg.clone()).unwrap();s.checkpoint().unwrap();
    for (i,t) in [(1,123),(2,456),(3,100_000),(4,1_000_123)] {s.accept_full(0,1,i,"test-boundary",&full_batch("groups",t)).unwrap();}
    for restored in [false,true] {
        if restored {s.checkpoint().unwrap();s=State::restore(&p,cfg.clone()).unwrap();}
        for (mode,expected) in [
            ("sampler-statistics",json!([["sampler_name","transaction_name",2,0,{"17":2}]])),
            ("sampler-counts",json!([[0,"sampler_name","transaction_name",0,2]])),
            ("response-times-by-response-code",json!([["response_code",true,2,"34",2]])),
        ] {
            let mut q=json!({"table":"request_analysis","start_us":0,"end_us":100_000,"bucket_us":100000,"mode":mode});
            assert_eq!(s.read(&q).unwrap()["rows"],expected);
            for (key,value) in [("locations",json!(["absent"])),("sampler",json!("absent")),("transaction",json!("absent"))] {
                q[key]=value;assert_eq!(s.read(&q).unwrap()["rows"],json!([]));q.as_object_mut().unwrap().remove(key);
            }
            q["start_us"]=json!(100_000);q["end_us"]=json!(100_001);
            assert_eq!(s.read(&q).unwrap()["rows"].as_array().unwrap().len(),1);
        }
    }
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn trimming_replays_the_window_into_a_run_identical_to_ingesting_it() {
    let p=std::env::temp_dir().join(format!("bt-trim-{}",now_inc()));fs::create_dir(&p).unwrap();
    let origin=800_000_000_000_000i64;
    let hardware=||json!({"by_location":{"Local":{"count":1,"total_cpu":14,"total_memory_gb":11.7}},"totals":{"count":1,"total_cpu":14,"total_memory_gb":11.7},"has_location_data":true});
    let sealed=|root:&Path,run:&str,origin_us:i64,seconds:std::ops::Range<i64>,end:i64| {
        let mut s=State::empty(root,json!({"epochs":[1],"run_id":run,"origin_us":origin_us,"block_seconds":1})).unwrap();
        s.checkpoint().unwrap();
        for (seq,second) in seconds.enumerate() {
            s.accept_full(0,1,seq as u64+1,"test-boundary",&full_batch(run,origin+second*1_000_000+123)).unwrap();
        }
        mark(&mut s,0,end).unwrap();
        sealed_summary::snapshot_hardware(&s,&hardware()).unwrap();
        s.control("/seal",json!({"incarnation":s.inc,"before_us":end,"allow_incomplete":true,"compact":true})).unwrap();
        bundle::publish(&s).unwrap();
        s
    };
    let source=p.join("source");fs::create_dir(&source).unwrap();
    let full=sealed(&source,"trim-test",origin,0..10,origin+10_000_000);
    let bounded=trim::trim(&source,&p.join("bounded"),"trim-test","bounded",origin,i64::MAX).unwrap();
    assert_eq!(bounded["end_us"],origin+10_000_000,"huge end offsets stop at the sealed frontier");
    let pinned=trim::Temporary(p.join("snapshot"));
    trim::snapshot(&source,&pinned.0).unwrap();
    fs::rename(&source,p.join("moved-source")).unwrap();
    assert!(trim::trim(&pinned.0,&p.join("pinned-copy"),"trim-test","pinned",origin,origin+2_000_000).is_ok());
    fs::rename(p.join("moved-source"),&source).unwrap();
    let unsealed=p.join("unsealed");fs::create_dir(&unsealed).unwrap();
    State::empty(&unsealed,json!({"epochs":[1],"run_id":"open","origin_us":origin,"block_seconds":1})).unwrap().checkpoint().unwrap();
    assert!(trim::trim(&unsealed,&p.join("x"),"open","copy",origin,origin+1).unwrap_err().starts_with("409"));
    assert!(trim::trim(&source,&p.join("empty"),"trim-test","copy",origin+20_000_000,origin+30_000_000).unwrap_err().starts_with("400"));
    assert!(!p.join("empty").exists(),"a failed trim leaves no partial copy");
    // Seconds 3..7 of the original, ingested directly, are the reference.
    let reference_root=p.join("reference");fs::create_dir(&reference_root).unwrap();
    let reference=sealed(&reference_root,"trim-copy",origin+3_000_000,3..7,origin+7_000_000);
    let dest=p.join("trimmed");
    let result=trim::trim(&source,&dest,"trim-test","trim-copy",origin+3_000_000,origin+7_000_000).unwrap();
    assert_eq!(result["rows"]["requests_raw"],4);
    assert_eq!(result["bundle"]["sealed"],true);
    let trimmed=State::restore_mode(&dest,storage::live::sealed_config(&dest),false).unwrap();
    assert_eq!(trimmed.verify_full(),reference.verify_full(),"same rows in every canonical stream");
    // The hardware snapshot is re-issued under the copy's run ID.
    assert_eq!(trimmed.read(&json!({"table":"generator_hardware"})).unwrap()["statistics"],hardware());
    for q in [
        json!({"table":"requests_aggregated_1s","start_us":origin,"end_us":origin+10_000_000,"histograms":true}),
        json!({"table":"requests_aggregated_1s","start_us":origin,"end_us":origin+10_000_000,"histograms":true,"collapse_time":true,"final_statistics":true}),
        json!({"table":"transactions_run_aggregated","start_us":origin,"end_us":origin+10_000_000,"final_statistics":true}),
        json!({"table":"transaction_live","start_us":origin,"end_us":origin+10_000_000,"bucket_us":1_000_000,"collapse":false}),
        json!({"table":"requests_error","start_us":origin,"end_us":origin+10_000_000}),
        json!({"table":"run_peaks"}),
    ] {
        assert_eq!(trimmed.read(&q).unwrap()["rows"],reference.read(&q).unwrap()["rows"],"{q}");
    }
    // The original is untouched.
    let original=State::restore_mode(&source,storage::live::sealed_config(&source),false).unwrap();
    assert_eq!(original.verify_full(),full.verify_full());
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn browser_screenshots_are_stored_queried_trimmed_and_cleared_with_errors() {
    let p=std::env::temp_dir().join(format!("bt-shots-{}",now_inc()));fs::create_dir(&p).unwrap();
    let origin=800_000_000_000_000i64;
    let source=p.join("source");fs::create_dir(&source).unwrap();
    let mut s=State::empty(&source,json!({"epochs":[1],"run_id":"shots","origin_us":origin,"block_seconds":1})).unwrap();
    s.checkpoint().unwrap();
    let all=["requests_raw","requests_error","transactions","virtual_users","runtime_metrics","browser_screenshots"];
    for second in 0..4 {s.accept_full(0,1,second as u64+1,"test-boundary",&full_batch_with("shots",origin+second*1_000_000+123,&all)).unwrap();}
    mark(&mut s,0,origin+4_000_000).unwrap();
    s.control("/seal",json!({"incarnation":s.inc,"before_us":origin+4_000_000,"allow_incomplete":true,"compact":true})).unwrap();
    bundle::publish(&s).unwrap();
    let lookup=json!({"table":"browser_screenshots","start_us":origin,"end_us":origin+4_000_000,"filters":{"screenshot_hash":"screenshot_hash"},"limit":1,"columns":["mime_type","data"]});
    assert_eq!(s.read(&lookup).unwrap()["rows"],json!([["mime_type","data"]]));
    let count=|st:&State,start:i64,end:i64| st.read(&json!({"table":"browser_screenshots","start_us":start,"end_us":end})).unwrap()["rows"].as_array().unwrap().len();
    assert_eq!(count(&s,origin,origin+4_000_000),4);
    // Trimming keeps the screenshots inside the window.
    let trimmed=p.join("trimmed");
    trim::trim(&source,&trimmed,"shots","shots-copy",origin+1_000_000,origin+3_000_000).unwrap();
    let t=State::restore_mode(&trimmed,storage::live::sealed_config(&trimmed),false).unwrap();
    assert_eq!(count(&t,origin,origin+4_000_000),2);
    // Clearing errors clears the screenshots they reference.
    let cleared=p.join("cleared");
    optimize::clear(&source,&cleared,"shots",&["requests_error".into()]).unwrap();
    let c=State::restore_mode(&cleared,storage::live::sealed_config(&cleared),false).unwrap();
    assert_eq!(count(&c,origin,origin+4_000_000),0);
    let raw_only=p.join("raw-only");
    optimize::clear(&source,&raw_only,"shots",&["requests_raw".into()]).unwrap();
    let r=State::restore_mode(&raw_only,storage::live::sealed_config(&raw_only),false).unwrap();
    assert_eq!(count(&r,origin,origin+4_000_000),4);
    fs::remove_dir_all(p).unwrap();
}
