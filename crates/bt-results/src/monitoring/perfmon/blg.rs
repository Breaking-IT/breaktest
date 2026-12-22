//! Sequential PDH BLG v3 logs carried in ETW buffers. All offsets are relative
//! to their enclosing structure. Never cast Windows structures to native types.
use super::{Log, Result, iso};
use std::{borrow::Cow, collections::HashMap};

const BAD: &str = "Invalid or truncated PerfMon BLG";
const PROVIDER: [u8; 16] = [
    0xb3, 0x3b, 0x3f, 0x93, 0x3e, 0x94, 0x0d, 0x49, 0x9c, 0xed, 0x3c, 0xbb, 0x14, 0xc1, 0x44, 0x79,
];
fn bytes(b: &[u8], p: usize, n: usize) -> Result<&[u8]> {
    b.get(p..)
        .and_then(|b| b.get(..n))
        .ok_or_else(|| BAD.into())
}
fn u(b: &[u8], p: usize) -> Result<usize> {
    Ok(u32::from_le_bytes(bytes(b, p, 4)?.try_into().unwrap()) as usize)
}
fn q(b: &[u8], p: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(bytes(b, p, 8)?.try_into().unwrap()))
}
fn wide(b: &[u8], p: usize) -> Result<String> {
    if !p.is_multiple_of(2) {
        return Err(BAD.into());
    }
    let mut w = Vec::new();
    for x in b.get(p..).ok_or(BAD)?.as_chunks::<2>().0.iter().take(4097) {
        let x = u16::from_le_bytes([x[0], x[1]]);
        if x == 0 {
            return String::from_utf16(&w).map_err(|_| BAD.into());
        }
        w.push(x);
    }
    Err(BAD.into())
}
fn take<'a>(b: &mut &'a [u8], pos: usize, min: usize) -> Result<&'a [u8]> {
    let n = u(b, pos)?;
    if n < min {
        return Err(BAD.into());
    }
    let block = bytes(b, 0, n)?;
    *b = &b[n..];
    Ok(block)
}

// Some transferred logs have lost base64 characters in the first buffer's
// unused FF padding. Only accept a unique alignment with intact page headers
// and a matching PDH footer (checked after decoding). Never write to the log.
fn buffers(data: &[u8], size: usize) -> Result<Cow<'_, [u8]>> {
    let count = u(data, 140)?;
    if !(4096..=1048576).contains(&size) || count < 2 {
        return Err(BAD.into());
    }
    let total = size.checked_mul(count).ok_or(BAD)?;
    if total == data.len() {
        return Ok(Cow::Borrowed(&data[size..]));
    }
    let missing = total.checked_sub(data.len()).ok_or(BAD)?;
    if missing > 16 {
        return Err(BAD.into());
    }
    let start = size - missing - 1;
    let padding = data.get(u(data, 48)?..start).ok_or(BAD)?;
    if padding.len() < 64 || !padding.iter().all(|v| *v == 255) {
        return Err(BAD.into());
    }
    let mut aligned = None;
    for shift in 1..8 {
        if !(missing * 8 + shift).is_multiple_of(6) {
            continue;
        }
        let join = |w: &[u8]| (w[0] << (8 - shift)) | (w[1] >> shift);
        let source = &data[start..];
        if !source[..5]
            .windows(2)
            .map(join)
            .eq((size as u32).to_le_bytes())
        {
            continue;
        }
        let body: Vec<u8> = source.windows(2).map(join).collect();
        if body
            .chunks_exact(size)
            .all(|p| u(p, 0) == Ok(size) && p[96..112] == PROVIDER)
            && aligned.replace(body).is_some()
        {
            return Err(BAD.into());
        }
    }
    aligned.map(Cow::Owned).ok_or_else(|| BAD.into())
}

pub(super) fn decode(
    log: &mut Log,
    data: &[u8],
    start: i64,
    end: i64,
    offset: Option<i32>,
) -> Result<()> {
    let size = u(data, 0)?;
    let body = buffers(data, size)?;
    let recovered = matches!(body, Cow::Owned(_));
    // ETW trace header start is UTC. PDH events use local FILETIME.
    let offset = if let Some(minutes) = offset {
        i64::from(minutes)
    } else {
        let ticks = i128::from(q(&body, 88)?) - i128::from(q(data, 88)?);
        (ticks as f64 / 600_000_000.).round() as i64
    };
    if !(-840..=840).contains(&offset) {
        return Err("Invalid BLG UTC offset".into());
    }
    let before = log.values;
    let mut decoder = Decoder::default();
    let mut record = Vec::new();
    let mut pending = None;
    let mut stamp = 0;
    // ETW flushes per-CPU buffers independently. Calculate deltas in sample
    // order even when the last buffers contain earlier observations.
    let mut samples = std::collections::BTreeMap::new();
    let mut footer = false;
    for page in body.chunks_exact(size) {
        if u(page, 0)? != size {
            return Err(BAD.into());
        }
        let mut events = page.get(72..u(page, 48)?).ok_or(BAD)?;
        while !events.is_empty() {
            let len = u(events, 0)? & 65535;
            let event = bytes(events, 0, len)?;
            if len < 72
                || event[24..40] != PROVIDER
                || !matches!(&event[2..4], [10 | 20, 192])
                || footer
            {
                return Err(BAD.into());
            }
            events = events.get(len.next_multiple_of(8)..).ok_or(BAD)?;
            let kind = event[4];
            let part = u(event, 64)?;
            let count = u(event, 68)?;
            if part == 0
                || part > count
                || pending.is_some_and(|x| x != (kind, part, count))
                || pending.is_none() && part != 1
            {
                return Err("Invalid BLG fragment order".into());
            }
            if part == 1 {
                stamp = q(event, 16)?;
                record.clear()
            }
            record.extend_from_slice(&event[72..]);
            if part < count {
                pending = Some((kind, part + 1, count));
                continue;
            }
            pending = None;
            match kind {
                36 => decoder.titles(&record)?,
                32 if decoder.paths.is_empty() => decoder.paths = paths(&record)?,
                34 => {
                    if record.len() < 8
                        || samples.insert(stamp, std::mem::take(&mut record)).is_some()
                    {
                        return Err("Invalid or duplicate BLG sample".into());
                    }
                }
                35 => {
                    if Some(&q(&record, 0)?) != samples.keys().next()
                        || Some(&q(&record, 8)?) != samples.keys().next_back()
                        || u(&record, 16)? != samples.len()
                        || u(&record, 20)? != decoder.paths.len()
                    {
                        return Err("BLG footer does not match samples".into());
                    }
                    footer = true;
                }
                _ => return Err(format!("Unsupported BLG event {kind}")),
            }
        }
    }
    if pending.is_some() || samples.is_empty() || recovered && !footer {
        return Err(BAD.into());
    }
    let unix_ms = |stamp: u64| (stamp / 10000) as i64 - 11_644_473_600_000 - offset * 60000;
    for (stamp, record) in samples {
        let time = unix_ms(stamp);
        let inside = (start..=end).contains(&time);
        if inside {
            log.matched += 1
        } else {
            log.skipped += 1
        }
        decoder.sample(log, &record, stamp, time, inside)?;
    }
    if log.values == before {
        let utc = |s| iso(unix_ms(s));
        return Err(format!(
            "No usable BLG readings. Log {} to {}, test {} to {}. Check the UTC offset.",
            utc(decoder.first),
            utc(decoder.last),
            iso(start),
            iso(end)
        ));
    }
    if recovered {
        log.recovered += 1
    }
    Ok(())
}

struct Path {
    host: String,
    object: String,
    instance: String,
    counter: String,
    kind: usize,
    freq: u64,
}
fn paths(data: &[u8]) -> Result<Vec<Path>> {
    if u(data, 0)? != 0x6ff {
        return Err("Unsupported BLG counter header".into());
    }
    let mut rest = data.get(8..).ok_or(BAD)?;
    let mut paths = Vec::new();
    while !rest.is_empty() && !rest.iter().all(|v| *v == 0) {
        let c = take(&mut rest, 0, 52)?;
        let name = |p| {
            let n = u(c, p)?;
            if n == 0xffffffff {
                Ok(String::new())
            } else {
                wide(&c[52..], n)
            }
        };
        let host = name(28)?;
        let object = name(32)?;
        let mut instance = name(36)?;
        let parent = name(40)?;
        if !parent.is_empty() {
            instance = format!("{parent}/{instance}")
        }
        let counter = name(48)?;
        if paths.len() >= 4096 || object.is_empty() || counter.is_empty() {
            return Err(BAD.into());
        }
        paths.push(Path {
            host,
            object,
            instance,
            counter,
            kind: u(c, 12)?,
            freq: q(c, 16)?,
        });
    }
    Ok(paths)
}

// WinPerf counter types. Subtract integer ticks before converting to f64.
// https://learn.microsoft.com/en-us/windows/win32/perfctrs/calculating-counter-values
const RATE: usize = 0x10410400;
const BULK: usize = 0x10410500;
const INVERSE: usize = 0x21510500;
const TIMER: usize = 0x20510500;
const QUEUE: usize = 0x00550500;
const PRECISION: usize = 0x20570500;
const FRACTION: usize = 0x20020400;
const LARGE_FRACTION: usize = 0x20020500;
const AVERAGE_TIME: usize = 0x30020400;
const AVERAGE: usize = 0x40020500;
const ELAPSED: usize = 0x30240500;
const BASE: usize = 0x40030403;
const TIME_BASE: usize = 0x40030500;
const AVG_BASE: usize = 0x40030402;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Raw {
    kind: usize,
    value: u64,
    second: u64,
    freq: u64,
    pid: Option<u64>,
}
impl Raw {
    fn cook(self, prev: Option<Self>) -> Result<Option<f64>> {
        let Self {
            kind,
            value,
            second,
            freq,
            pid,
        } = self;
        let v = match kind {
            0 | 0x100 | 0x10000 | 0x10100 | 0x80000 | 0x80100 => value as f64,
            FRACTION | LARGE_FRACTION => 100. * value as f64 / second as f64,
            ELAPSED if value != 0 && value <= second => (second - value) as f64 / freq as f64,
            ELAPSED => return Ok(None),
            RATE | BULK | INVERSE | TIMER | QUEUE | PRECISION | AVERAGE_TIME | AVERAGE => {
                let Some(old) = prev.filter(|r| {
                    r.kind == kind
                        && r.pid == pid
                        && r.freq == freq
                        && r.value <= value
                        && r.second < second
                }) else {
                    return Ok(None);
                };
                let ratio = (value - old.value) as f64 / (second - old.second) as f64;
                match kind {
                    RATE | BULK if freq == 0 => return Ok(None),
                    RATE | BULK => ratio * freq as f64,
                    TIMER | PRECISION => 100. * ratio,
                    INVERSE => (100. * (1. - ratio)).max(0.),
                    AVERAGE_TIME => ratio / freq as f64,
                    _ => ratio,
                }
            }
            _ => return Err(format!("Unsupported BLG counter type {kind:#010x}")),
        };
        Ok(v.is_finite().then_some(v))
    }
    fn unit(self) -> Option<&'static str> {
        match self.kind {
            FRACTION | LARGE_FRACTION | INVERSE | TIMER | PRECISION => Some("%"),
            ELAPSED | AVERAGE_TIME => Some("s"),
            _ => None,
        }
    }
}

type Titles = HashMap<usize, String>;
type Sample = HashMap<String, Raw>;
#[derive(Default)]
struct Decoder {
    paths: Vec<Path>,
    names: HashMap<String, Titles>,
    previous: Sample,
    first: u64,
    last: u64,
    rows: usize,
}
impl Decoder {
    fn titles(&mut self, record: &[u8]) -> Result<()> {
        let host = wide(record, 0)?;
        let mut p = (host.encode_utf16().count() + 1) * 2;
        let titles = self.names.entry(host).or_default();
        while p < record.len() {
            let id = wide(record, p)?;
            if id.is_empty() {
                break;
            }
            p += (id.encode_utf16().count() + 1) * 2;
            let name = wide(record, p)?;
            p += (name.encode_utf16().count() + 1) * 2;
            titles.insert(id.parse().map_err(|_| BAD)?, name);
        }
        Ok(())
    }
    fn sample(
        &mut self,
        log: &mut Log,
        data: &[u8],
        stamp: u64,
        time: i64,
        inside: bool,
    ) -> Result<()> {
        if self.paths.is_empty() || bytes(data, 0, 4)? != b"BL\x03\0" || u(data, 4)? != data.len() {
            return Err(BAD.into());
        }
        if self.rows == 0 {
            self.first = stamp
        } else if stamp <= self.last {
            return Err("BLG sample timestamps are not increasing".into());
        }
        let interval = ((stamp - self.last) / 10000 + 500) / 1000;
        self.last = stamp;
        self.rows += 1;
        let mut rest = &data[8..];
        let mut missing = 0;
        let mut current = Sample::new();
        for path in &self.paths {
            let block = take(&mut rest, 4, 8)?;
            if &block[..3] != b"BL\x03" {
                return Err(BAD.into());
            }
            let mut emit = |instance: &str, name: &str, raw: Raw| -> Result<()> {
                let metric = if instance.is_empty() {
                    format!("{}\\{name}", path.object)
                } else {
                    format!("{}({instance})\\{name}", path.object)
                };
                let key = log.register(path.host.trim_start_matches('\\'), &metric, raw.unit())?;
                if let Some(old) = current.insert(key.clone(), raw) {
                    if old != raw {
                        return Err("Conflicting duplicate BLG counters".into());
                    }
                    return Ok(());
                }
                let series = log.series.get_mut(&key).unwrap();
                if self.rows == 1 {
                    series.interval = 1
                } else if self.rows == 2
                    || series.interval == 0
                    || series.interval > interval as i64
                {
                    series.interval = interval.clamp(1, 3600) as i64;
                }
                if inside {
                    if let Some(v) = raw.cook(self.previous.get(&key).copied())? {
                        log.point(&key, time, v)?
                    } else {
                        log.missing += 1
                    }
                }
                Ok(())
            };
            let compact = |p| {
                Ok::<_, String>(Raw {
                    kind: path.kind,
                    value: q(block, p)?,
                    second: q(block, p + 8)?,
                    freq: path.freq,
                    pid: None,
                })
            };
            match block[3] {
                1 if block.len() < 44 => return Err(BAD.into()),
                1 if u(block, 8)? <= 1 => emit(&path.instance, &path.counter, compact(24)?)?,
                1 => missing += usize::from(inside),
                2 => {
                    let count = u(block, 12)?;
                    if count > 4096 {
                        return Err(BAD.into());
                    }
                    for i in 0..count {
                        let p = 32 + i * 24;
                        if u(block, p + 4)? > 1 {
                            missing += usize::from(inside);
                            continue;
                        }
                        let name = wide(&block[8..], u(block, p)?)?;
                        emit(&name, &path.counter, compact(p + 8)?)?;
                    }
                }
                5 => object(
                    &block[8..],
                    path,
                    self.names
                        .get(&path.host)
                        .ok_or("Missing BLG title table")?,
                    emit,
                )?,
                kind => return Err(format!("Unsupported BLG data block {kind}")),
            }
        }
        if !rest.is_empty() {
            return Err(BAD.into());
        }
        log.missing += missing;
        self.previous = current;
        Ok(())
    }
}

struct Definition {
    id: usize,
    kind: usize,
    width: usize,
    offset: usize,
}
impl Definition {
    fn read(&self, values: &[u8]) -> Result<u64> {
        match self.width {
            4 => Ok(u(values, self.offset)? as u64),
            8 => q(values, self.offset),
            _ => Err(BAD.into()),
        }
    }
}
// PERF_DATA_BLOCK containing a PERF_OBJECT_TYPE and its definitions. A base
// definition belongs to the preceding counter, never to its own series.
fn object(
    data: &[u8],
    path: &Path,
    names: &Titles,
    mut emit: impl FnMut(&str, &str, Raw) -> Result<()>,
) -> Result<()> {
    if bytes(data, 0, 8)? != b"P\0E\0R\0F\0" || u(data, 20)? != data.len() || u(data, 28)? != 1 {
        return Err(BAD.into());
    }
    let o = data.get(u(data, 24)?..).ok_or(BAD)?;
    if u(o, 0)? != o.len() || u(o, 8)? != 64 || u(o, 32)? > 4096 {
        return Err(BAD.into());
    }
    let mut defs = o.get(64..u(o, 4)?).ok_or(BAD)?;
    let mut counters = Vec::new();
    for _ in 0..u(o, 32)? {
        let c = take(&mut defs, 0, 40)?;
        counters.push(Definition {
            id: u(c, 4)?,
            kind: u(c, 28)?,
            width: u(c, 32)?,
            offset: u(c, 36)?,
        });
    }
    if !defs.is_empty() {
        return Err(BAD.into());
    }
    let mut rest = &o[u(o, 4)?..];
    let count = u(o, 40)?;
    let single = count == 0xffffffff;
    if !single && count > 65536 {
        return Err("Too many BLG instances".into());
    }
    let mut seen = HashMap::new();
    for _ in 0..if single { 1 } else { count } {
        let mut instance = String::new();
        if !single {
            let inst = take(&mut rest, 0, 24)?;
            instance = wide(bytes(inst, u(inst, 16)?, u(inst, 20)?)?, 0)?;
        }
        let values = take(&mut rest, 0, 4)?;
        if path.instance != "*" && !path.instance.eq_ignore_ascii_case(&instance) {
            continue;
        }
        let ordinal = seen.entry(instance.clone()).or_insert(0);
        if *ordinal != 0 {
            instance.push_str(&format!("#{ordinal}"))
        }
        *ordinal += 1;
        let pid = counters
            .iter()
            .find(|c| c.id == 784)
            .map(|c| c.read(values))
            .transpose()?;
        for (i, c) in counters.iter().enumerate() {
            let kind = c.kind;
            if matches!(kind, BASE | TIME_BASE | AVG_BASE) {
                continue;
            }
            let name = names.get(&c.id).ok_or("Missing BLG counter title")?;
            if path.counter != "*" && !path.counter.eq_ignore_ascii_case(name) {
                continue;
            }
            let (second, freq) = match kind {
                RATE | BULK => (q(data, 56)?, q(data, 64)?),
                INVERSE | TIMER | QUEUE => (q(data, 72)?, 10_000_000),
                ELAPSED => (q(o, 48)?, q(o, 56)?),
                PRECISION | FRACTION | LARGE_FRACTION | AVERAGE_TIME | AVERAGE => {
                    let base = counters.get(i + 1).ok_or(BAD)?;
                    let expected = match kind {
                        PRECISION => TIME_BASE,
                        FRACTION => BASE,
                        LARGE_FRACTION => TIME_BASE,
                        _ => AVG_BASE,
                    };
                    if base.kind != expected {
                        return Err("Missing BLG counter base".into());
                    }
                    (base.read(values)?, q(data, 64)?)
                }
                _ => (0, 0),
            };
            emit(
                &instance,
                name,
                Raw {
                    kind,
                    value: c.read(values)?,
                    second,
                    freq,
                    pid,
                },
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
