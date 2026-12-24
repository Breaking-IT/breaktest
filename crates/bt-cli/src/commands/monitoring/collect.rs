use super::*;
use prometheus_scraper::{
    Format, TextFormat,
    borrowed::{BucketCount, MetricValue},
    parse_payload,
};
use std::io::Write;
use tokio::io::AsyncReadExt;

const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_STREAMS: usize = 1024;
const LINUX: &str = "cat /proc/sys/kernel/random/boot_id; echo CPU; cat /proc/stat; echo MEM; cat /proc/meminfo; echo NET; cat /proc/net/dev; echo DISK; cat /proc/diskstats";

pub(super) fn poll(t: &Target, c: &Credentials, stop: &AtomicBool) -> Result<Vec<Reading>> {
    match t.source.as_str() {
        "prometheus" => prometheus(t, &fetch(t, c)?, None),
        "ssh" => linux(t, &ssh(t, c, stop)?),
        _ => Err("Unknown monitoring source"),
    }
}

fn fetch(t: &Target, c: &Credentials) -> Result<Vec<u8>> {
    let url = url::Url::parse(&t.address).map_err(|_| "Invalid URL")?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(
            "Use a plain HTTP(S) endpoint without embedded credentials or query parameters",
        );
    }
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .max_redirects(0)
            .timeout_global(Some(t.timeout()))
            .build(),
    );
    let mut req = agent
        .get(url.as_str())
        .header("Accept", "text/plain; version=0.0.4");
    if let Some(token) = &c.token {
        if url.scheme() != "https" {
            return Err("Bearer credentials require HTTPS");
        }
        req = req.header("Authorization", format!("Bearer {token}"));
    }
    let mut res = req.call().map_err(|_| "Endpoint request failed")?;
    if !res.status().is_success() {
        return Err("Endpoint returned an error");
    }
    res.body_mut()
        .with_config()
        .limit(MAX_BYTES)
        .read_to_vec()
        .map_err(|_| "Invalid or oversized response")
}

pub(crate) fn discover(t: &Target, c: &Credentials) -> Result<Value> {
    let mut names = BTreeMap::new();
    let mut devices: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if t.source == "prometheus" {
        prometheus(t, &fetch(t, c)?, Some(&mut names))?;
    } else {
        for r in poll(t, c, &AtomicBool::new(false))? {
            if let Some(id) = r.labels.values().next() {
                devices
                    .entry(r.metric.clone())
                    .or_default()
                    .push(id.clone());
            }
            *names.entry(r.metric).or_default() += 1;
        }
    }
    if names.is_empty() {
        return Err("No metrics available");
    }
    let mut result = json!(names);
    for (metric, mut ids) in devices {
        ids.sort();
        result[metric] = json!({"count":ids.len(),"devices":ids});
    }
    Ok(result)
}

fn prometheus(
    t: &Target,
    body: &[u8],
    mut discovery: Option<&mut BTreeMap<String, usize>>,
) -> Result<Vec<Reading>> {
    let mut out = Vec::new();
    let mut instance = String::new();
    for family in parse_payload(body, Format::Text(TextFormat::Prometheus)) {
        let f = family.map_err(|_| "Malformed Prometheus family")?;
        let name = f.name.as_ref();
        let unit = f.unit.as_deref().unwrap_or_else(|| {
            if name.contains("_bytes") {
                "B"
            } else if name.contains("_seconds") {
                "s"
            } else {
                ""
            }
        });
        for m in f.metric {
            let labels: BTreeMap<_, _> = m
                .label
                .into_iter()
                .map(|p| (p.name.into_owned(), p.value.into_owned()))
                .collect();
            if name == "process_start_time_seconds"
                && let MetricValue::Gauge(n) = &m.value
            {
                instance = n.as_f64().to_string()
            }
            let mut emit = |suffix: &str,
                            kind: &str,
                            value: f64,
                            extra: Option<(&str, String)>|
             -> Result<()> {
                let metric = format!("{name}{suffix}");
                // Count series without materializing readings until the user selects metrics.
                if let Some(names) = discovery.as_deref_mut() {
                    *names.entry(metric).or_default() += 1;
                    if names.len() > 8192 {
                        return Err("Too many metric names");
                    }
                    return Ok(());
                }
                if !t.selected(&metric, name) {
                    return Ok(());
                }
                if out.len() >= MAX_STREAMS {
                    return Err("Too many series. Narrow the metric selection");
                }
                let mut dimensions = labels.clone();
                if let Some((k, v)) = extra {
                    dimensions.insert(k.into(), v);
                }
                if dimensions
                    .iter()
                    .map(|(k, v)| k.len() + v.len())
                    .sum::<usize>()
                    > 4096
                {
                    return Err("Oversized labels");
                }
                out.push(Reading {
                    table: "prometheus".into(),
                    metric,
                    labels: dimensions,
                    kind: kind.into(),
                    unit: if matches!(suffix, "_count" | "_bucket") {
                        String::new()
                    } else {
                        unit.into()
                    },
                    instance: String::new(),
                    values: vec![json!(value)],
                });
                Ok(())
            };
            match m.value {
                MetricValue::Counter(c) => emit("", "counter", c.value.as_f64(), None)?,
                MetricValue::Gauge(v) => emit("", "gauge", v.as_f64(), None)?,
                MetricValue::Untyped(v) => emit("", "unknown", v.as_f64(), None)?,
                MetricValue::Summary(s) => {
                    if let Some(v) = s.sample_sum {
                        emit("_sum", "sum", v.as_f64(), None)?
                    }
                    if let Some(v) = s.sample_count {
                        emit("_count", "counter", v as f64, None)?
                    }
                    for q in s.quantile {
                        emit(
                            "",
                            "gauge",
                            q.value,
                            Some(("quantile", q.quantile.to_string())),
                        )?
                    }
                }
                MetricValue::Histogram(h) => {
                    if let Some(v) = h.sample_sum {
                        emit("_sum", "sum", v.as_f64(), None)?
                    }
                    macro_rules! buckets {
                        ($count:expr,$buckets:expr) => {{
                            if let Some(v) = $count {
                                emit("_count", "counter", v as f64, None)?
                            }
                            for b in $buckets {
                                emit(
                                    "_bucket",
                                    "counter",
                                    b.cumulative_count as f64,
                                    Some(("le", b.upper_bound.to_string())),
                                )?
                            }
                        }};
                    }
                    match h.counts {
                        BucketCount::Int {
                            sample_count,
                            buckets: bs,
                        } => buckets!(sample_count, bs),
                        BucketCount::Float {
                            sample_count,
                            buckets: bs,
                        } => buckets!(sample_count, bs),
                    }
                }
                _ => {}
            }
        }
    }
    for row in &mut out {
        row.instance = instance.clone()
    }
    Ok(out)
}

// Classify a failed password login. Output means the server accepted it.
fn password_failure(sent: bool, output: bool, stderr: &str) -> &'static str {
    if output {
        "SSH collection failed after sign-in"
    } else if stderr.contains("Permission denied") {
        PASSWORD_REJECTED
    } else if sent {
        PASSWORD_UNCONFIRMED
    } else {
        "SSH connection failed before sign-in. Check the network and known_hosts."
    }
}

// Drain a pipe to its end so ssh never blocks, keeping only the last part.
async fn tail(mut pipe: impl tokio::io::AsyncRead + Unpin, keep: &mut Vec<u8>) {
    let mut chunk = [0; 4096];
    while let Ok(n @ 1..) = pipe.read(&mut chunk).await {
        keep.extend_from_slice(&chunk[..n]);
        if keep.len() > 16384 {
            keep.drain(..keep.len() - 8192);
        }
    }
}

fn ssh(t: &Target, c: &Credentials, stop: &AtomicBool) -> Result<String> {
    let (host, port) = match t.address.split_once(':') {
        Some((host, port)) if !port.contains(':') => (
            host,
            port.parse::<u16>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or("Invalid SSH port")?,
        ),
        _ => (t.address.as_str(), 22),
    };
    if host.is_empty()
        || host.starts_with('-')
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_:".contains(&b))
    {
        return Err("Invalid SSH host");
    }
    let user = c
        .user
        .as_deref()
        .filter(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
        .ok_or("Missing SSH user")?;
    let mut cmd = tokio::process::Command::new("ssh");
    cmd.env_remove("BT_LOAD_GENERATOR_TOKEN")
        .env_remove("BT_CLOUD_TOKEN")
        .env_remove("BT_DB_TOKEN")
        .kill_on_drop(true)
        .arg("-p")
        .arg(port.to_string())
        .args([
            "-F",
            "none",
            "-T",
            "-o",
            if c.password.is_some() {
                "BatchMode=no"
            } else {
                "BatchMode=yes"
            },
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "UpdateHostKeys=no",
            "-o",
            "ForwardAgent=no",
            "-o",
            "ClearAllForwardings=yes",
        ]);
    if usize::from(c.local_identity)
        + usize::from(c.password.is_some())
        + usize::from(c.key.is_some())
        != 1
    {
        return Err("Select one SSH authentication method");
    }
    // Keep protected files alive only while OpenSSH uses them.
    let mut files = Vec::new();
    if let Some(password) = &c.password {
        if password.is_empty() {
            return Err("Missing SSH password");
        }
        cmd.args([
            "-o",
            "PreferredAuthentications=password",
            "-o",
            "NumberOfPasswordPrompts=1",
            "-o",
            "PubkeyAuthentication=no",
            "-o",
            "IdentityAgent=none",
        ]);
    } else {
        cmd.args(["-o", "PreferredAuthentications=publickey"]);
    }
    if let Some(data) = &c.key {
        let mut key = tempfile::NamedTempFile::new().map_err(|_| "SSH key unavailable")?;
        key.write_all(data.as_bytes())
            .map_err(|_| "SSH key unavailable")?;
        cmd.args(["-o", "IdentitiesOnly=yes", "-o", "IdentityAgent=none", "-i"])
            .arg(key.path());
        files.push(key);
    }
    if !c.local_identity {
        if let Some(entry) = c.known_hosts.as_deref().filter(|s| !s.trim().is_empty()) {
            let mut known = tempfile::NamedTempFile::new().map_err(|_| "Host key unavailable")?;
            writeln!(known, "{entry}").map_err(|_| "Host key unavailable")?;
            cmd.args(["-o", "GlobalKnownHostsFile=none", "-o"])
                .arg(format!("UserKnownHostsFile=\"{}\"", known.path().display()));
            files.push(known);
        } else if !t.local() || c.key.is_some() {
            return Err("Missing SSH host key");
        }
    }
    cmd.arg("-l")
        .arg(user)
        .arg(host)
        .arg(LINUX)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "SSH runtime unavailable")?;
    let sent = Arc::new(AtomicBool::new(false));
    let mut body = Vec::new();
    let mut errors = Vec::new();
    let result = rt.block_on(async {
        let run = async {
            if let Some(password) = &c.password {
                askpass::prepare(&mut cmd, password, sent.clone()).await?;
            }
            let mut child = cmd.spawn().map_err(|_| "OpenSSH unavailable")?;
            let stdout = child.stdout.take().ok_or("No SSH output")?;
            let stderr = child.stderr.take().ok_or("No SSH output")?;
            let mut stdout = stdout.take(MAX_BYTES + 1);
            let (read, ()) = tokio::join!(
                async {
                    let read = stdout.read_to_end(&mut body).await;
                    // Close the pipe, or ssh waits to send the oversized rest.
                    drop(stdout);
                    read
                },
                tail(stderr, &mut errors)
            );
            read.map_err(|_| "Invalid SSH output")?;
            if !child.wait().await.is_ok_and(|s| s.success()) {
                return Err("SSH collection failed");
            }
            Ok(())
        };
        // Leaving this block kills ssh, and the key files are removed on return.
        tokio::select! {
            result = tokio::time::timeout(t.timeout(), run) => result.map_err(|_| "SSH timed out")?,
            () = async {
                while !stop.load(Ordering::Acquire) {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            } => Err("Monitoring stopped"),
        }
    });
    drop(files);
    if body.len() > MAX_BYTES as usize {
        return Err("Oversized SSH output");
    }
    match result {
        Err(_) if c.password.is_some() => Err(password_failure(
            sent.load(Ordering::Acquire),
            !body.is_empty(),
            &String::from_utf8_lossy(&errors),
        )),
        Err(e) => Err(e),
        Ok(()) => String::from_utf8(body).map_err(|_| "Invalid SSH output"),
    }
}

fn linux(t: &Target, body: &str) -> Result<Vec<Reading>> {
    let mut lines = body.lines();
    let instance = lines
        .next()
        .filter(|s| s.len() == 36)
        .ok_or("Missing Linux boot identity")?;
    let mut out = vec![];
    let mut add = |table: &str, label: &str, id: &str, values: Vec<Value>| -> Result<()> {
        if !t.selected(table, table)
            || t.devices
                .get(table)
                .is_some_and(|ids| !ids.iter().any(|v| v == id))
        {
            return Ok(());
        }
        if out.len() >= MAX_STREAMS {
            return Err("Too many Linux devices");
        }
        let mut labels = BTreeMap::new();
        if !label.is_empty() {
            labels.insert(label.into(), id.into());
        }
        out.push(Reading {
            table: table.into(),
            metric: table.into(),
            labels,
            instance: instance.into(),
            values,
            unit: String::new(),
            kind: String::new(),
        });
        Ok(())
    };
    let mut section = "";
    let mut memory = BTreeMap::new();
    for line in lines {
        if matches!(line, "CPU" | "MEM" | "NET" | "DISK") {
            section = line;
            continue;
        }
        let p: Vec<_> = line.split_ascii_whitespace().collect();
        let nums = |idx: &[usize]| {
            idx.iter()
                .map(|i| json!(p.get(*i).and_then(|v| v.parse::<u64>().ok())))
                .collect()
        };
        match section {
            "CPU" if p.first() == Some(&"cpu") => {
                add("linux_cpu", "", "", nums(&[1, 2, 3, 4, 5, 6, 7, 8]))?
            }
            "MEM" if p.len() == 3 && p[2] == "kB" => {
                memory.insert(
                    p[0],
                    p[1].parse::<u64>().ok().and_then(|n| n.checked_mul(1024)),
                );
            }
            "NET" if p.len() >= 17 && p[0].ends_with(':') => add(
                "linux_network",
                "interface",
                p[0].trim_end_matches(':'),
                nums(&[1, 2, 3, 4, 9, 10, 11, 12]),
            )?,
            "DISK" if p.len() >= 14 => {
                add("linux_disk", "device", p[2], nums(&[3, 5, 6, 7, 9, 10, 12]))?
            }
            _ => {}
        }
    }
    if !memory.is_empty() {
        add(
            "linux_memory",
            "",
            "",
            [
                "MemTotal:",
                "MemAvailable:",
                "MemFree:",
                "Cached:",
                "SwapTotal:",
                "SwapFree:",
            ]
            .iter()
            .map(|key| json!(memory.get(key)))
            .collect(),
        )?
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn target() -> Target {
        serde_json::from_value(
            json!({"id":"app","address":"http://localhost","source":"prometheus","preset":"all"}),
        )
        .unwrap()
    }
    #[test]
    fn families() {
        let rows=prometheus(&target(),b"# TYPE x_seconds histogram\nx_seconds_bucket{le=\"1\"} 1\nx_seconds_bucket{le=\"+Inf\"} 2\nx_seconds_sum 3\nx_seconds_count 2\n# TYPE hits_total counter\nhits_total{route=\"a b\"} 10\n",None).unwrap();
        assert!(
            rows.iter()
                .any(|r| r.metric == "x_seconds_count" && r.unit.is_empty())
        );
        assert!(
            rows.iter()
                .any(|r| r.metric == "hits_total" && r.kind == "counter")
        );
    }
    #[test]
    fn discovery_counts_large_families_without_relaxing_recording_limit() {
        let body = (0..=MAX_STREAMS)
            .map(|i| {
                format!(
                    r#"x{{id="{i}"}} 1
"#
                )
            })
            .collect::<String>();
        let mut names = BTreeMap::new();
        assert!(
            prometheus(&target(), body.as_bytes(), Some(&mut names))
                .unwrap()
                .is_empty()
        );
        assert_eq!(names["x"], MAX_STREAMS + 1);
        assert!(prometheus(&target(), body.as_bytes(), None).is_err());
    }
    #[test]
    fn filter_linux_devices_before_storage() {
        let mut t = target();
        t.devices
            .insert("linux_network".into(), vec!["eth1".into()]);
        t.devices.insert("linux_disk".into(), vec![]);
        let rows=linux(&t,"00000000-0000-0000-0000-000000000001\nNET\neth0: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\neth1: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\nDISK\n8 0 sda 1 2 3 4 5 6 7 8 9 10 11\n").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].labels["interface"], "eth1");
    }
    #[test]
    fn only_a_password_the_server_saw_counts_as_a_login() {
        let denied = "u@h: Permission denied (password).";
        assert_eq!(password_failure(true, false, denied), PASSWORD_REJECTED);
        assert_eq!(password_failure(true, false, ""), PASSWORD_UNCONFIRMED);
        for safe in [
            password_failure(false, false, "ssh: connect to host h: Connection refused"),
            password_failure(true, true, "cat: /proc/diskstats: Permission denied"),
        ] {
            assert!(![PASSWORD_REJECTED, PASSWORD_UNCONFIRMED].contains(&safe));
        }
    }
    #[test]
    fn proc_values() {
        let rows=linux(&target(),"00000000-0000-0000-0000-000000000001\nCPU\ncpu 1 2 3 4 5 6 7 8 9\nMEM\nMemTotal: 42 kB\nNET\n eth0: 10 2 3 4 5 6 7 8 90 10 11 12 13 14 15 16\n").unwrap();
        assert_eq!(rows[0].values.len(), 8);
        assert_eq!(rows[1].values[4], 90);
        assert_eq!(rows[2].values[0], 42 * 1024);
    }
}
