//! Exercise the Studio chart reader on synthetic sealed Prometheus gauges.
use bt_results::monitoring::{Store, chart};
use serde_json::json;
use std::{fs, path::Path, time::Instant};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const ORIGIN: i64 = 1_731_234_567_891;

fn generate(root: &Path, streams: i64, seconds: i64, case: &str) -> Result<()> {
    let run = root.join("bench");
    fs::create_dir_all(&run)?;
    let store = Store::create(&run, ORIGIN)?;

    for id in 0..streams {
        let kind = if case == "counter" {
            "counter"
        } else {
            "gauge"
        };
        let descriptor = json!({
            "target": format!("host-{id}"), "table": "prometheus", "source": "prometheus",
            "instance": "", "interval": 1, "labels": {},
            "fields": [{"metric":"usage", "column":"value", "kind":kind, "unit":"B"}]
        });
        store.append("catalog", &[json!([ORIGIN, id.to_string(), descriptor])])?;
        store.append(
            "events",
            &[json!([ORIGIN,format!("host-{id}"),{"message":"Connected","available":true}])],
        )?;
    }
    if case == "outage" {
        store.append(
            "events",
            &[json!([ORIGIN+12500,"host-0",{"available":false,"message":"offline"}])],
        )?;
    }
    let mut rows = Vec::new();
    for s in 0..seconds {
        for id in 0..streams {
            if case == "gap" && id == 0 && s == 12 {
                continue;
            }
            // Include time zero, exact right edges, jitter and partial final buckets.
            let jitter = if id % 2 == 0 { 0 } else { (s * 73 + id) % 151 };
            let t = ORIGIN + s * 1000 + jitter;
            let x = if s % 137 == 0 {
                1_000_000.0
            } else {
                ((s * 23 + id) % 997) as f64 / 10.0
            };
            let value = if case == "null" && id == 0 && s == 12 {
                None
            } else {
                Some(x)
            };
            rows.push(json!([t, id.to_string(), value]));
            if rows.len() == 1000 {
                store.append("prometheus", &rows)?;
                rows.clear();
            }
        }
    }
    store.append("prometheus", &rows)?;
    store.seal()?;
    fs::write(run.join("streams.txt"), streams.to_string())?;
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let root = Path::new(&args[1]);
    if args[2] == "generate" {
        return generate(root, args[3].parse()?, args[4].parse()?, &args[5]);
    }
    let start = Instant::now();
    let width: i64 = args[3].parse()?;
    let count: i64 = fs::read_to_string(root.join("bench/streams.txt"))?.parse()?;
    let ids: Vec<_> = (0..count).map(|i| format!("prometheus/{i}")).collect();
    let view = chart(
        root,
        "bench",
        &ids,
        (args[2] == "overview" && width % 1000 == 0).then_some(width / 1000),
    )?;
    let read = start.elapsed().as_secs_f64() * 1000.;
    let payload = serde_json::to_vec(&view)?;
    let elapsed = start.elapsed().as_secs_f64() * 1000.;
    #[cfg(unix)]
    let peak = {
        let mut usage = std::mem::MaybeUninit::uninit();
        // SAFETY: getrusage initializes the struct on success.
        assert_eq!(
            unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) },
            0
        );
        unsafe { usage.assume_init() }.ru_maxrss as f64
            / if cfg!(target_os = "macos") {
                1048576.
            } else {
                1024.
            }
    };
    #[cfg(not(unix))]
    let peak = 0.;
    eprintln!("{}", json!({"read":read,"backend":elapsed,"rss":peak}));
    std::io::Write::write_all(&mut std::io::stdout().lock(), &payload)?;
    Ok(())
}
