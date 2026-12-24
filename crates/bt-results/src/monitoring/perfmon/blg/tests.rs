// Build an entire synthetic log in memory. No customer data or binary fixtures.
use super::*;
const PAGE: usize = 4096;
const START: u64 = 116_444_736_000_000_000;
const LOCAL: u64 = START + 36_000_000_000;
fn put(b: &mut [u8], pos: usize, n: u32) {
    b[pos..pos + 4].copy_from_slice(&n.to_le_bytes())
}
fn ticks(b: &mut [u8], pos: usize, n: u64) {
    b[pos..pos + 8].copy_from_slice(&n.to_le_bytes())
}
fn event(page: &mut [u8], kind: u8, time: u64, part: u32, count: u32, payload: &[u8]) {
    let pos = u(page, 48).unwrap();
    let len = 72 + payload.len();
    let e = &mut page[pos..pos + len];
    put(e, 0, 0xc0140000 | len as u32);
    e[4] = kind;
    ticks(e, 16, time);
    e[24..40].copy_from_slice(&PROVIDER);
    put(e, 64, part);
    put(e, 68, count);
    e[72..].copy_from_slice(payload);
    put(page, 48, (pos + len.next_multiple_of(8)) as u32);
}
fn fixture() -> Vec<u8> {
    let mut b = vec![0; PAGE * 3];
    for p in b.as_chunks_mut::<PAGE>().0 {
        put(p, 0, PAGE as u32);
        put(p, 48, 72);
    }
    put(&mut b, 48, 512);
    b[512..PAGE].fill(255);
    ticks(&mut b, 88, START);
    put(&mut b, 140, 3);
    let mut meta = vec![0; 60];
    put(&mut meta, 0, 0x6ff);
    put(&mut meta, 20, RATE as u32);
    ticks(&mut meta, 24, 100);
    for (p, s) in [
        (28, r"\\web"),
        (32, "Tests"),
        (36, "all"),
        (40, ""),
        (48, "Hits/sec"),
    ] {
        let off = meta.len() - 60;
        put(&mut meta, 8 + p, off as u32);
        meta.extend(s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    }
    let len = meta.len() - 8;
    put(&mut meta, 8, len as u32);
    event(&mut b[PAGE..], 32, LOCAL, 1, 2, &meta[..32]);
    let page = &mut b[2 * PAGE..];
    event(page, 32, LOCAL, 2, 2, &meta[32..]);
    for i in [0, 2, 1] {
        let mut sample = [0; 56];
        let time = LOCAL + i * 10_000_000;
        sample[..4].copy_from_slice(b"BL\x03\0");
        put(&mut sample, 4, 56);
        sample[8..12].copy_from_slice(b"BL\x03\x01");
        put(&mut sample, 12, 48);
        ticks(&mut sample, 20, time);
        ticks(&mut sample, 32, i * i);
        ticks(&mut sample, 40, i * 100);
        event(page, 34, time, 1, 1, &sample);
    }
    let mut footer = [0; 24];
    ticks(&mut footer, 0, LOCAL);
    ticks(&mut footer, 8, LOCAL + 20_000_000);
    put(&mut footer, 16, 3);
    put(&mut footer, 20, 1);
    event(page, 35, LOCAL + 20_000_000, 1, 1, &footer);
    b
}
#[test]
fn fragments_sorting_bias_and_pre_window_rate() {
    let data = fixture();
    for (offset, ms) in [(None, 2000), (Some(0), 3602000)] {
        let mut log = Log::default();
        decode(&mut log, &data, ms, ms, offset).unwrap();
        assert_eq!((log.matched, log.skipped, log.values), (1, 2, 1));
        let s = log.series.values().next().unwrap();
        assert_eq!(s.host, "web");
        assert_eq!(s.metric, r"Tests(all)\Hits/sec");
        assert_eq!(s.points[&ms], 3.);
    }
    assert!(decode(&mut Log::default(), &data, 3000, 4000, None).is_err());
}
#[test]
fn guarded_padding_recovery_and_malformed_inputs() {
    let data = fixture();
    let mut shifted = data[..PAGE - 6].to_vec();
    shifted.extend(data[PAGE - 1..].windows(2).map(|p| p[0] << 2 | p[1] >> 6));
    shifted.push(0);
    let mut log = Log::default();
    decode(&mut log, &shifted, 0, 2000, None).unwrap();
    assert_eq!((log.values, log.recovered, log.missing), (2, 1, 1));
    let reject = |b: &[u8]| assert!(decode(&mut Log::default(), b, 0, 2000, None).is_err());
    for n in [0, 1, 100, PAGE, PAGE * 2, data.len() - 1] {
        reject(&data[..n])
    }
    for pos in [
        PAGE + 96,
        PAGE + 136,
        2 * PAGE + 48,
        2 * PAGE + 136,
        2 * PAGE + 144 + 4,
    ] {
        let mut bad = data.clone();
        bad[pos] ^= 7;
        reject(&bad);
    }
    let last = 2 * PAGE + u(&data[2 * PAGE..], 48).unwrap();
    shifted[last - 13] ^= 1;
    reject(&shifted);
}
#[test]
fn formulas_precision_resets_and_process_replacement() {
    for (kind, expected) in [
        (0x10100, 20.),
        (RATE, 2.5),
        (BULK, 2.5),
        (INVERSE, 75.),
        (TIMER, 25.),
        (PRECISION, 25.),
        (QUEUE, 0.25),
        (AVERAGE_TIME, 0.025),
        (AVERAGE, 0.25),
        (ELAPSED, 6.),
        (FRACTION, 25.),
        (LARGE_FRACTION, 25.),
    ] {
        let r = Raw {
            kind,
            value: 20,
            second: 80,
            freq: 10,
            pid: None,
        };
        let prev = Raw {
            value: 10,
            second: 40,
            ..r
        };
        assert_eq!(r.cook(Some(prev)).unwrap(), Some(expected));
    }
    let r = Raw {
        kind: RATE,
        value: 101,
        second: START + 1,
        freq: 10,
        pid: Some(1),
    };
    let prev = Raw {
        value: 100,
        second: START,
        ..r
    };
    assert_eq!(r.cook(Some(prev)).unwrap(), Some(10.));
    for old in [
        r,
        Raw { value: 102, ..prev },
        Raw {
            pid: Some(2),
            ..prev
        },
    ] {
        assert_eq!(r.cook(Some(old)).unwrap(), None);
    }
    assert!(Raw { kind: 123, ..r }.cook(None).is_err());
}

#[test]
fn object_titles_instances_and_fraction_base() {
    let mut decoder = Decoder::default();
    let titles = r"\\web|42|Busy|43|Base||"
        .replace('|', "\0")
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    decoder.titles(&titles).unwrap();
    let path = Path {
        host: r"\\web".into(),
        object: "Workers".into(),
        instance: "*".into(),
        counter: "*".into(),
        kind: 16,
        freq: 0,
    };
    let names = &decoder.names[&path.host];
    let mut data = [0; 80 + 144 + 2 * 44];
    data[..8].copy_from_slice(b"P\0E\0R\0F\0");
    put(&mut data, 20, 312);
    put(&mut data, 24, 80);
    put(&mut data, 28, 1);
    let o = &mut data[80..];
    put(o, 0, 232);
    put(o, 4, 144);
    put(o, 8, 64);
    put(o, 32, 2);
    put(o, 40, 2);
    for (i, kind) in [FRACTION, BASE].iter().enumerate() {
        let c = &mut o[64 + 40 * i..];
        put(c, 0, 40);
        put(c, 4, 42 + i as u32);
        put(c, 28, *kind as u32);
        put(c, 32, 4);
        put(c, 36, 4 + 4 * i as u32);
        let inst = &mut o[144 + i * 44..];
        put(inst, 0, 32);
        put(inst, 16, 24);
        put(inst, 20, 4);
        inst[24] = b'x';
        put(inst, 32, 12);
        put(inst, 36, i as u32 + 1);
        put(inst, 40, 4);
    }
    let mut points = vec![];
    object(&data, &path, names, |inst, name, raw| {
        assert_eq!(name, "Busy");
        points.push((inst.to_owned(), raw.cook(None)?.unwrap()));
        Ok(())
    })
    .unwrap();
    assert_eq!(points, vec![("x".into(), 25.), ("x#1".into(), 50.)]);
    put(&mut data, 80 + 104 + 28, AVG_BASE as u32);
    assert!(object(&data, &path, names, |_, _, _| Ok(())).is_err());
}
#[test]
fn multi_instance_status_and_missing_samples() {
    let path = Path {
        host: r"\\web".into(),
        object: "Workers".into(),
        instance: "*".into(),
        counter: "Count".into(),
        kind: 0x10100,
        freq: 0,
    };
    let mut decoder = Decoder {
        paths: vec![path],
        ..Decoder::default()
    };
    let mut data = [0; 96];
    data[..4].copy_from_slice(b"BL\x03\0");
    put(&mut data, 4, 96);
    let block = &mut data[8..];
    block[..4].copy_from_slice(b"BL\x03\x02");
    put(block, 4, 88);
    put(block, 8, 80);
    put(block, 12, 2);
    put(block, 32, 72);
    ticks(block, 40, 123);
    put(block, 56, 76);
    put(block, 60, 0xc0000001);
    block[80] = b'a';
    block[84] = b'b';
    let mut log = Log::default();
    decoder.sample(&mut log, &data, LOCAL, 0, true).unwrap();
    let s = log.series.values().next().unwrap();
    assert_eq!(s.metric, r"Workers(a)\Count");
    assert_eq!(s.points[&0], 123.);
    assert_eq!((log.values, log.missing), (1, 1));
}
