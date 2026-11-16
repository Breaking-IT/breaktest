//! Isolated probe: existing Read wrapper versus borrowing an already-buffered response.
use std::{hint::black_box, io::Read, time::Instant};
fn main() {
    let input = std::fs::read(std::env::args().nth(1).expect("payload.gz")).unwrap();
    let mut expected = Vec::new();
    flate2::read::MultiGzDecoder::new(&input[..]).read_to_end(&mut expected).unwrap();
    for round in 0..3 {
        let modes = if round % 2 == 0 { [0, 1, 2, 3] } else { [3, 2, 1, 0] };
        for mode in modes {
            let start = Instant::now();
            for _ in 0..10000 {
                let mut output = Vec::with_capacity(if mode >= 2 { 65536 } else { 0 });
                if mode % 2 == 0 {
                    flate2::read::MultiGzDecoder::new(black_box(&input[..]))
                        .take(16 * 1024 * 1024 + 1).read_to_end(&mut output).unwrap();
                } else {
                    flate2::bufread::MultiGzDecoder::new(black_box(&input[..]))
                        .take(16 * 1024 * 1024 + 1).read_to_end(&mut output).unwrap();
                }
                assert_eq!(output, expected);
                black_box(output);
            }
            println!("round={},mode={},us={:.3}", round+1, mode, start.elapsed().as_secs_f64()*1e6/10000.0);
        }
    }
}
