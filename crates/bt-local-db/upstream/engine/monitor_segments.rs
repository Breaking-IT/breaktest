//! Stream monitoring partitions through the same BTC3 codec and block index as test results.
//! A segment is immutable once sealed. The tenant catalog owns atomic visibility and retention.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::io::{BufRead, BufReader, BufWriter, Seek, SeekFrom};
type Schema = Vec<(String, String)>;

fn cell(value: &Value, kind: &str) -> Result<Option<Vec<u8>>, String> {
    if value.is_null() {
        return Ok(None);
    }
    let bytes = match kind {
        "bigint" | "timestamp with time zone" => value
            .as_i64()
            .ok_or("expected integer")?
            .to_be_bytes()
            .to_vec(),
        "integer" => i32::try_from(value.as_i64().ok_or("expected integer")?)
            .map_err(|_| "integer overflow")?
            .to_be_bytes()
            .to_vec(),
        "double precision" => value
            .as_f64()
            .ok_or("expected float")?
            .to_be_bytes()
            .to_vec(),
        "boolean" => vec![u8::from(value.as_bool().ok_or("expected bool")?)],
        "bytea" => STANDARD
            .decode(value.as_str().ok_or("expected base64")?)
            .map_err(|_| "invalid base64")?,
        "text" | "numeric" => value.as_str().ok_or("expected string")?.as_bytes().to_vec(),
        _ => return Err("unknown column type".into()),
    };
    Ok(Some(bytes))
}
fn value(cell: Option<Vec<u8>>, kind: &str) -> Value {
    let Some(v) = cell else { return Value::Null };
    match kind {
        "bigint" | "timestamp with time zone" => json!(i64v(&v)),
        "integer" => json!(i32v(&v)),
        "double precision" => json!(f64::from_be_bytes(v.try_into().unwrap())),
        "boolean" => json!(v[0] != 0),
        "bytea" => json!(STANDARD.encode(v)),
        _ => Value::String(String::from_utf8(v).unwrap()),
    }
}
fn pack(root: &Path, input: impl BufRead) -> Result<(), String> {
    let mut lines = input.lines();
    let header: Value = serde_json::from_str(
        &lines
            .next()
            .ok_or("missing schema")?
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let schema: Schema =
        serde_json::from_value(header["columns"].clone()).map_err(|e| e.to_string())?;
    if schema.is_empty() || schema.len() > 64 {
        return Err("invalid schema width".into());
    }
    fs::create_dir(root).map_err(|e| e.to_string())?;
    let mut files = Files {
        shared_segments: true,
        segment: None,
        out: root.into(),
        mode: "breaktest-db".into(),
        level: 3,
        open: BTreeMap::new(),
        entries: vec![],
        schemas: BTreeMap::new(),
        blocks: vec![],
    };
    let mut fingerprint = Finger::default();
    let mut rows = Vec::new();
    let mut bytes = 0;
    for line in lines {
        let line = line.map_err(|e| e.to_string())?;
        let vals: Vec<Value> = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        if vals.len() != schema.len() {
            return Err("wrong row width".into());
        }
        let row: Row = vals
            .iter()
            .zip(&schema)
            .map(|(v, (_, k))| cell(v, k))
            .collect::<Result<_, _>>()?;
        bytes += line.len();
        fingerprint.add(&row);
        rows.push(row);
        if rows.len() >= 8192 || bytes >= 4 << 20 {
            files.write_block("rows", &rows, schema.clone());
            rows.clear();
            bytes = 0;
        }
    }
    if !rows.is_empty() {
        files.write_block("rows", &rows, schema.clone());
    }
    if !files.open.is_empty() {
        files.close("segment");
    }
    let index = files.persist_index();
    let manifest = json!({"format":"breaktest-monitor-segment-v1","columns":schema,"fingerprint":fingerprint.value(),"index":index});
    let mut marker = File::create_new(root.join("seal.json")).map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut marker, &manifest).map_err(|e| e.to_string())?;
    marker
        .sync_all()
        .and_then(|_| crate::platform::sync_directory(root))
        .map_err(|e| e.to_string())?;
    Ok(())
}
pub(super) fn blocks(
    root: &Path,
    lower: Option<i64>,
    upper: Option<i64>,
    mut visit: impl FnMut(&Schema, std::io::Take<File>) -> Result<(), String>,
) -> Result<Value, String> {
    let marker: Value =
        serde_json::from_reader(File::open(root.join("seal.json")).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    if marker["format"] != "breaktest-monitor-segment-v1" {
        return Err("invalid segment seal".into());
    }
    let schema: Schema =
        serde_json::from_value(marker["columns"].clone()).map_err(|e| e.to_string())?;
    if marker["fingerprint"]["rows"] != 0 {
        let index = &marker["index"]["streams"]["rows"];
        let data = fs::read(root.join("index-rows.json.zstd")).map_err(|e| e.to_string())?;
        if index["sha256"] != hex::encode(Sha256::digest(&data)) {
            return Err("invalid segment index checksum".into());
        }
        let blocks: Vec<Value> =
            serde_json::from_reader(zstd::Decoder::new(&data[..]).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        for b in blocks {
            if lower
                .zip(b["max_time"].as_i64())
                .is_some_and(|(l, max)| max < l)
                || upper
                    .zip(b["min_time"].as_i64())
                    .is_some_and(|(u, min)| min > u)
            {
                continue;
            }
            let name = b["file"].as_str().ok_or("invalid file name")?;
            if !name.starts_with("segment-")
                || !name.ends_with(".breaktest-db")
                || name.contains('/')
            {
                return Err("invalid segment file name".into());
            }
            let mut f = File::open(root.join(name)).map_err(|e| e.to_string())?;
            f.seek(SeekFrom::Start(
                b["offset"].as_u64().ok_or("missing offset")?,
            ))
            .map_err(|e| e.to_string())?;
            let source = f.take(b["length"].as_u64().ok_or("missing length")?);
            visit(&schema, source)?;
        }
    }
    Ok(marker["fingerprint"].clone())
}
fn scan(
    root: &Path,
    lower: Option<i64>,
    upper: Option<i64>,
    mut output: impl Write,
    mode: &str,
    projection: u128,
) -> Result<(), String> {
    let mut fingerprint = Finger::default();
    let expected = blocks(root, lower, upper, |schema, source| {
        if mode == "arrow" {
            codec::arrow_buffers(source, schema, projection, &mut output)
                .map_err(|e| e.to_string())?;
        } else {
            codec::read_stream(source, |row| {
                if mode == "verify" {
                    fingerprint.add(&row);
                } else {
                    let values: Vec<_> = row
                        .into_iter()
                        .zip(schema)
                        .map(|(v, (_, k))| value(v, k))
                        .collect();
                    serde_json::to_writer(&mut output, &values).unwrap();
                    writeln!(output).unwrap();
                }
            });
        }
        Ok(())
    })?;
    if mode == "verify" && fingerprint.value() != expected {
        return Err("segment row fingerprint mismatch".into());
    }
    Ok(())
}
pub(crate) fn run(args: &[String]) -> Result<(), String> {
    if args.first().map(String::as_str) == Some("reader") {
        let mut out = BufWriter::new(std::io::stdout().lock());
        for line in std::io::stdin().lock().lines() {
            let (directory, projection, lower, upper): (PathBuf, u64, Option<i64>, Option<i64>) =
                serde_json::from_str(&line.map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
            scan(
                &directory,
                lower,
                upper,
                &mut out,
                "arrow",
                projection as u128,
            )?;
            out.write_all(&0u32.to_le_bytes())
                .and_then(|_| out.flush())
                .map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    let root = Path::new(args.get(1).ok_or("missing segment directory")?);
    match args.first().map(String::as_str) {
        Some("pack") => pack(root, BufReader::new(std::io::stdin().lock())),
        Some("scan") | Some("arrow") | Some("verify") => scan(
            root,
            args.get(2).and_then(|v| v.parse().ok()),
            args.get(3).and_then(|v| v.parse().ok()),
            BufWriter::new(std::io::stdout().lock()),
            &args[0],
            u128::MAX,
        ),
        _ => Err("expected monitor-segment pack|scan|verify DIRECTORY".into()),
    }
}
