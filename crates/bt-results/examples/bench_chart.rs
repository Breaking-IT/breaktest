//! Time Studio chart construction on a sealed bench_db history fixture.
use sha2::{Digest, Sha256};
use std::{path::PathBuf, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(std::env::args_os().nth(1).ok_or("expected history store")?);
    let cases = if let Some(seconds) = std::env::args().nth(2) {
        vec![(
            seconds.parse::<i64>()?,
            std::env::args()
                .nth(3)
                .ok_or("expected width")?
                .parse::<f64>()?,
        )]
    } else {
        vec![
            (5, 0.01),
            (600, 0.25),
            (600, 1.),
            (7200, 5.),
            (7200, 15.),
            (7200, 60.),
        ]
    };
    for (seconds, width) in cases {
        let start = Instant::now();
        let chart = bt_results::chart_window(&root, "bench", [0., seconds as f64], width)?.0;
        let ms = start.elapsed().as_secs_f64() * 1000.;
        let last = chart["ticks"].as_array().unwrap().last().unwrap();
        assert_eq!(last["requests"], seconds * 2000);
        assert_eq!(last["errors"], seconds * 20);
        let digest = Sha256::digest(serde_json::to_vec(&chart)?);
        println!("{seconds} {width} {ms:.4} {digest:x}");
    }
    Ok(())
}
