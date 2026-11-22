//! Decoding a response body's content codings after the transport has collected the wire body.
use bytes::Bytes;
use http::HeaderMap;
use http::header::CONTENT_ENCODING;
use std::{cell::RefCell, io::Read};

/// Largest response body kept for extractors and checks.
pub(crate) const BODY_LIMIT: usize = 16 * 1024 * 1024;

pub(super) fn read_limited(reader: impl Read) -> Result<Bytes, String> {
    read_with_capacity(reader, 0)
}

fn read_with_capacity(reader: impl Read, capacity: usize) -> Result<Bytes, String> {
    let mut out = Vec::with_capacity(capacity);
    reader
        .take(BODY_LIMIT as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| format!("compressed response is damaged: {e}"))?;
    if out.len() > BODY_LIMIT {
        return Err("decoded response exceeds the body limit".into());
    }
    Ok(Bytes::from(out))
}

// One context per decoding thread. Each returned response owns its output.
thread_local! {
    static ZSTD: RefCell<Option<zstd::bulk::Decompressor<'static>>> =
        RefCell::new(zstd::bulk::Decompressor::new().ok());
}

fn decode_zstd(body: &[u8]) -> Result<Bytes, String> {
    const MAX_BULK: usize = 256 * 1024;
    // For single-segment frames the content size bounds the window. For other
    // frames only try bulk for ordinary windows (descriptor 0x58 = 2 MiB).
    // Leave larger windows to the streaming decoder and its window limit.
    let ordinary_window = body.starts_with(&[0x28, 0xb5, 0x2f, 0xfd])
        && body.get(4).is_some_and(|flags| {
            flags & 0x20 != 0 || body.get(5).is_some_and(|window| *window <= 0x58)
        });
    if ordinary_window {
        let hint = body.len().clamp(128 * 1024, MAX_BULK);
        if let Ok(size) = zstd::zstd_safe::get_frame_content_size(body)
            && size.unwrap_or(0) <= MAX_BULK as u64
            && zstd::zstd_safe::find_frame_compressed_size(body) == Ok(body.len())
        {
            let capacity = size.map_or(hint, |n| n as usize);
            if let Some(out) =
                ZSTD.with(|ctx| ctx.borrow_mut().as_mut()?.decompress(body, capacity).ok())
            {
                // Release spare capacity before a VU retains a small response.
                return Ok(Bytes::from(out.into_boxed_slice()));
            }
        }
    }
    let reader = zstd::stream::read::Decoder::with_buffer(body)
        .map_err(|e| format!("invalid zstd response: {e}"))?;
    read_limited(reader)
}

/// Up to `limit` decoded bytes of a possibly cut-off body, for diagnostics. What decoded
/// before a damaged or truncated stream is kept; an unknown coding is returned as it is.
fn decode_prefix(encoding: &str, body: &[u8], limit: usize) -> Bytes {
    fn read(mut reader: impl Read, limit: usize) -> Bytes {
        let mut out = vec![0; limit];
        let mut filled = 0;
        while filled < limit {
            match reader.read(&mut out[filled..]) {
                Ok(0) | Err(_) => break,
                Ok(n) => filled += n,
            }
        }
        out.truncate(filled);
        Bytes::from(out)
    }
    match encoding {
        "gzip" | "x-gzip" => read(flate2::bufread::MultiGzDecoder::new(body), limit),
        "deflate" => {
            let zlib = read(flate2::read::ZlibDecoder::new(body), limit);
            if zlib.is_empty() {
                read(flate2::read::DeflateDecoder::new(body), limit)
            } else {
                zlib
            }
        }
        "br" => read(brotli::Decompressor::new(body, 4096), limit),
        "zstd" => zstd::stream::read::Decoder::with_buffer(body)
            .map(|d| read(d, limit))
            .unwrap_or_default(),
        _ => Bytes::copy_from_slice(&body[..body.len().min(limit)]),
    }
}

fn decode_one(encoding: &str, body: Bytes) -> Result<Bytes, String> {
    match encoding {
        "" | "identity" => Ok(body),
        "gzip" | "x-gzip" => {
            // ISIZE describes the last member only and is untrusted until validated.
            let capacity = body
                .last_chunk::<4>()
                .map_or(0, |n| u32::from_le_bytes(*n) as usize)
                .min(64 * 1024);
            read_with_capacity(
                flate2::bufread::MultiGzDecoder::new(body.as_ref()),
                capacity,
            )
        }
        "deflate" => read_limited(flate2::read::ZlibDecoder::new(&body[..]))
            .or_else(|_| read_limited(flate2::read::DeflateDecoder::new(&body[..]))),
        "br" => read_limited(brotli::Decompressor::new(&body[..], 4096)),
        "zstd" => decode_zstd(&body),
        other => Err(format!("unsupported response Content-Encoding: {other}")),
    }
}

/// Decodes as much of a body's start as its content codings allow, up to `limit` bytes. A
/// cut-off or damaged stream gives what decoded before the damage.
pub fn diagnostic_text(headers: &HeaderMap, raw: &[u8], limit: usize) -> Bytes {
    let encodings: Vec<String> = headers
        .get_all(CONTENT_ENCODING)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| {
            v.split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .collect::<Vec<_>>()
        })
        .collect();
    let mut body = Bytes::copy_from_slice(
        &raw[..raw.len().min(
            if encodings.iter().all(|e| e.is_empty() || e == "identity") {
                limit
            } else {
                raw.len()
            },
        )],
    );
    for encoding in encodings.iter().rev() {
        body = decode_prefix(encoding, &body, limit);
    }
    body
}

pub(super) fn decode(headers: &HeaderMap, mut body: Bytes) -> Result<Bytes, String> {
    let encodings: Vec<_> = headers
        .get_all(CONTENT_ENCODING)
        .iter()
        .map(|v| {
            v.to_str()
                .map_err(|_| "invalid Content-Encoding".to_owned())
        })
        .collect::<Result<Vec<_>, _>>()?
        .iter()
        .flat_map(|v| v.split(',').map(|s| s.trim().to_ascii_lowercase()))
        .collect();
    for encoding in encodings.iter().rev() {
        body = decode_one(encoding, body)?;
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    fn unpack(encoding: &str, data: Vec<u8>) -> Result<Bytes, String> {
        let mut h = HeaderMap::new();
        h.insert(CONTENT_ENCODING, encoding.parse().unwrap());
        decode(&h, Bytes::from(data))
    }
    fn gzip(plain: &[u8]) -> Vec<u8> {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(plain).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn a_cut_off_gzip_body_still_gives_its_start() {
        let text: Vec<u8> = (0..200_000u32)
            .flat_map(|i| format!("line {i}\n").into_bytes())
            .collect();
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(&text).unwrap();
        let gzip = encoder.finish().unwrap();
        // The transport keeps only the first wire bytes of a body for diagnostics.
        let cut = &gzip[..gzip.len().min(crate::http::DIAGNOSTIC_LIMIT)];
        let decoded = decode_prefix("gzip", cut, 64 * 1024);
        assert_eq!(decoded.len(), 64 * 1024);
        assert_eq!(&decoded[..], &text[..64 * 1024]);
        let short = decode_prefix("gzip", &gzip[..200], 64 * 1024);
        assert!(!short.is_empty() && text.starts_with(&short));
        assert_eq!(&decode_prefix("identity", b"plain", 3)[..], b"pla");
    }

    #[test]
    fn gzip_preserves_multiple_members_and_alias() {
        let mut encoded = gzip(b"first ");
        encoded.extend(gzip(b""));
        encoded.extend(gzip("Café 🦀".as_bytes()));
        for encoding in ["gzip", "x-gzip"] {
            assert_eq!(
                unpack(encoding, encoded.clone()).unwrap().as_ref(),
                "first Café 🦀".as_bytes()
            );
        }
    }

    #[test]
    fn gzip_rejects_corrupt_truncated_and_trailing_data() {
        let encoded = gzip(b"response body");
        let mut bad_crc = encoded.clone();
        let crc_at = bad_crc.len() - 8;
        bad_crc[crc_at] ^= 1;
        let mut bad_size = encoded.clone();
        let size_at = bad_size.len() - 4;
        bad_size[size_at] ^= 1;
        let mut bad_second_member = gzip(b"valid first member");
        bad_second_member.extend(&bad_crc);
        let mut trailing = encoded.clone();
        trailing.extend_from_slice(b"not another gzip member");
        for bytes in [
            bad_crc,
            bad_size,
            encoded[..encoded.len() - 1].to_vec(),
            encoded[..12].to_vec(),
            bad_second_member,
            trailing,
        ] {
            assert!(
                unpack("gzip", bytes)
                    .unwrap_err()
                    .contains("compressed response is damaged")
            );
        }
    }

    #[test]
    fn gzip_enforces_decoded_limit_across_members() {
        let at_limit = vec![b'x'; BODY_LIMIT];
        let encoded = gzip(&at_limit);
        assert_eq!(unpack("gzip", encoded.clone()).unwrap().as_ref(), at_limit);
        let mut over_limit = encoded;
        over_limit.extend(gzip(b"x"));
        assert!(
            unpack("gzip", over_limit)
                .unwrap_err()
                .contains("decoded response exceeds the body limit")
        );
        let too_large = gzip(&vec![b'x'; BODY_LIMIT + 1]);
        assert!(
            unpack("gzip", too_large)
                .unwrap_err()
                .contains("decoded response exceeds the body limit")
        );
    }

    #[test]
    fn decodes_supported_encodings_and_stacked_headers() {
        let plain = b"<html>Ticket AB00123 &amp; decoded response</html>";
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gzip.write_all(plain).unwrap();
        let gzip = gzip.finish().unwrap();
        let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        zlib.write_all(plain).unwrap();
        let mut raw = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
        raw.write_all(plain).unwrap();
        let mut br = Vec::new();
        {
            let mut writer = brotli::CompressorWriter::new(&mut br, 4096, 3, 22);
            writer.write_all(plain).unwrap();
        }
        let zstd = zstd::stream::encode_all(&plain[..], 1).unwrap();
        for (encoding, bytes) in [
            ("gzip", gzip.clone()),
            ("deflate", zlib.finish().unwrap()),
            ("deflate", raw.finish().unwrap()),
            ("br", br),
            ("zstd", zstd),
        ] {
            assert_eq!(&unpack(encoding, bytes).unwrap()[..], plain, "{encoding}");
        }
        let mut stacked = Vec::new();
        {
            let mut writer = brotli::CompressorWriter::new(&mut stacked, 4096, 3, 22);
            writer.write_all(&gzip).unwrap();
        }
        assert_eq!(&unpack("gzip, br", stacked).unwrap()[..], plain);
        assert!(
            unpack("unsupported", vec![1])
                .unwrap_err()
                .contains("unsupported")
        );
        assert!(unpack("gzip", vec![1, 2, 3]).is_err());
    }
}
