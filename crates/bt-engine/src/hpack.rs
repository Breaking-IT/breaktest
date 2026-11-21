//! HPACK (RFC 7541): header compression for the lean HTTP/2 connection.
//!
//! The encoder sends names and values as plain strings (no Huffman coding: it costs CPU and
//! only saves bytes the first time, because repeated fields are indexed) and indexes what it
//! sends, so a repeated request costs a few bytes. The decoder handles everything a server
//! may send, Huffman coding included, and keeps decoded fields ready to reuse.

use http::{HeaderMap, HeaderName, HeaderValue};
use std::collections::VecDeque;
use std::sync::OnceLock;

/// The table size both sides start with, and the most this side uses or accepts.
pub const TABLE_SIZE: usize = 4096;
/// Decoded header lists larger than this are refused.
const LIST_LIMIT: usize = 256 * 1024;
/// Fields larger than this are sent without indexing, so one big cookie does not empty the table.
const INDEX_LIMIT: usize = 1024;

/// RFC 7541 Appendix A.
const STATIC: [(&str, &str); 61] = [
    (":authority", ""),
    (":method", "GET"),
    (":method", "POST"),
    (":path", "/"),
    (":path", "/index.html"),
    (":scheme", "http"),
    (":scheme", "https"),
    (":status", "200"),
    (":status", "204"),
    (":status", "206"),
    (":status", "304"),
    (":status", "400"),
    (":status", "404"),
    (":status", "500"),
    ("accept-charset", ""),
    ("accept-encoding", "gzip, deflate"),
    ("accept-language", ""),
    ("accept-ranges", ""),
    ("accept", ""),
    ("access-control-allow-origin", ""),
    ("age", ""),
    ("allow", ""),
    ("authorization", ""),
    ("cache-control", ""),
    ("content-disposition", ""),
    ("content-encoding", ""),
    ("content-language", ""),
    ("content-length", ""),
    ("content-location", ""),
    ("content-range", ""),
    ("content-type", ""),
    ("cookie", ""),
    ("date", ""),
    ("etag", ""),
    ("expect", ""),
    ("expires", ""),
    ("from", ""),
    ("host", ""),
    ("if-match", ""),
    ("if-modified-since", ""),
    ("if-none-match", ""),
    ("if-range", ""),
    ("if-unmodified-since", ""),
    ("last-modified", ""),
    ("link", ""),
    ("location", ""),
    ("max-forwards", ""),
    ("proxy-authenticate", ""),
    ("proxy-authorization", ""),
    ("range", ""),
    ("referer", ""),
    ("refresh", ""),
    ("retry-after", ""),
    ("server", ""),
    ("set-cookie", ""),
    ("strict-transport-security", ""),
    ("transfer-encoding", ""),
    ("user-agent", ""),
    ("vary", ""),
    ("via", ""),
    ("www-authenticate", ""),
];

fn entry_size(name: &[u8], value: &[u8]) -> usize {
    name.len() + value.len() + 32
}

fn encode_int(out: &mut Vec<u8>, first: u8, prefix: u8, mut value: usize) {
    let max = (1usize << prefix) - 1;
    if value < max {
        out.push(first | value as u8);
        return;
    }
    out.push(first | max as u8);
    value -= max;
    while value >= 128 {
        out.push((value % 128) as u8 | 0x80);
        value /= 128;
    }
    out.push(value as u8);
}

fn encode_str(out: &mut Vec<u8>, data: &[u8]) {
    encode_int(out, 0, 7, data.len());
    out.extend_from_slice(data);
}

/// The static entry with this name, and with this value too when there is one.
fn static_index(name: &[u8], value: &[u8]) -> Option<(usize, bool)> {
    let mut by_name = None;
    for (i, (n, v)) in STATIC.iter().enumerate() {
        if n.as_bytes() == name {
            if v.as_bytes() == value {
                return Some((i + 1, true));
            }
            by_name.get_or_insert((i + 1, false));
        } else if by_name.is_some() {
            // Entries with the same name are next to each other.
            break;
        }
    }
    by_name
}

/// A name and value as sent.
type Field = (Box<[u8]>, Box<[u8]>);

pub struct Encoder {
    /// Newest first: index 62 is the front.
    entries: VecDeque<Field>,
    size: usize,
    max: usize,
    /// A smaller table size to announce at the start of the next header block.
    announce: Option<usize>,
}

impl Default for Encoder {
    fn default() -> Self {
        Encoder {
            entries: VecDeque::new(),
            size: 0,
            max: TABLE_SIZE,
            announce: None,
        }
    }
}

impl Encoder {
    /// The server's SETTINGS_HEADER_TABLE_SIZE: the most this encoder may use.
    pub fn set_limit(&mut self, limit: usize) {
        let max = limit.min(TABLE_SIZE);
        if max != self.max {
            self.max = max;
            self.evict(0);
            self.announce = Some(self.announce.map_or(max, |a| a.min(max)));
        }
    }

    fn evict(&mut self, room: usize) {
        while self.size + room > self.max {
            let Some((n, v)) = self.entries.pop_back() else {
                break;
            };
            self.size -= entry_size(&n, &v);
        }
    }

    /// Call before the first field of a header block.
    pub fn begin(&mut self, out: &mut Vec<u8>) {
        if let Some(size) = self.announce.take() {
            if size != self.max {
                encode_int(out, 0x20, 5, size);
            }
            encode_int(out, 0x20, 5, self.max);
        }
    }

    pub fn field(&mut self, out: &mut Vec<u8>, name: &[u8], value: &[u8]) {
        let mut name_index = None;
        for (i, (n, v)) in self.entries.iter().enumerate() {
            if &**n == name {
                if &**v == value {
                    encode_int(out, 0x80, 7, 62 + i);
                    return;
                }
                name_index.get_or_insert(62 + i);
            }
        }
        match static_index(name, value) {
            Some((index, true)) => {
                encode_int(out, 0x80, 7, index);
                return;
            }
            Some((index, false)) => name_index = Some(index),
            None => {}
        }
        let size = entry_size(name, value);
        let index = size <= INDEX_LIMIT && size <= self.max;
        let (first, prefix) = if index { (0x40, 6) } else { (0x00, 4) };
        match name_index {
            Some(i) => encode_int(out, first, prefix, i),
            None => {
                out.push(first);
                encode_str(out, name);
            }
        }
        encode_str(out, value);
        if index {
            self.evict(size);
            self.entries.push_front((name.into(), value.into()));
            self.size += size;
        }
    }
}

struct Entry {
    name: Box<[u8]>,
    value: Box<[u8]>,
    /// Parsed once, cloned (cheaply) on every use; `None` for pseudo-headers.
    header: Option<(HeaderName, HeaderValue)>,
}

#[derive(Default)]
pub struct Decoder {
    entries: VecDeque<Entry>,
    size: usize,
    max: Option<usize>,
}

/// A decoded header block.
#[derive(Default)]
pub struct Block {
    pub status: Option<u16>,
    pub headers: HeaderMap,
}

fn parse(name: &[u8], value: &[u8]) -> Result<Option<(HeaderName, HeaderValue)>, String> {
    if name.first() == Some(&b':') {
        return Ok(None);
    }
    let name =
        HeaderName::from_bytes(name).map_err(|_| "the server sent an invalid header name")?;
    let value =
        HeaderValue::from_bytes(value).map_err(|_| "the server sent an invalid header value")?;
    Ok(Some((name, value)))
}

impl Decoder {
    fn max(&self) -> usize {
        self.max.unwrap_or(TABLE_SIZE)
    }

    fn evict(&mut self, room: usize) {
        while self.size + room > self.max() {
            let Some(e) = self.entries.pop_back() else {
                break;
            };
            self.size -= entry_size(&e.name, &e.value);
        }
    }

    fn insert(
        &mut self,
        name: Box<[u8]>,
        value: Box<[u8]>,
        header: Option<(HeaderName, HeaderValue)>,
    ) {
        let size = entry_size(&name, &value);
        self.evict(size);
        if size <= self.max() {
            self.entries.push_front(Entry {
                name,
                value,
                header,
            });
            self.size += size;
        } else {
            // RFC 7541 4.4: an entry larger than the table empties it.
            self.entries.clear();
            self.size = 0;
        }
    }

    pub fn decode(&mut self, mut data: &[u8]) -> Result<Block, String> {
        let mut block = Block::default();
        let mut listed = 0usize;
        let mut fields_seen = false;
        while let Some(&first) = data.first() {
            if first & 0x80 != 0 {
                let index = decode_int(&mut data, 7)?;
                fields_seen = true;
                match index {
                    0 => return Err("HPACK index 0".into()),
                    1..=61 => {
                        let (n, v) = STATIC[index - 1];
                        listed += n.len() + v.len() + 32;
                        match parse(n.as_bytes(), v.as_bytes())? {
                            Some((n, v)) => block.headers.append(n, v),
                            None if n == ":status" => {
                                block.status = Some(status(v.as_bytes())?);
                                false
                            }
                            None => false,
                        };
                    }
                    _ => {
                        let e = self
                            .entries
                            .get(index - 62)
                            .ok_or("HPACK index out of range")?;
                        listed += e.name.len() + e.value.len() + 32;
                        if let Some((name, value)) = &e.header {
                            block.headers.append(name.clone(), value.clone());
                        } else if &*e.name == b":status" {
                            block.status = Some(status(&e.value)?);
                        }
                    }
                }
            } else if first & 0xe0 == 0x20 {
                if fields_seen {
                    return Err("HPACK table size update after a field".into());
                }
                let size = decode_int(&mut data, 5)?;
                if size > TABLE_SIZE {
                    return Err("HPACK table size update above the limit".into());
                }
                self.max = Some(size);
                self.evict(0);
            } else {
                let (prefix, index) = if first & 0x40 != 0 {
                    (6, true)
                } else {
                    (4, false)
                };
                let name_index = decode_int(&mut data, prefix)?;
                fields_seen = true;
                let name: Box<[u8]> = match name_index {
                    0 => decode_str(&mut data)?.into(),
                    1..=61 => STATIC[name_index - 1].0.as_bytes().into(),
                    _ => self
                        .entries
                        .get(name_index - 62)
                        .ok_or("HPACK index out of range")?
                        .name
                        .clone(),
                };
                let value: Box<[u8]> = decode_str(&mut data)?.into();
                listed += name.len() + value.len() + 32;
                let header = parse(&name, &value)?;
                if let Some((n, v)) = &header {
                    block.headers.append(n.clone(), v.clone());
                } else if &*name == b":status" {
                    block.status = Some(status(&value)?);
                }
                if index {
                    self.insert(name, value, header);
                }
            }
            if listed > LIST_LIMIT {
                return Err("the response headers are larger than 256 KB".into());
            }
        }
        Ok(block)
    }
}

fn status(value: &[u8]) -> Result<u16, String> {
    std::str::from_utf8(value)
        .ok()
        .and_then(|s| s.parse().ok())
        .filter(|s| (100..1000).contains(s))
        .ok_or_else(|| "the server sent an invalid :status".into())
}

fn decode_int(data: &mut &[u8], prefix: u8) -> Result<usize, String> {
    let max = (1usize << prefix) - 1;
    let (&first, rest) = data.split_first().ok_or("HPACK block ends early")?;
    *data = rest;
    let mut value = (first as usize) & max;
    if value < max {
        return Ok(value);
    }
    let mut shift = 0;
    loop {
        let (&byte, rest) = data.split_first().ok_or("HPACK block ends early")?;
        *data = rest;
        value += ((byte & 0x7f) as usize) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
        shift += 7;
        if shift > 28 {
            return Err("HPACK integer too large".into());
        }
    }
}

fn decode_str(data: &mut &[u8]) -> Result<Vec<u8>, String> {
    let huffman = data.first().is_some_and(|b| b & 0x80 != 0);
    let length = decode_int(data, 7)?;
    if length > data.len() {
        return Err("HPACK block ends early".into());
    }
    let (raw, rest) = data.split_at(length);
    *data = rest;
    if huffman {
        huffman_decode(raw)
    } else {
        Ok(raw.to_vec())
    }
}

include!("hpack_huffman.rs");

/// The Huffman code as a binary tree: two children per node; a child is another node
/// (positive), a symbol (negative: -1 - byte) or missing (0).
fn tree() -> &'static [[i32; 2]] {
    static TREE: OnceLock<Vec<[i32; 2]>> = OnceLock::new();
    TREE.get_or_init(|| {
        let mut nodes = vec![[0i32; 2]];
        for symbol in 0..256 {
            let (code, length) = (CODES[symbol], LENGTHS[symbol]);
            let mut node = 0usize;
            for bit in (0..length).rev() {
                let side = ((code >> bit) & 1) as usize;
                if bit == 0 {
                    nodes[node][side] = -1 - symbol as i32;
                } else {
                    if nodes[node][side] == 0 {
                        nodes.push([0; 2]);
                        nodes[node][side] = (nodes.len() - 1) as i32;
                    }
                    node = nodes[node][side] as usize;
                }
            }
        }
        nodes
    })
}

fn huffman_decode(data: &[u8]) -> Result<Vec<u8>, String> {
    let tree = tree();
    let mut out = Vec::with_capacity(data.len() * 8 / 5);
    let mut node = 0usize;
    // Bits since the last symbol, and whether they were all ones: the only valid padding.
    let (mut pending, mut ones) = (0u32, true);
    for &byte in data {
        for bit in (0..8).rev() {
            let side = ((byte >> bit) & 1) as usize;
            let next = tree[node][side];
            pending += 1;
            ones &= side == 1;
            if next < 0 {
                out.push((-1 - next) as u8);
                node = 0;
                pending = 0;
                ones = true;
            } else if next == 0 {
                return Err("invalid Huffman code in a header".into());
            } else {
                node = next as usize;
            }
        }
    }
    if pending > 7 || !ones {
        return Err("invalid Huffman padding in a header".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn rfc7541_c4_requests_with_huffman() {
        let mut d = Decoder::default();
        d.decode(&hex("828684418cf1e3c2e5f23a6ba0ab90f4ff"))
            .unwrap();
        assert_eq!(&*d.entries[0].value, b"www.example.com");
        let b = d.decode(&hex("828684be5886a8eb10649cbf")).unwrap();
        assert_eq!(b.headers["cache-control"], "no-cache");
        let b = d
            .decode(&hex("828785bf408825a849e95ba97d7f8925a849e95bb8e8b4bf"))
            .unwrap();
        assert_eq!(b.headers["custom-key"], "custom-value");
        assert_eq!(d.size, 164);
    }

    #[test]
    fn rfc7541_c6_responses_with_eviction() {
        let mut d = Decoder {
            max: Some(256),
            ..Default::default()
        };
        let b = d.decode(&hex("488264025885aec3771a4b6196d07abe941054d444a8200595040b8166e082a62d1bff6e919d29ad171863c78f0b97c8e9ae82ae43d3")).unwrap();
        assert_eq!(b.status, Some(302));
        assert_eq!(b.headers["date"], "Mon, 21 Oct 2013 20:13:21 GMT");
        assert_eq!(b.headers["location"], "https://www.example.com");
        let b = d.decode(&hex("4883640effc1c0bf")).unwrap();
        assert_eq!(b.status, Some(307));
        assert_eq!(b.headers["cache-control"], "private");
        assert_eq!(d.size, 222);
    }

    #[test]
    fn encoder_output_round_trips_and_indexes_repeats() {
        let (mut e, mut d) = (Encoder::default(), Decoder::default());
        let fields: [(&[u8], &[u8]); 5] = [
            (b":method", b"GET"),
            (b":scheme", b"https"),
            (b":path", b"/a?b=1"),
            (b"accept-encoding", b"gzip"),
            (b"x-long", &[b'v'; 2000]),
        ];
        let mut first = Vec::new();
        for round in 0..3 {
            let mut out = Vec::new();
            e.begin(&mut out);
            for (n, v) in fields {
                e.field(&mut out, n, v);
            }
            let b = d.decode(&out).unwrap();
            assert_eq!(b.headers["accept-encoding"], "gzip");
            assert_eq!(b.headers["x-long"].len(), 2000);
            // After the first round: four one-byte indexes plus the unindexed literal (11 + 2000 bytes).
            if round == 0 {
                first = out;
            } else {
                assert!(
                    out.len() <= 2000 + 11 + 4 && out.len() < first.len(),
                    "repeat is {} bytes",
                    out.len()
                );
            }
        }
        // A smaller limit from the server is announced and respected.
        e.set_limit(0);
        let mut out = Vec::new();
        e.begin(&mut out);
        e.field(&mut out, b"accept-encoding", b"gzip");
        let b = d.decode(&out).unwrap();
        assert_eq!(b.headers["accept-encoding"], "gzip");
        assert_eq!((d.max(), d.entries.len(), e.entries.len()), (0, 0, 0));
    }

    #[test]
    fn huffman_rejects_bad_padding_and_round_trips_every_byte() {
        // Encode every byte with the table and decode it back.
        let input: Vec<u8> = (0..=255).collect();
        let (mut acc, mut bits, mut out) = (0u64, 0u32, Vec::new());
        for &b in &input {
            acc = (acc << LENGTHS[b as usize]) | CODES[b as usize] as u64;
            bits += LENGTHS[b as usize] as u32;
            while bits >= 8 {
                bits -= 8;
                out.push((acc >> bits) as u8);
            }
            acc &= (1u64 << bits) - 1;
        }
        if bits > 0 {
            out.push(((acc << (8 - bits)) | ((1 << (8 - bits)) - 1)) as u8);
        }
        assert_eq!(huffman_decode(&out).unwrap(), input);
        assert!(huffman_decode(&[0x00]).is_err()); // padding of zeros
        assert!(huffman_decode(&[0xff, 0xff]).is_err()); // more than 7 bits of padding
    }
}
