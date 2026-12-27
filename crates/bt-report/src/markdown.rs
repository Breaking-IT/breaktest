//! Compact Markdown for CI job summaries. Keep the output bounded even when
//! individual thresholds expand to thousands of matching names.
use crate::Report;
use std::fmt::Write as _;

// Render user-controlled names as plain text in both headings and table cells.
// Entities preserve punctuation without introducing links, tags or extra rows.
fn label(value: &str) -> String {
    limited_label(value, 100)
}

fn limited_label(value: &str, limit: usize) -> String {
    let mut result = String::new();
    for (i, c) in value.chars().enumerate() {
        if i == limit {
            result.push('…');
            break;
        }
        if c.is_control() || c.is_whitespace() {
            result.push(' ');
        } else if c.is_ascii_punctuation() && !matches!(c, '-' | '/' | '.' | '_' | ',') {
            write!(result, "&#{};", c as u32).unwrap();
        } else {
            result.push(c);
        }
    }
    result
}

fn timestamp(ms: Option<i64>) -> String {
    ms.and_then(chrono::DateTime::from_timestamp_millis)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S%.3f UTC%:z")
                .to_string()
        })
        .unwrap_or_else(|| "—".into())
}

fn errors(out: &mut String, report: &Report) {
    let mut counts = std::collections::BTreeMap::new();
    for tick in &report.ticks {
        for (kind, &count) in &tick.error_types {
            if count != 0 {
                *counts.entry(kind).or_insert(0_u128) += u128::from(count);
            }
        }
    }
    if counts.is_empty() && report.totals.requests.errors == 0 {
        return;
    }
    out.push_str("\n### Errors by type\n\n");
    if counts.is_empty() {
        out.push_str("No error breakdown is available for this run.\n");
        return;
    }
    let mut rows: Vec<_> = counts.into_iter().collect();
    rows.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    out.push_str("| Error type | Count |\n|---|---:|\n");
    for (kind, count) in rows.iter().take(20) {
        writeln!(out, "| {} | {count} |", label(kind)).unwrap();
    }
    if rows.len() > 20 {
        let rest: u128 = rows[20..].iter().map(|(_, n)| n).sum();
        writeln!(out, "| Other ({} types) | {rest} |", rows.len() - 20).unwrap();
    }
}

fn servers(out: &mut String, report: &Report) {
    const ROWS: usize = 30;
    if report.servers.is_empty() {
        return;
    }
    out.push_str(
        "\n### Servers\n\n| Machine | Metric | Avg | P95 | Max |\n|---|---|---:|---:|---:|\n",
    );
    for s in report.servers.iter().take(ROWS) {
        let device = s
            .device
            .as_ref()
            .map_or_else(String::new, |d| format!(" › {}", label(d)));
        writeln!(
            out,
            "| {} | {}{device} | {:.2} {unit} | {:.2} {unit} | {:.2} {unit} |",
            label(&s.machine),
            s.label,
            s.statistics.avg,
            s.statistics.p95,
            s.statistics.max,
            unit = s.unit
        )
        .unwrap();
    }
    if report.servers.len() > ROWS {
        writeln!(
            out,
            "\nShowing {ROWS} of {} server metrics.",
            report.servers.len()
        )
        .unwrap();
    }
}

fn scenario(out: &mut String, report: &Report) {
    out.push_str("\n### Scenario settings\n\n");
    let Some(s) = &report.scenario else {
        out.push_str("Scenario settings were not recorded for this run.\n");
        return;
    };
    write!(
        out,
        "Profile **{}** · {} s duration limit · {} workloads",
        label(s.profile.as_deref().unwrap_or("Default")),
        s.duration_seconds,
        if s.sequence {
            "sequential"
        } else {
            "concurrent"
        }
    )
    .unwrap();
    if let Some(max) = s.max_users {
        write!(out, " · {max} VU limit").unwrap();
    }
    for (title, names) in [("Setup", &s.setup), ("Teardown", &s.teardown)] {
        if !names.is_empty() {
            write!(
                out,
                "\n\n**{title}** {}",
                limited_label(&names.join(", "), 300)
            )
            .unwrap();
        }
    }
    out.push_str("\n\n| Workload | Flow | Type | Model | Load | Pacing | VU limit | New user per iteration |\n|---|---|---|---|---|---|---:|---|\n");
    for w in s.workloads.iter().take(50) {
        writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} | {} | {} |",
            label(&w.name),
            label(&w.flow),
            if w.browser { "Browser" } else { "HTTP" },
            if w.open { "Open" } else { "Closed" },
            label(&w.load),
            label(w.pacing.as_deref().unwrap_or("—")),
            w.max_users.map_or_else(|| "—".into(), |n| n.to_string()),
            if w.new_user_each_iteration {
                "Yes"
            } else {
                "No"
            }
        )
        .unwrap();
    }
    if s.workloads.len() > 50 {
        writeln!(out, "\nShowing 50 of {} workloads.", s.workloads.len()).unwrap();
    }
}

/// Produce a GitHub-flavored Markdown summary of the full saved run.
pub fn markdown(report: &Report) -> Result<String, String> {
    let run = &report.run;
    let scale = if run.metrics_precision.as_deref() == Some("microseconds") {
        1000.0
    } else {
        1.0
    };
    let ms = |value: Option<f64>| {
        value.map_or_else(
            || "—".into(),
            |v| format!("{} ms", (v * scale).round() / scale),
        )
    };
    let r = &report.totals.requests;
    let failed = report.thresholds.iter().filter(|t| !t.passed).count();
    let mut out = format!(
        "## BreakTest · {}\n\n**{}** · {:.2} s",
        label(&run.name),
        label(&run.status.to_uppercase()),
        run.seconds
    );
    if let Some(users) = run.max_vus {
        write!(out, " · {users} peak VUs").unwrap()
    }
    for (n, title) in [
        (run.script_errors, "script errors"),
        (run.dropped_arrivals, "dropped arrivals"),
        (run.interrupted, "interrupted requests"),
    ] {
        if let Some(count) = n.filter(|n| *n > 0) {
            write!(out, " · {count} {title}").unwrap()
        }
    }
    out.push_str("\n\n| Run details | Value |\n|---|---|\n");
    if let Some(test) = &run.test {
        writeln!(out, "| Test | {} |", label(test)).unwrap();
    }
    if let Some(m) = &run.metadata {
        writeln!(out, "| BreakTest | {} |", label(&m.version)).unwrap();
        writeln!(out, "| Controller | {} {} |", label(&m.os), label(&m.arch)).unwrap();
        if let Some(n) = m.cpus {
            writeln!(out, "| Controller CPUs | {n} |").unwrap();
        }
        if let Some(n) = m.memory_bytes {
            writeln!(
                out,
                "| Controller memory | {:.1} GiB |",
                n as f64 / 1073741824.
            )
            .unwrap();
        }
        if let Some(n) = m.generators {
            writeln!(out, "| Generators | {n} |").unwrap();
        }
        if let Some(keep) = m.keep_alive {
            writeln!(out, "| Default HTTP keep-alive | {keep} |").unwrap();
        }
        if let Some(n) = m.connections_per_host {
            writeln!(out, "| Default connections per host | {n} |").unwrap();
        }
        for (title, v) in [
            ("Git HEAD", &m.git_commit),
            ("Default HTTP version", &m.http_version),
            ("TLS verification policy", &m.verify_tls),
        ] {
            if let Some(v) = v {
                writeln!(out, "| {title} | {} |", label(v)).unwrap();
            }
        }
    }
    if !run.description.is_empty() {
        writeln!(
            out,
            "| Description | {} |",
            limited_label(&run.description, 500)
        )
        .unwrap();
    }
    writeln!(out, "| Started | {} |", timestamp(run.started_ms)).unwrap();
    writeln!(out, "| Ended | {} |", timestamp(run.ended_ms)).unwrap();
    let rate = if r.count > 0 {
        format!("{:.2}%", r.errors as f64 * 100.0 / r.count as f64)
    } else {
        "—".into()
    };
    let throughput = if run.seconds > 0.0 {
        format!("{:.2}", r.count as f64 / run.seconds)
    } else {
        "—".into()
    };
    let mixed = report.series.iter().any(|(kind, _, _)| kind == "custom");
    let (count, per_second) = if mixed {
        ("Samples", "Samples/s")
    } else {
        ("Requests", "Req/s")
    };
    writeln!(
        out,
        "\n### Performance\n\n| {count} | {per_second} | Errors | Error rate | Avg | P50 | P95 | Max |\n\
        |---:|---:|---:|---:|---:|---:|---:|---:|\n\
        | {} | {} | {} | {} | {} | {} | {} | {} |\n",
        r.count,
        throughput,
        r.errors,
        rate,
        ms(r.avg),
        ms(r.p50),
        ms(r.p95),
        ms(r.max)
    )
    .unwrap();
    if mixed {
        out.push_str("Totals include custom samples. Request thresholds exclude them.\n\n");
    }
    let messages: u64 = report
        .ticks
        .iter()
        .flat_map(|t| &t.rows)
        .filter(|row| report.series.get(row.0).is_some_and(|s| s.0 == "message"))
        .map(|row| row.1)
        .sum();
    if messages > 0 {
        writeln!(
            out,
            "{messages} messages received ({:.2} msg/s)\n",
            messages as f64 / run.seconds.max(0.001)
        )
        .unwrap();
    }
    let n = report.thresholds.len();
    if n == 0 {
        out.push_str("No threshold results recorded.\n");
    } else {
        let warmup = run
            .threshold_warmup_seconds
            .map_or_else(String::new, |seconds| {
                format!("Without the warm-up: the first {seconds} s of the load.\n\n")
            });
        writeln!(
            out,
            "### Thresholds · {} of {n} passed\n\n{warmup}\
             | Result | Scope | Metric | Expected | Observed |\n\
             |---|---|---|---:|---:|",
            n - failed
        )
        .unwrap();
        let rules = &report.thresholds;
        for rule in rules
            .iter()
            .filter(|t| !t.passed)
            .chain(rules.iter().filter(|t| t.passed))
            .take(50)
        {
            let mut scope = label(&rule.scope);
            for name in [&rule.transaction, &rule.name].into_iter().flatten() {
                scope.push_str(" › ");
                scope.push_str(&label(name))
            }
            for (key, value) in &rule.tags {
                scope.push_str(&format!(" · {}={}", label(key), label(value)));
            }
            let (metric, unit) = match rule.metric.as_str() {
                "errorPct" => ("Error rate".to_owned(), "%"),
                "failedCount" => ("Failed count".to_owned(), ""),
                "droppedArrivals" => ("Dropped arrivals".to_owned(), ""),
                "peakRpm" => ("Peak RPM".to_owned(), ""),
                other => match other.strip_suffix("Ms") {
                    Some(name) => (label(&name.to_uppercase()), " ms"),
                    None => (label(other), ""),
                },
            };
            let condition = match rule.condition.as_str() {
                "<=" => "≤".into(),
                ">=" => "≥".into(),
                "<" => "&lt;".into(),
                ">" => "&gt;".into(),
                "==" => "=".into(),
                "!=" => "≠".into(),
                other => label(other),
            };
            let mut observed = rule.observed.map_or_else(
                || label(rule.reason.as_deref().unwrap_or("—")),
                |v| {
                    if unit == " ms" {
                        if v != rule.limit && ms(Some(v)) == ms(Some(rule.limit)) {
                            let sign = if v > rule.limit { "&gt;" } else { "&lt;" };
                            return format!("{sign} {} ms", rule.limit);
                        }
                        return ms(Some(v));
                    }
                    let rounded = (v * 1000.0).round() / 1000.0;
                    // Keep the distinction on a close call at the boundary.
                    let value = if rounded == rule.limit || !rounded.is_finite() {
                        v
                    } else {
                        rounded
                    };
                    format!("{value}{unit}")
                },
            );
            if let Some(count) = rule.sample_count {
                let population = match rule.metric.as_str() {
                    "p50Ms" | "p75Ms" | "p90Ms" | "p95Ms" | "p99Ms" | "peakRpm" => "successful",
                    _ => "completed",
                };
                observed.push_str(&format!(" · {count} {population} samples"));
                if let Some(minimum) = rule.limited_below {
                    observed.push_str(&format!(" · ⚠ Limited samples (below {minimum})"));
                }
            }
            writeln!(
                out,
                "| {} | {} | {metric} | {condition} {}{unit} | {observed} |",
                if rule.passed { "✅ Pass" } else { "❌ Fail" },
                scope,
                rule.limit
            )
            .unwrap()
        }
        if n > 50 {
            writeln!(
                out,
                "\nShowing 50 of {n} threshold results, failures first."
            )
            .unwrap()
        }
    }
    servers(&mut out, report);
    errors(&mut out, report);
    let rows = &report.final_statistics.transactions;
    if !rows.is_empty() {
        out.push_str("\n### Transactions\n\n| Transaction | Count | Errors | Avg | P50 | P95 | Max |\n|---|---:|---:|---:|---:|---:|---:|\n");
        for row in rows.iter().take(20) {
            writeln!(
                out,
                "| {} | {} | {} | {} | {} | {} | {} |",
                label(&row.name),
                row.count,
                row.errors,
                ms(row.avg),
                ms(row.p50),
                ms(row.p95),
                ms(row.max)
            )
            .unwrap()
        }
        if rows.len() > 20 {
            writeln!(out, "\nShowing 20 of {} transactions.", rows.len()).unwrap()
        }
    }
    if !report.generators.is_empty() {
        writeln!(out,"\n## Load generators\n\n| Generator | Location | Weight | Requests | Errors | Status |\n| --- | --- | ---: | ---: | ---: | --- |").unwrap();
        for g in &report.generators {
            writeln!(
                out,
                "| {} | {} | {} | {} | {} | {} |",
                label(&g.id),
                label(&g.location),
                g.weight,
                g.requests,
                g.errors,
                if g.lost { "Lost" } else { "Connected" }
            )
            .unwrap();
        }
    }
    scenario(&mut out, report);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incoming_messages_have_a_separate_count_and_rate() {
        let mut report = Report::default();
        report.run.seconds = 2.;
        report.series.push(("message".into(), "Push".into(), None));
        report.ticks.push(crate::Tick {
            rows: vec![(0, 7, 0, None, None, None)],
            ..Default::default()
        });
        assert!(
            markdown(&report)
                .unwrap()
                .contains("7 messages received (3.50 msg/s)")
        );
    }
    #[test]
    fn timings_follow_recorded_precision() {
        let mut report = Report::default();
        report.totals.requests.avg = Some(302.5234);
        report.run.metrics_precision = Some("milliseconds".into());
        assert!(markdown(&report).unwrap().contains("303 ms"));
        report.run.metrics_precision = Some("microseconds".into());
        assert!(markdown(&report).unwrap().contains("302.523 ms"));
    }
    #[test]
    fn errors_are_grouped_across_intervals_and_ranked() {
        let mut report = Report::default();
        for n in [2, 3] {
            report.ticks.push(crate::Tick {
                error_types: [("HTTP 503".into(), n), ("Timeout | read".into(), 1)].into(),
                ..Default::default()
            });
        }
        let text = markdown(&report).unwrap();
        assert!(text.contains("| HTTP 503 | 5 |\n| Timeout &#124; read | 2 |"));
        assert!(text.contains("Scenario settings were not recorded"));
        assert!(text.contains("| Ended | — |\n\n### Performance"));
    }
    #[test]
    fn bounded_and_failures_first_with_literal_names() {
        let mut report = Report::default();
        report.run.name = "run\n## ![x](url) | <script>".into();
        for i in 0..100 {
            report.thresholds.push(crate::Threshold {
                passed: i != 99,
                name: Some("a|b\nc".into()),
                metric: format!("metric{i}"),
                reason: Some("no matching samples".into()),
                ..Default::default()
            });
        }
        let text = markdown(&report).unwrap();
        assert!(text.contains("99 of 100 passed"));
        assert!(text.find("metric99").unwrap() < text.find("metric0").unwrap());
        assert!(!text.contains("metric98"));
        assert!(text.contains("no matching samples"));
        for bad in ["a|b", "<script>", "![x]", "\n## !"] {
            assert!(!text.contains(bad))
        }
    }
}
