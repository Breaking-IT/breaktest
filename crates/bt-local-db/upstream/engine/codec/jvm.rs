//! JVM sample blocks store the shared dimensions once per observation. The
//! logical runtime_metrics schema stays available to projections and verification.
use super::*;

pub(super) const MAGIC: &[u8; 4] = b"BTJ1";
pub(super) const COLUMNS: [&str; 9] = [
    "time",
    "run_id",
    "location",
    "node_name",
    "runtime",
    "metric_name",
    "metric_value",
    "unit",
    "source",
];
const LIMIT: usize = 32 * 1024 * 1024;
// Bit positions are part of the on-disk format.
pub(crate) const METRICS: [(&[u8], &[u8]); 9] = [
    (b"jvm_heap_used_mb", b"MB"),
    (b"jvm_heap_committed_mb", b"MB"),
    (b"jvm_heap_max_mb", b"MB"),
    (b"jvm_heap_used_percent", b"percent"),
    (b"jvm_non_heap_used_mb", b"MB"),
    (b"jvm_thread_count", b"count"),
    (b"jvm_gc_count", b"count"),
    (b"jvm_gc_time_ms", b"ms"),
    (b"jvm_process_cpu_percent", b"percent"),
];

fn slot(row: &Row) -> Option<usize> {
    if row[0].as_ref()?.len() != 8
        || row[4].as_deref() != Some(b"jmeter")
        || row[6].as_ref()?.len() != 8
    {
        return None;
    }
    METRICS.iter().position(|&(name, unit)| {
        row[5].as_deref() == Some(name) && row[7].as_deref() == Some(unit)
    })
}

// Rows arrive sorted by time. Combine interleaved generators that share a
// timestamp, while keeping different runs, locations, nodes and sources apart.
pub(super) fn write(f: &mut impl Write, rows: &[Row], columns: &[(String, String)], level: i32) {
    let mut samples = Vec::new();
    let mut other = Vec::new();
    for interval in rows.chunk_by(|a, b| a[0] == b[0]) {
        let mut groups = BTreeMap::new();
        let mut exceptions = Vec::new();
        for row in interval {
            if let Some(i) = slot(row) {
                let key = [&row[1], &row[2], &row[3], &row[8]];
                let values = groups.entry(key).or_insert([None; 9]);
                if values[i].is_none() {
                    values[i] = row[6].as_deref();
                    continue;
                }
            }
            // Preserve unknown metrics, nonstandard units, nulls and duplicates.
            exceptions.push(row.clone());
        }
        if !groups.is_empty() && !other.is_empty() {
            write_columns(f, &other, columns, level);
            other.clear();
        }
        let start = samples.len();
        for (dims, values) in groups {
            samples.extend_from_slice(interval[0][0].as_deref().unwrap());
            for cell in dims {
                match cell {
                    Some(bytes) => {
                        samples.extend(u32b(bytes.len()));
                        samples.extend_from_slice(bytes);
                    }
                    None => samples.extend(u32::MAX.to_be_bytes()),
                }
            }
            let mask = values
                .iter()
                .enumerate()
                .fold(0u16, |m, (i, v)| m | (u16::from(v.is_some()) << i));
            samples.extend(mask.to_be_bytes());
            for bytes in values.into_iter().flatten() {
                samples.extend_from_slice(bytes);
            }
        }
        if samples.len() > LIMIT {
            write_samples(f, &samples[..start], level);
            if samples.len() - start > LIMIT {
                write_columns(f, interval, columns, level);
                samples.clear();
                continue;
            }
            samples.drain(..start);
        }
        if !exceptions.is_empty() {
            write_samples(f, &samples, level);
            samples.clear();
            other.append(&mut exceptions);
        }
    }
    write_samples(f, &samples, level);
    if !other.is_empty() {
        write_columns(f, &other, columns, level);
    }
}

fn write_samples(f: &mut impl Write, samples: &[u8], level: i32) {
    if samples.is_empty() {
        return;
    }
    let compressed = zstd::encode_all(samples, level).unwrap();
    f.write_all(MAGIC).unwrap();
    f.write_all(&u32b(samples.len())).unwrap();
    f.write_all(&u32b(compressed.len())).unwrap();
    f.write_all(&Sha256::digest(samples)).unwrap();
    f.write_all(&compressed).unwrap();
}

pub(super) fn read(f: &mut impl Read) -> Vec<u8> {
    let mut header = [0u8; 40];
    f.read_exact(&mut header).unwrap();
    let size = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
    let compressed = u32::from_be_bytes(header[4..8].try_into().unwrap()) as usize;
    assert!(size <= LIMIT && compressed <= zstd::zstd_safe::compress_bound(size));
    crate::engine::memory::allocation(size + compressed);
    let mut encoded = vec![0; compressed];
    f.read_exact(&mut encoded).unwrap();
    let raw = zstd::bulk::decompress(&encoded, size).unwrap();
    assert_eq!(raw.len(), size);
    assert_eq!(Sha256::digest(&raw)[..], header[8..]);
    raw
}

pub(crate) fn samples(mut data: &[u8], mut consume: impl FnMut(&[u8], [Option<&[u8]>; 4], [Option<&[u8]>; 9])) {
    let mut count = 0;
    while !data.is_empty() {
        let time = take(&mut data, 8);
        let dims = std::array::from_fn(|_| {
            let n = u32::from_be_bytes(take(&mut data, 4).try_into().unwrap());
            (n != u32::MAX).then(|| take(&mut data, n as usize))
        });
        let mask = u16::from_be_bytes(take(&mut data, 2).try_into().unwrap());
        assert!(mask != 0 && mask < 1 << METRICS.len());
        count += mask.count_ones() as usize;
        assert!(count <= MAX_ROWS);
        let values = std::array::from_fn(|i| (mask & (1 << i) != 0).then(|| take(&mut data, 8)));
        consume(time, dims, values);
    }
}

pub(super) fn expand(data: &[u8], selected: &[usize], mut consume: impl FnMut(Row)) {
    assert!(selected.iter().all(|&i| i < 9));
    samples(data, |time, dims, values| {
        for ((name, unit), value) in METRICS.into_iter().zip(values) {
            let Some(value) = value else { continue };
            let fields = [
                Some(time), dims[0], dims[1], dims[2], Some(b"jmeter"),
                Some(name), Some(value), Some(unit), dims[3],
            ];
            crate::engine::memory::row();
            consume(selected.iter().map(|&j| fields[j].map(<[u8]>::to_vec)).collect());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn metric(node: &[u8], index: usize, value: Option<f64>) -> Row {
        let (name, unit) = METRICS[index];
        vec![
            i64cell(5),
            Some(b"run".to_vec()),
            None,
            Some(node.to_vec()),
            Some(b"jmeter".to_vec()),
            Some(name.to_vec()),
            value.map(|v| v.to_be_bytes().to_vec()),
            Some(unit.to_vec()),
            None,
        ]
    }

    #[test]
    fn damaged_frame_is_rejected_before_returning_any_samples() {
        let mut bytes = Vec::new();
        write_samples(&mut bytes, &[42; 128], 1);
        bytes[12] ^= 1; // Stored SHA-256.
        assert!(std::panic::catch_unwind(|| read(&mut &bytes[4..])).is_err());
        assert!(std::panic::catch_unwind(|| read(&mut &bytes[4..44])).is_err());
    }

    #[test]
    fn wide_samples_preserve_identity_missing_fields_duplicates_and_extensions() {
        let schema: Value = serde_json::from_str(include_str!("../live/wire-schema.json")).unwrap();
        let columns = cols(&schema, "runtime_metrics");
        let mut rows = Vec::new();
        for i in 0..9 {
            rows.push(metric(b"a", i, Some(i as f64)));
            if i != 8 {
                rows.push(metric(b"b", i, Some(-0.0)));
            }
        }
        rows.push(metric(b"a", 0, Some(123.0)));
        rows.push(metric(b"c", 0, None));
        let mut custom = metric(b"a", 0, Some(9.5));
        custom[5] = Some(b"plugin".to_vec());
        rows.push(custom);
        let mut nonstandard = metric(b"a", 0, Some(99.0));
        nonstandard[7] = Some(b"bytes".to_vec());
        rows.push(nonstandard);
        let mut later = metric(b"a", 0, Some(11.0));
        later[0] = i64cell(6);
        rows.push(later);

        let mut bytes = Vec::new();
        write(&mut bytes, &rows, &columns, 1);
        assert_eq!(&bytes[..4], MAGIC);
        let mut frames = &bytes[4..];
        let sample_bytes = read(&mut frames);
        // Two identities each carry one time, four dimensions, one mask and
        // the present values. Exceptions follow in the ordinary column format.
        assert_eq!(sample_bytes.len(), 2 * (8 + 4 * 4 + 3 + 1 + 2) + 17 * 8);
        assert_eq!(&frames[..4], b"BTC3");

        let path = std::env::temp_dir().join(format!("bt-jvm-samples-{}", std::process::id()));
        fs::write(&path, &bytes).unwrap();
        let mut decoded = Vec::new();
        super::super::read(&path, |row| decoded.push(row));
        assert!(decoded.windows(2).all(|pair| pair[0][0] <= pair[1][0]));
        decoded.sort();
        rows.sort();
        assert_eq!(decoded, rows);

        let selected = [0, 3, 5, 6];
        let mut projected = Vec::new();
        read_projected(&path, &selected, |row| projected.push(row));
        let mut expected: Vec<Row> = rows
            .iter()
            .map(|row| selected.iter().map(|&i| row[i].clone()).collect())
            .collect();
        projected.sort();
        expected.sort();
        assert_eq!(projected, expected);
        fs::remove_file(path).unwrap();
    }
}
