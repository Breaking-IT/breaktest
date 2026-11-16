use std::{hint::black_box, io::Read, time::Instant};
fn main() {
    let path = std::env::args().nth(1).expect("payload.gz");
    let input = std::fs::read(path).unwrap();
    let mut expected = Vec::new();
    flate2::read::MultiGzDecoder::new(&input[..]).read_to_end(&mut expected).unwrap();
    let n = 10000;
    for round in 0..3 {
        for cap in if round % 2 == 0 { [0, 65536, 131072] } else { [131072, 65536, 0] } {
            let start = Instant::now();
            for _ in 0..n {
                let mut out = Vec::with_capacity(cap);
                flate2::read::MultiGzDecoder::new(black_box(&input[..]))
                    .take(8 * 1024 * 1024 + 1).read_to_end(&mut out).unwrap();
                assert_eq!(out, expected);
                black_box(out);
            }
            println!("decode,round={},capacity={},us={:.3}", round+1, cap, start.elapsed().as_secs_f64()*1e6/n as f64);
        }
        for mode in 0..3 {
            let start = Instant::now();
            for _ in 0..n*10 {
                match mode {
                    0 => { black_box(String::from_utf8_lossy(black_box(&expected))); },
                    1 => { black_box(std::str::from_utf8(black_box(&expected)).unwrap()); },
                    _ => { black_box(simdutf8::basic::from_utf8(black_box(&expected)).unwrap()); },
                }
            }
            println!("utf8,round={},mode={},us={:.3}", round+1, mode, start.elapsed().as_secs_f64()*1e6/(n*10) as f64);
        }
    }
}
