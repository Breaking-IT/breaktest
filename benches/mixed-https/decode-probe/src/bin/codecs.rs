//! Single-threaded CPU probe for decoding already-collected HTTP response bodies.
#[path = "../../../../../crates/bt-engine/src/http/content_encoding.rs"]
mod content_encoding;

use bytes::Bytes;
use content_encoding::{BODY_LIMIT, decode_one, read_limited};
use cpu_time::ProcessTime;
use std::hint::black_box;
use std::io::Write;
use std::ptr::NonNull;
use std::time::Duration;

const PAGE: &[u8] = include_bytes!("../../../results/2026-11-15-mixed-4000-drained/payload.txt");
const PAGE_GZIP: &[u8] =
    include_bytes!("../../../results/2026-11-15-mixed-4000-drained/payload.gz");
type Output = Result<Bytes, String>;
type Method = (&'static str, Box<dyn FnMut(Bytes) -> Output>);

fn gzip_size(body: &[u8]) -> Option<usize> {
    // ISIZE is advisory and applies only to the last member.
    let trailer = body.last_chunk::<4>()?;
    Some(u32::from_le_bytes(*trailer) as usize)
}

struct Libdeflate(NonNull<libdeflate_sys::libdeflate_decompressor>);

impl Libdeflate {
    fn new() -> Self {
        // The probe owns this handle and uses it sequentially on one thread.
        Self(NonNull::new(unsafe { libdeflate_sys::libdeflate_alloc_decompressor() }).unwrap())
    }

    fn decode(&mut self, body: Bytes) -> Output {
        // Bound speculative allocation even for a corrupt trailer. The engine handles
        // larger bodies, multiple members, and errors with its normal streaming decoder.
        if let Some(size) = gzip_size(&body).filter(|n| *n <= (256 * 1024).min(BODY_LIMIT)) {
            let mut out = vec![0; size];
            let (mut consumed, mut written) = (0, 0);
            // Both buffers remain live for the call; the lengths are their actual sizes.
            let status = unsafe {
                libdeflate_sys::libdeflate_gzip_decompress_ex(
                    self.0.as_ptr(),
                    body.as_ptr().cast(),
                    body.len(),
                    out.as_mut_ptr().cast(),
                    out.len(),
                    &mut consumed,
                    &mut written,
                )
            };
            if status == libdeflate_sys::libdeflate_result_LIBDEFLATE_SUCCESS
                && consumed == body.len()
                && written == size
            {
                return Ok(out.into());
            }
        }
        decode_one("gzip", body)
    }
}

impl Drop for Libdeflate {
    fn drop(&mut self) {
        unsafe { libdeflate_sys::libdeflate_free_decompressor(self.0.as_ptr()) }
    }
}

fn methods(codec: &'static str) -> Vec<Method> {
    let mut rows: Vec<Method> = vec![
        (
            "previous-engine",
            Box::new(move |b| match codec {
                "gzip" => read_limited(flate2::read::MultiGzDecoder::new(b.as_ref())),
                "br" => read_limited(brotli_previous::Decompressor::new(b.as_ref(), 4096)),
                "zstd" => read_limited(
                    zstd::stream::read::Decoder::new(b.as_ref()).map_err(|e| e.to_string())?,
                ),
                _ => unreachable!(),
            }),
        ),
        ("engine", Box::new(move |body| decode_one(codec, body))),
    ];
    match codec {
        "gzip" => {
            rows.push((
                "slice",
                Box::new(|b| read_limited(flate2::bufread::MultiGzDecoder::new(b.as_ref()))),
            ));
            let mut decoder = Libdeflate::new();
            rows.push(("libdeflate-reuse", Box::new(move |b| decoder.decode(b))));
        }
        "br" => {
            rows.push((
                "32k-input",
                Box::new(|b| {
                    read_limited(brotli_previous::Decompressor::new(b.as_ref(), 32 * 1024))
                }),
            ));
        }
        "zstd" => {
            rows.push((
                "slice",
                Box::new(|b| {
                    read_limited(
                        zstd::stream::read::Decoder::with_buffer(b.as_ref())
                            .map_err(|e| e.to_string())?,
                    )
                }),
            ));
            let mut context = zstd::zstd_safe::DCtx::create();
            rows.push((
                "slice-reuse",
                Box::new(move |b| {
                    read_limited(zstd::stream::read::Decoder::with_context(
                        b.as_ref(),
                        &mut context,
                    ))
                }),
            ));
        }
        _ => unreachable!(),
    }
    rows
}

fn compress(codec: &str, plain: &[u8]) -> Bytes {
    match codec {
        "gzip" => {
            let mut w = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            w.write_all(plain).unwrap();
            w.finish().unwrap().into()
        }
        "br" => {
            let mut out = Vec::new();
            brotli_previous::CompressorWriter::new(&mut out, 4096, 5, 22)
                .write_all(plain)
                .unwrap();
            out.into()
        }
        "zstd" => zstd::stream::encode_all(plain, 3).unwrap().into(),
        _ => unreachable!(),
    }
}

fn batch(method: &mut Method, wire: &Bytes, count: usize) -> Duration {
    let start = ProcessTime::now();
    for _ in 0..count {
        let out = (method.1)(black_box(wire.clone())).unwrap();
        drop(black_box(out));
    }
    start.elapsed()
}

fn repetitions(method: &mut Method, wire: &Bytes) -> usize {
    let mut n = 1;
    loop {
        let seconds = batch(method, wire, n).as_secs_f64();
        if seconds >= 0.008 {
            return ((n as f64 * 0.030 / seconds).round() as usize).max(1);
        }
        n *= 2;
    }
}

fn median(samples: &[f64]) -> f64 {
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    (sorted[(sorted.len() - 1) / 2] + sorted[mid]) / 2.0
}

fn run(codec: &'static str, fixture: &str, plain: &[u8], raw: bool) {
    let wire = if codec == "gzip" && fixture == "page64k" {
        Bytes::from_static(PAGE_GZIP)
    } else {
        compress(codec, plain)
    };
    let mut methods = methods(codec);
    let counts: Vec<_> = methods
        .iter_mut()
        .map(|method| {
            assert_eq!(
                (method.1)(wire.clone()).unwrap().as_ref(),
                plain,
                "{codec}/{}",
                method.0
            );
            repetitions(method, &wire)
        })
        .collect();
    let width = methods.len();
    let mut samples = vec![Vec::new(); width];
    for round in 0..2 * width {
        for step in 0..width {
            let i = if round < width {
                (round + step) % width
            } else {
                (round + width - step) % width
            };
            let cpu_us =
                batch(&mut methods[i], &wire, counts[i]).as_secs_f64() * 1e6 / counts[i] as f64;
            samples[i].push(cpu_us);
            if raw {
                eprintln!(
                    "{codec},{fixture},{},{round},{},{cpu_us:.6}",
                    methods[i].0, counts[i]
                );
            }
        }
    }
    let base = median(&samples[0]);
    for ((name, _), values) in methods.iter().zip(samples) {
        let cpu = median(&values);
        println!(
            "{codec},{fixture},{},{},{name},{cpu:.3},{:+.2}",
            plain.len(),
            wire.len(),
            100.0 * (cpu / base - 1.0)
        );
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let selection = args.next().unwrap_or_else(|| "all".into());
    let option = args.next();
    if !matches!(selection.as_str(), "all" | "gzip" | "br" | "zstd")
        || !matches!(option.as_deref(), None | Some("--raw"))
        || args.next().is_some()
    {
        eprintln!("Usage: codecs [all|gzip|br|zstd] [--raw]");
        std::process::exit(if selection == "--help" { 0 } else { 2 });
    }
    let raw = option.is_some();
    if raw {
        eprintln!("codec,fixture,method,round,decodes,cpu_us");
    }
    println!("codec,fixture,plain_bytes,wire_bytes,method,median_cpu_us,change_pct");
    let repeat = b"repeated response data\n".repeat(3000);
    let mut state = 23u32;
    let binary: Vec<u8> = (0..256 * 1024)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect();
    for codec in ["gzip", "br", "zstd"] {
        if selection == "all" || selection == codec {
            for (fixture, plain) in [
                ("small1k", &PAGE[..1024]),
                ("page64k", PAGE),
                ("repeat64k", &repeat[..65536]),
                ("binary256k", &binary),
            ] {
                run(codec, fixture, plain, raw);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_response(codec: &'static str, wire: Bytes, expected: Option<&[u8]>) {
        for (name, mut decode) in methods(codec) {
            let result = decode(wire.clone());
            assert_eq!(result.as_deref().ok(), expected, "{codec}/{name}");
        }
    }

    #[test]
    fn handles_empty_responses_and_recovers_after_bad_input() {
        for codec in ["gzip", "br", "zstd"] {
            let empty = compress(codec, b"");
            assert_response(codec, empty, Some(b""));
            let valid = compress(codec, PAGE);
            let truncated = valid.slice(..valid.len() / 2);
            for (name, mut decode) in methods(codec) {
                assert!(decode(truncated.clone()).is_err(), "{codec}/{name}");
                assert_eq!(
                    decode(valid.clone()).unwrap().as_ref(),
                    PAGE,
                    "{codec}/{name}"
                );
            }
        }
    }

    #[test]
    fn consumes_concatenated_gzip_members_and_zstd_frames() {
        for codec in ["gzip", "zstd"] {
            let mut wire = compress(codec, b"first").to_vec();
            wire.extend(compress(codec, b""));
            wire.extend(compress(codec, b"last"));
            assert_response(codec, wire.clone().into(), Some(b"firstlast"));
            wire.extend_from_slice(b"trailing junk");
            assert_response(codec, wire.into(), None);
        }
    }

    #[test]
    fn verifies_gzip_crc_and_size_including_a_later_member() {
        let wire = compress("gzip", PAGE);
        for offset in [4, 8] {
            let mut bad = wire.to_vec();
            bad[wire.len() - offset] ^= 1;
            assert_response("gzip", bad.clone().into(), None);
            let mut members = wire.to_vec();
            members.extend(bad);
            assert_response("gzip", members.into(), None);
        }
    }

    #[test]
    fn verifies_zstd_content_sizes_and_checksums() {
        let mut encoder = zstd::stream::Encoder::new(Vec::new(), 3).unwrap();
        encoder
            .set_pledged_src_size(Some(PAGE.len() as u64))
            .unwrap();
        encoder.include_checksum(true).unwrap();
        encoder.write_all(PAGE).unwrap();
        let mut wire = encoder.finish().unwrap();
        assert_eq!(
            zstd::zstd_safe::get_frame_content_size(&wire).unwrap(),
            Some(PAGE.len() as u64)
        );
        assert_response("zstd", Bytes::copy_from_slice(&wire), Some(PAGE));
        *wire.last_mut().unwrap() ^= 1;
        assert_response("zstd", wire.into(), None);
    }

    #[test]
    fn respects_zstd_window_limits_and_skippable_frames() {
        let wire = compress("zstd", PAGE);
        assert_eq!(wire[4] & 0x20, 0);
        let mut excessive_window = wire.to_vec();
        excessive_window[5] = 0xa0; // 1 GiB, above the streaming decoder's window limit.
        assert_response("zstd", excessive_window.into(), None);
        let mut prefixed = vec![0x50, 0x2a, 0x4d, 0x18, 1, 0, 0, 0, 0xff];
        prefixed.extend_from_slice(&wire);
        assert_response("zstd", prefixed.into(), Some(PAGE));
    }

    #[test]
    fn keeps_the_decoded_body_limit() {
        let body = vec![b'x'; BODY_LIMIT + 1];
        for codec in ["gzip", "br", "zstd"] {
            let valid = compress(codec, &body[..BODY_LIMIT]);
            let oversized = compress(codec, &body);
            let next = compress(codec, b"next response");
            for (name, mut decode) in methods(codec) {
                assert_eq!(
                    decode(valid.clone()).unwrap().as_ref(),
                    &body[..BODY_LIMIT],
                    "{codec}/{name}"
                );
                assert!(decode(oversized.clone()).is_err(), "{codec}/{name}");
                assert_eq!(
                    decode(next.clone()).unwrap().as_ref(),
                    b"next response",
                    "{codec}/{name}"
                );
            }
        }
    }
}
