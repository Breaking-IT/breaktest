//! Compare raw monitoring reads with a bounded gauge overview on the same store.
use bt_local_db::Embedded;
use bt_results::monitoring::{Store, servers};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("expected benchmark directory")?,
    );
    let run = root.join("bench");
    const STREAMS: i64 = 16;
    const SECONDS: i64 = 7200;
    if !root.exists() {
        fs::create_dir_all(&run)?;
        let store = Store::create(&run, 0)?;
        for i in 0..STREAMS {
            store.append("catalog",&[json!([0,i.to_string(),{"target":format!("host-{i}"),"table":"prometheus","source":"prometheus","instance":"","interval":1,"labels":{},"fields":[{"metric":"system_cpu_usage","column":"value","kind":"gauge","unit":""}]}])])?;
        }
        for start in (0..SECONDS).step_by(100) {
            let mut rows = Vec::new();
            for second in start..start + 100 {
                for i in 0..STREAMS {
                    rows.push(json!([
                        second * 1000,
                        i.to_string(),
                        ((second + i) % 64) as f64 / 64.
                    ]));
                }
            }
            store.append("prometheus", &rows)?;
        }
        store.seal()?;
    }
    let dir = run.join("monitoring");
    let manifest: Value = serde_json::from_slice(&fs::read(dir.join("manifest.json"))?)?;
    let name = manifest["dataset"].as_str().unwrap_or("monitoring");
    let db = Embedded::open(&dir, "a".repeat(48), true)?;
    let path = format!("/datasets/{name}/aggregate");
    let base = json!({"table":"prometheus","start":0,"end":SECONDS*1000,"group_by":["stream"],"max_points":240});
    let panels = json!([
        [["count", "*"], ["avg", "value"]],
        [["min", "value"], ["max", "value"]]
    ]);
    eprintln!("Times in ms for window, full run, aggregate, panels, separate queries");
    for i in 0..=10 {
        let start = Instant::now();
        let data = servers(&root, "bench", Some([3600., 3659.]))?;
        let window = start.elapsed();
        assert_eq!(data.len(), STREAMS as usize);
        assert!(data.iter().all(|s| s.points.len() == 60));
        let start = Instant::now();
        let full = servers(&root, "bench", None)?;
        let all = start.elapsed();
        assert_eq!(full.len(), STREAMS as usize);
        for series in &data {
            let source = full.iter().find(|f| f.machine == series.machine).unwrap();
            assert_eq!(series.points, source.points[3600..3660]);
        }
        let mut elapsed = [0.; 2];
        for index in [i % 2, 1 - i % 2] {
            let mut q = base.clone();

            if index == 0 {
                q["aggregates"] = json!([
                    ["count", "*"],
                    ["avg", "value"],
                    ["min", "value"],
                    ["max", "value"]
                ]);
            } else {
                q["panels"] = panels.clone();
            }
            let start = Instant::now();
            let response = db.admin(&path, &q)?;
            elapsed[index] = start.elapsed().as_secs_f64() * 1000.;
            let rows = response["rows"].as_array().ok_or("missing rows")?;
            let width = response["plan"]["bucket_interval"]
                .as_i64()
                .ok_or("missing interval")?;
            assert!(rows.len() <= 240 * STREAMS as usize);
            let mut total = 0;
            for r in rows {
                let t = r[0].as_i64().unwrap() / 1000;
                let id = r[1].as_str().unwrap().parse::<i64>()?;
                let values = (t..(t + width / 1000).min(SECONDS)).map(|s| (s + id) % 64);
                let n = values.clone().count() as i64;
                assert_eq!(r[2], n);
                assert_eq!(
                    r[3].as_f64(),
                    Some(values.clone().sum::<i64>() as f64 / (64 * n) as f64)
                );
                assert_eq!(
                    r[4].as_f64(),
                    Some(values.clone().min().unwrap() as f64 / 64.)
                );
                assert_eq!(r[5].as_f64(), Some(values.max().unwrap() as f64 / 64.));
                total += n;
            }
            assert_eq!(total, SECONDS * STREAMS);
            if i == 0 && index == 1 {
                eprintln!("{} rows, {width} ms buckets", rows.len());
            }
        }
        let start = Instant::now();
        let separate: Vec<_> = panels
            .as_array()
            .unwrap()
            .iter()
            .map(|measures| {
                let mut query = base.clone();
                query["aggregates"] = measures.clone();
                db.admin(&path, &query)
            })
            .collect::<Result<_, _>>()?;
        let separate_ms = start.elapsed().as_secs_f64() * 1000.;
        let left = separate[0]["rows"].as_array().unwrap();
        let right = separate[1]["rows"].as_array().unwrap();
        assert_eq!(left.len(), right.len());
        for (a, b) in left.iter().zip(right) {
            assert_eq!((&a[0], &a[1]), (&b[0], &b[1]));
        }
        if i > 0 {
            println!(
                "{:.3} {:.3} {:.3} {:.3} {separate_ms:.3}",
                window.as_secs_f64() * 1000.,
                all.as_secs_f64() * 1000.,
                elapsed[0],
                elapsed[1]
            );
        }
    }
    Ok(())
}
