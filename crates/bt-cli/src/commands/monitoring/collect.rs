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
/// Only this group needs an explicit list. Hosts run hundreds of short-lived processes.
const PROCESS: &str = "linux_process";
// Memory-backed and image mounts say nothing about disk space.
const VIRTUAL_FILESYSTEMS: [&str; 7] = [
    "tmpfs", "devtmpfs", "ramfs", "squashfs", "efivarfs", "iso9660", "overlay",
];

/// The fixed command for the selected groups. Nothing from the project goes into it.
/// `sh -c` keeps it independent of the account's login shell.
fn script(t: &Target, discover: bool) -> String {
    let mut run = String::from(
        "exec 2>/dev/null; cat /proc/sys/kernel/random/boot_id; echo CPU; cat /proc/stat; \
         echo MEM; cat /proc/meminfo; echo NET; cat /proc/net/dev; echo DISK; cat /proc/diskstats; \
         echo LOAD; cat /proc/loadavg; echo VMSTAT; cat /proc/vmstat; \
         echo TCP; cat /proc/net/sockstat /proc/net/snmp /proc/net/netstat; ",
    );
    if discover || t.selected("linux_filesystem", "linux_filesystem") {
        // Local mounts only, because an unreachable network mount blocks df.
        // BusyBox has no -l, so limit its time instead.
        run.push_str(
            "D=$(df -PTkl); [ -n \"$D\" ] || D=$(timeout 2 df -PTk); echo DF; echo \"$D\"; ",
        );
    }
    if discover || !processes(t).is_empty() {
        // Names come from the processes, so this section is last and ends the parsing of markers.
        run.push_str(
            "echo PROC; getconf CLK_TCK || echo 100; getconf PAGESIZE || echo 4096; \
             cat /proc/[0-9]*/stat; ",
        );
    }
    format!("sh -c '{run}exit 0'")
}
fn processes(t: &Target) -> &[String] {
    match t.devices.get(PROCESS) {
        Some(names) if t.selected(PROCESS, PROCESS) => names,
        _ => &[],
    }
}

pub(super) fn poll(t: &Target, c: &Credentials, stop: &AtomicBool) -> Result<Vec<Reading>> {
    match t.source.as_str() {
        "prometheus" => prometheus(t, &fetch(t, c)?, None),
        "ssh" => linux(t, &ssh(t, c, stop, &script(t, false))?, false),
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
        if t.source != "ssh" {
            return Err("Unknown monitoring source");
        }
        let body = ssh(t, c, &AtomicBool::new(false), &script(t, true))?;
        for r in linux(t, &body, true)? {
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

fn ssh(t: &Target, c: &Credentials, stop: &AtomicBool, script: &str) -> Result<String> {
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
        .arg(script)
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
        // The kernel cuts process names at 15 bytes, even inside a character.
        Ok(()) => Ok(String::from_utf8_lossy(&body).into_owned()),
    }
}

#[derive(Default)]
struct Usage {
    ticks: u64,
    pages: u64,
    threads: u64,
    count: u64,
}
/// One `/proc/<pid>/stat` line. The name can hold spaces and parentheses.
fn process(line: &str) -> Option<(&str, Usage)> {
    let (head, rest) = line.rsplit_once(") ")?;
    let (pid, name) = head.split_once(" (")?;
    pid.parse::<u32>().ok()?;
    // The first value here is field 3 of the documented format.
    let p: Vec<_> = rest.split_ascii_whitespace().collect();
    let field = |n: usize| p.get(n - 3)?.parse::<u64>().ok();
    const KERNEL_THREAD: u64 = 0x0020_0000;
    if field(9)? & KERNEL_THREAD != 0 {
        return None;
    }
    Some((
        name,
        Usage {
            ticks: field(14)? + field(15)?,
            threads: field(20)?,
            pages: field(24)?,
            count: 1,
        },
    ))
}

fn linux(t: &Target, body: &str, discover: bool) -> Result<Vec<Reading>> {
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
        if out.len() >= MAX_STREAMS && !discover {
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
    let mut cores = 0;
    let mut memory = BTreeMap::new();
    let mut paging = BTreeMap::new();
    let mut tcp = BTreeMap::new();
    let mut header: Vec<&str> = vec![];
    let mut disks = std::collections::HashSet::new();
    let mut units = vec![];
    let mut usage: BTreeMap<&str, Usage> = BTreeMap::new();
    for line in lines {
        if section != "PROC"
            && matches!(
                line,
                "CPU" | "MEM" | "NET" | "DISK" | "LOAD" | "VMSTAT" | "TCP" | "DF" | "PROC"
            )
        {
            section = line;
            continue;
        }
        if section == "PROC" {
            // Two unit lines precede the processes.
            if units.len() < 2 {
                units.push(line.trim().parse::<u64>().ok().filter(|n| *n > 0));
            } else if let Some((name, one)) = process(line) {
                let all = usage.entry(name).or_default();
                all.ticks += one.ticks;
                all.pages += one.pages;
                all.threads += one.threads;
                all.count += 1;
            }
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
            "CPU" if p.first().is_some_and(|n| n.starts_with("cpu")) => cores += 1,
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
            "LOAD" if p.len() >= 4 => {
                let mut values: Vec<_> = p[..3]
                    .iter()
                    .map(|v| json!(v.parse::<f64>().ok()))
                    .collect();
                values.push(json!((cores > 0).then_some(cores)));
                let tasks = p[3].split_once('/').unwrap_or_default();
                for n in [tasks.0, tasks.1] {
                    values.push(json!(n.parse::<u64>().ok()));
                }
                add("linux_load", "", "", values)?
            }
            "VMSTAT" if p.len() == 2 => {
                paging.insert(p[0], p[1].parse::<u64>().ok());
            }
            // sockstat holds name and value pairs. The others pair a line of names with one of values.
            "TCP" if p.first() == Some(&"TCP:") => {
                for pair in p[1..].as_chunks::<2>().0 {
                    tcp.insert(pair[0], pair[1].parse::<u64>().ok());
                }
            }
            "TCP" if matches!(p.first(), Some(&("Tcp:" | "TcpExt:"))) => {
                if header.first() == p.first() {
                    for (name, value) in header.drain(..).zip(&p).skip(1) {
                        tcp.insert(name, value.parse::<u64>().ok());
                    }
                } else {
                    header = p;
                }
            }
            "DF" if p.len() >= 7 => {
                let mount = p[6..].join(" ");
                let sizes: Option<Vec<u64>> = p[2..5]
                    .iter()
                    .map(|v| v.parse::<u64>().ok()?.checked_mul(1024))
                    .collect();
                // Bind mounts repeat a device, and BusyBox lists each of them.
                let disk = if p[0].starts_with("/dev/") {
                    p[0].to_owned()
                } else {
                    mount.clone()
                };
                // A container's root is an overlay.
                let virtual_mount = VIRTUAL_FILESYSTEMS.contains(&p[1]) && mount != "/";
                if let Some(&[total, used, available]) = sizes.as_deref()
                    && total > 0
                    && !virtual_mount
                    && disks.insert(disk)
                {
                    // As df does, leave out the blocks reserved for root.
                    let usable = used + available;
                    let percent = (usable > 0).then_some(100.0 * used as f64 / usable as f64);
                    add(
                        "linux_filesystem",
                        "mount",
                        &mount,
                        vec![json!(percent), json!(used), json!(available), json!(total)],
                    )?
                }
            }
            _ => {}
        }
    }
    let pick = |from: &BTreeMap<&str, Option<u64>>, keys: &[&str]| -> Vec<Value> {
        keys.iter()
            .map(|key| json!(from.get(key).copied().flatten()))
            .collect()
    };
    if !memory.is_empty() {
        let keys = [
            "MemTotal:",
            "MemAvailable:",
            "MemFree:",
            "Cached:",
            "SwapTotal:",
            "SwapFree:",
        ];
        add("linux_memory", "", "", pick(&memory, &keys))?
    }
    if !paging.is_empty() {
        let keys = ["pswpin", "pswpout", "pgmajfault", "oom_kill"];
        add("linux_paging", "", "", pick(&paging, &keys))?
    }
    if !tcp.is_empty() {
        let keys = [
            "CurrEstab",
            "tw",
            "ActiveOpens",
            "PassiveOpens",
            "InSegs",
            "OutSegs",
            "RetransSegs",
            "AttemptFails",
            "EstabResets",
            "ListenOverflows",
            "ListenDrops",
        ];
        add("linux_tcp", "", "", pick(&tcp, &keys))?
    }
    // Without any process the section is incomplete, so report nothing.
    if usage.is_empty() {
        return Ok(out);
    }
    let hz = units[0].unwrap_or(100);
    let page = units[1].unwrap_or(4096);
    let names: Vec<&str> = if discover {
        usage.keys().copied().collect()
    } else {
        processes(t).iter().map(String::as_str).collect()
    };
    for name in names {
        // A selected process that is gone reads as zero, so a crash is visible.
        let gone = Usage::default();
        let u = usage.get(name).unwrap_or(&gone);
        let cpu = (u.count > 0).then(|| (u128::from(u.ticks) * 1000 / u128::from(hz)) as u64);
        add(
            PROCESS,
            "process",
            name,
            vec![
                json!(cpu),
                json!(u.pages.saturating_mul(page)),
                json!(u.threads),
                json!(u.count),
            ],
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
        let rows=linux(&t,"00000000-0000-0000-0000-000000000001\nNET\neth0: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\neth1: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\nDISK\n8 0 sda 1 2 3 4 5 6 7 8 9 10 11\n",false).unwrap();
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
        let rows=linux(&target(),"00000000-0000-0000-0000-000000000001\nCPU\ncpu 1 2 3 4 5 6 7 8 9\nMEM\nMemTotal: 42 kB\nNET\n eth0: 10 2 3 4 5 6 7 8 90 10 11 12 13 14 15 16\n",false).unwrap();
        assert_eq!(rows[0].values.len(), 8);
        assert_eq!(rows[1].values[4], 90);
        assert_eq!(rows[2].values[0], 42 * 1024);
    }
    const HOST: &str = "00000000-0000-0000-0000-000000000001
CPU
cpu 1 2 3 4 5 6 7 8 9
cpu0 1 2 3 4 5 6 7 8 9
cpu1 1 2 3 4 5 6 7 8 9
LOAD
0.52 1.25 2.00 3/80 11206
VMSTAT
pswpin 5
pswpout 6
pgmajfault 7
oom_kill 1
TCP
sockets: used 9
TCP: inuse 5 orphan 0 tw 3 alloc 8 mem 1
Ip: Forwarding DefaultTTL
Ip: 1 64
Tcp: RtoAlgorithm MaxConn ActiveOpens PassiveOpens AttemptFails EstabResets CurrEstab InSegs OutSegs RetransSegs
Tcp: 1 -1 10 20 2 4 12 1000 900 30
TcpExt: SyncookiesSent ListenOverflows ListenDrops
TcpExt: 0 8 9
DF
Filesystem Type 1024-blocks Used Available Capacity Mounted on
/dev/sda1 ext4 100 30 60 34% /
/dev/sda1 ext4 100 30 60 34% /etc/hosts
/dev/sdb1 xfs 200 50 150 25% /mnt/my data
tmpfs tmpfs 100 0 100 0% /run
overlay overlay 100 30 60 34% /var/lib/docker/merged
PROC
100
16384
1 (systemd) S 0 1 1 0 -1 4194560 1 1 1 1 10 5 0 0 20 0 1 0 1 1000 4 1
2 (kthreadd) S 0 0 0 0 -1 2129984 0 0 0 0 0 9 0 0 20 0 1 0 1 0 0 1
70 (tmux: a) (b) S 1 1 1 0 -1 4194560 1 1 1 1 1 1 0 0 20 0 1 0 1 1000 1 1
80 (java) S 1 1 1 0 -1 4194560 1 1 1 1 200 100 0 0 20 0 40 0 1 1000 10 1
81 (java) S 1 1 1 0 -1 4194560 1 1 1 1 50 50 0 0 20 0 2 0 1 1000 5 1
82 (DISK) S 1 1 1 0 -1 4194560 1 1 1 1 1 1 0 0 20 0 1 0 1 1000 1 1
83 (last) S 1 1 1 0 -1 4194560 1 1 1 1 1 1 0 0 20 0 1 0 1 1000 1 1
";
    fn find<'a>(rows: &'a [Reading], table: &str, id: &str) -> &'a Reading {
        rows.iter()
            .find(|r| r.table == table && r.labels.values().next().map_or("", String::as_str) == id)
            .unwrap()
    }
    #[test]
    fn host_health_values() {
        let rows = linux(&target(), HOST, false).unwrap();
        let values = |table, id| json!(find(&rows, table, id).values);
        assert_eq!(values("linux_load", ""), json!([0.52, 1.25, 2.0, 2, 3, 80]));
        assert_eq!(values("linux_paging", ""), json!([5, 6, 7, 1]));
        assert_eq!(
            values("linux_tcp", ""),
            json!([12, 3, 10, 20, 1000, 900, 30, 2, 4, 8, 9])
        );
        assert_eq!(
            values("linux_filesystem", "/mnt/my data"),
            json!([25.0, 51200, 153600, 204800])
        );
        let mounts = rows.iter().filter(|r| r.table == "linux_filesystem");
        assert_eq!(mounts.count(), 2);
        // Without a selection no process is recorded, even with every metric on.
        assert!(rows.iter().all(|r| r.table != PROCESS));
        for r in &rows {
            assert_eq!(r.values.len(), fields(&r.table).unwrap().len());
        }
    }
    #[test]
    fn processes_are_grouped_by_name_and_only_recorded_when_selected() {
        let mut t = target();
        t.devices
            .insert(PROCESS.into(), vec!["java".into(), "gone".into()]);
        let rows = linux(&t, HOST, false).unwrap();
        let values = |id| json!(find(&rows, PROCESS, id).values);
        assert_eq!(values("java"), json!([4000, 15 * 16384, 42, 2]));
        assert_eq!(values("gone"), json!([null, 0, 0, 0]));
        assert_eq!(rows.iter().filter(|r| r.table == PROCESS).count(), 2);

        let found = linux(&target(), HOST, true).unwrap();
        let names: Vec<_> = found
            .iter()
            .filter(|r| r.table == PROCESS)
            .map(|r| r.labels["process"].as_str())
            .collect();
        assert_eq!(names, ["DISK", "java", "last", "systemd", "tmux: a) (b"]);
    }
    #[test]
    fn the_remote_command_only_covers_selected_groups_and_never_project_text() {
        let mut t = target();
        assert!(script(&t, false).contains("df -PTkl"));
        assert!(!script(&t, false).contains("PROC"));
        assert!(script(&t, true).contains("PROC"));
        t.devices
            .insert(PROCESS.into(), vec!["java'; reboot".into()]);
        assert!(script(&t, false).contains("PROC"));
        assert!(!script(&t, false).contains("reboot"));
        t.exclude = vec![PROCESS.into(), "linux_filesystem".into()];
        assert!(!script(&t, false).contains("PROC"));
        assert!(!script(&t, false).contains("df "));
    }
}
