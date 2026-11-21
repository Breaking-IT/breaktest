//! Incremental EventSource framing shared by the sampler and recording proxy.
use flate2::write::{MultiGzDecoder, ZlibDecoder};
use std::io::{self, Write};

/// Bounds shared by the recording proxy's event trail and each live receive queue.
pub const QUEUE_EVENTS: usize = 4096;
pub const QUEUE_BYTES: usize = 8 * 1024 * 1024;
pub const DEFAULT_EVENT_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub name: String,
    pub id: String,
    pub data: String,
}

pub fn is_event_stream(content_type: &str) -> bool {
    content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .eq_ignore_ascii_case("text/event-stream")
}

pub struct Parser<F> {
    emit: F,
    limit: usize,
    first: bool,
    cr: bool,
    line: Vec<u8>,
    data: String,
    name: String,
    id: String,
}

impl<F: FnMut(Event)> Parser<F> {
    fn end_line(&mut self) {
        let line = String::from_utf8_lossy(&self.line);
        let line = if std::mem::take(&mut self.first) {
            line.strip_prefix('\u{feff}').unwrap_or(&line)
        } else {
            &line
        };
        if line.is_empty() {
            let name = std::mem::take(&mut self.name);
            if self.data.pop().is_some() {
                (self.emit)(Event {
                    name: if name.is_empty() {
                        "message".into()
                    } else {
                        name
                    },
                    id: self.id.clone(),
                    data: std::mem::take(&mut self.data),
                });
            }
        } else {
            let (field, value) = line.split_once(':').unwrap_or((line, ""));
            let value = value.strip_prefix(' ').unwrap_or(value);
            match field {
                "data" => {
                    self.data.push_str(value);
                    self.data.push('\n');
                }
                "event" => self.name = value.into(),
                "id" if !value.contains('\0') => self.id = value.into(),
                _ => {}
            }
        }
        self.line.clear();
    }
}

impl<F: FnMut(Event)> Write for Parser<F> {
    fn write(&mut self, input: &[u8]) -> io::Result<usize> {
        let mut bytes = input;
        while !bytes.is_empty() {
            if std::mem::take(&mut self.cr) && bytes[0] == b'\n' {
                bytes = &bytes[1..];
                continue;
            }
            let n = bytes
                .iter()
                .position(|&b| b == b'\n' || b == b'\r')
                .unwrap_or(bytes.len());
            if self.line.len() + n + self.name.len() + self.id.len() + self.data.len() > self.limit
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "SSE event exceeds configured byte limit",
                ));
            }
            self.line.extend_from_slice(&bytes[..n]);
            bytes = &bytes[n..];
            if let Some((&end, rest)) = bytes.split_first() {
                self.cr = end == b'\r';
                self.end_line();
                bytes = rest;
            }
        }
        Ok(input.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub enum Decoder<F: FnMut(Event)> {
    Identity(Parser<F>),
    Gzip(MultiGzDecoder<Parser<F>>),
    Deflate(ZlibDecoder<Parser<F>>),
}

impl<F: FnMut(Event)> Decoder<F> {
    pub fn new(encoding: &str, limit: usize, emit: F) -> io::Result<Self> {
        let parser = Parser {
            emit,
            limit,
            first: true,
            cr: false,
            line: Vec::new(),
            data: String::new(),
            name: String::new(),
            id: String::new(),
        };
        match encoding.trim().to_ascii_lowercase().as_str() {
            "" | "identity" => Ok(Self::Identity(parser)),
            "gzip" | "x-gzip" => Ok(Self::Gzip(MultiGzDecoder::new(parser))),
            "deflate" => Ok(Self::Deflate(ZlibDecoder::new(parser))),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unsupported SSE content encoding {encoding}"),
            )),
        }
    }
    pub fn feed(&mut self, bytes: &[u8]) -> io::Result<()> {
        match self {
            Self::Identity(p) => p.write_all(bytes),
            Self::Gzip(p) => {
                p.write_all(bytes)?;
                p.flush()
            }
            Self::Deflate(p) => {
                p.write_all(bytes)?;
                p.flush()
            }
        }
    }
    pub fn finish(&mut self) -> io::Result<()> {
        match self {
            Self::Identity(_) => Ok(()),
            Self::Gzip(p) => p.try_finish(),
            Self::Deflate(p) => p.try_finish(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_gzip_flush_dispatches_before_the_next_write_or_eof() {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(b"data: first\n\n").unwrap();
        encoder.flush().unwrap();
        let events = std::cell::RefCell::new(Vec::new());
        let mut decoder = Decoder::new("gzip", 1024, |e| events.borrow_mut().push(e)).unwrap();
        decoder.feed(encoder.get_ref()).unwrap();
        assert_eq!(events.borrow()[0].data, "first");
    }

    #[test]
    fn consecutive_gzip_members_preserve_the_event_stream_across_chunk_boundaries() {
        let gzip = |data: &[u8]| {
            let mut encoder =
                flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            encoder.write_all(data).unwrap();
            encoder.finish().unwrap()
        };
        let bytes = [
            gzip(b"id: 7\ndata: first\n\nevent: quote\ndata: second"),
            gzip(b" line\n\n"),
        ]
        .concat();
        for chunk in 1..=bytes.len() {
            let mut events = Vec::new();
            let mut decoder = Decoder::new("gzip", 1024, |event| events.push(event)).unwrap();
            for part in bytes.chunks(chunk) {
                decoder.feed(part).unwrap();
            }
            decoder.finish().unwrap();
            drop(decoder);
            assert_eq!(
                events,
                [
                    Event {
                        name: "message".into(),
                        id: "7".into(),
                        data: "first".into()
                    },
                    Event {
                        name: "quote".into(),
                        id: "7".into(),
                        data: "second line".into()
                    },
                ],
                "chunk size {chunk}"
            );
        }
    }

    #[test]
    fn heartbeats_do_not_accumulate_and_oversize_events_fail() {
        let mut parser = Decoder::new("", 32, |_| panic!("no complete event")).unwrap();
        for _ in 0..1000 {
            parser.feed(b": heartbeat\n").unwrap();
        }
        assert!(
            parser
                .feed(b"data: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
                .is_err()
        );
    }

    #[test]
    fn every_chunk_boundary_preserves_utf8_lines_and_event_ids() {
        let input = "\u{feff}: hello\r\nid: α\nevent: quote\rdata: €\r\ndata: two\r\rdata:\n\nid: bad\0id\ndata: final\n\nincomplete";
        for chunk in 1..=input.len() {
            let mut events = Vec::new();
            let mut decoder = Decoder::new("", 1024, |e| events.push(e)).unwrap();
            for bytes in input.as_bytes().chunks(chunk) {
                decoder.feed(bytes).unwrap();
            }
            decoder.finish().unwrap();
            drop(decoder);
            assert_eq!(
                events
                    .iter()
                    .map(|e| (e.name.as_str(), e.id.as_str(), e.data.as_str()))
                    .collect::<Vec<_>>(),
                [
                    ("quote", "α", "€\ntwo"),
                    ("message", "α", ""),
                    ("message", "α", "final")
                ]
            );
        }
    }
}
