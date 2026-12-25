//! Pass/fail limits on server metrics: `limits` in `monitoring.json`, checked when a run ends.
use super::{METRICS, ServerSeries, Statistics};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const COMPARISONS: [(&str, &str, fn(f64, f64) -> bool); 4] = [
    ("lt", "<", |a, b| a < b),
    ("lte", "<=", |a, b| a <= b),
    ("gt", ">", |a, b| a > b),
    ("gte", ">=", |a, b| a >= b),
];

/// The limits of a test, read apart from the machines: a mistake in the settings must fail
/// them, not leave them out.
pub fn of(settings: &[u8], test: &str) -> Vec<Value> {
    match serde_json::from_slice::<Value>(settings) {
        Ok(settings) => match settings["limits"].get(test) {
            None => vec![],
            Some(Value::Array(rules)) => rules.clone(),
            Some(other) => vec![other.clone()],
        },
        Err(_) if String::from_utf8_lossy(settings).contains("\"limits\"") => {
            vec![json!({"machine":"monitoring.json","metric":"limits"})]
        }
        Err(_) => vec![],
    }
}

/// Checks the limits of a test. A limit without a device applies to each device by itself.
/// One that cannot be checked fails, as a threshold without samples does.
pub fn evaluate(
    limits: &[Value],
    configured: Option<&BTreeSet<String>>,
    selected: &BTreeSet<String>,
    servers: &[ServerSeries],
) -> Vec<Value> {
    let mut results = Vec::new();
    for rule in limits {
        let text = |key: &str| rule[key].as_str().unwrap_or_default();
        let (machine, metric) = (text("machine"), text("metric"));
        // A machine switched off for this test takes its limits along. An unknown one is a typo.
        let exists = configured.is_some_and(|c| c.contains(machine));
        if exists && !selected.contains(machine) {
            continue;
        }
        let known = METRICS.iter().find(|m| m.name == metric);
        let statistic = rule
            .get("statistic")
            .map_or(Some("avg"), Value::as_str)
            .and_then(|name| Some((name, Statistics::default().named(name)?.0)));
        let mut comparisons = COMPARISONS.iter().filter(|c| rule.get(c.0).is_some());
        let comparison = comparisons
            .next()
            .and_then(|c| Some((c, rule[c.0].as_f64()?)))
            .filter(|_| comparisons.next().is_none());
        let device = rule.get("device").map(|d| d.as_str().unwrap_or_default());
        let verdict = |device: Option<&str>, observed: Option<f64>, reason: Option<&str>| {
            let (condition, limit, holds) = comparison.map_or(("<=", None, None), |(c, limit)| {
                (c.1, Some(limit), Some(c.2))
            });
            let name = known.map_or_else(
                || metric.to_owned(),
                |m| {
                    let statistic = statistic.map_or("Average", |s| s.1);
                    let unit = match m.unit {
                        "" => String::new(),
                        unit => format!(" ({unit})"),
                    };
                    format!("{statistic} {}{unit}", m.label)
                },
            );
            let mut result = json!({
                "scope":"server",
                "name":device.map_or_else(|| machine.to_owned(), |d| format!("{machine} › {d}")),
                "metric":name,"condition":condition,"limit":limit.unwrap_or_default(),
                "observed":observed,
                "passed":reason.is_none()
                    && observed.zip(limit).zip(holds).is_some_and(|((a, b), holds)| holds(a, b)),
            });
            if let Some(reason) = reason {
                result["reason"] = json!(reason);
            }
            result
        };
        let invalid = if configured.is_none() {
            Some("invalid monitoring.json")
        } else if !exists {
            Some("unknown machine")
        } else if known.is_none() {
            Some("unknown metric")
        } else if statistic.is_none() || comparison.is_none() || device == Some("") {
            Some("invalid limit")
        } else {
            None
        };
        if invalid.is_some() {
            results.push(verdict(device, None, invalid));
            continue;
        }
        let mut matches = servers
            .iter()
            .filter(|s| {
                s.machine == machine
                    && s.metric == metric
                    && (device.is_none() || s.device.as_deref() == device)
            })
            .peekable();
        if matches.peek().is_none() {
            results.push(verdict(device, None, Some("no monitoring data")));
        }
        for s in matches {
            let observed = statistic.and_then(|(name, _)| Some(s.statistics.named(name)?.1));
            results.push(verdict(s.device.as_deref(), observed, None));
        }
    }
    results
}

/// One line for the log and the terminal.
pub fn describe(result: &Value) -> String {
    let text = |key: &str| result[key].as_str().unwrap_or_default();
    let observed = match result["observed"].as_f64() {
        Some(n) => format!("{}", (n * 1000.).round() / 1000.),
        None => text("reason").to_owned(),
    };
    format!(
        "Limit {}: {} · {} (observed {observed}, required {} {})",
        if result["passed"] == true {
            "PASS"
        } else {
            "FAIL"
        },
        text("name"),
        text("metric"),
        text("condition"),
        result["limit"]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_apply_per_device_and_fail_without_data() {
        let series = |metric: &'static str, device: Option<&str>, avg, max| ServerSeries {
            machine: "web".into(),
            metric,
            label: "",
            device: device.map(str::to_owned),
            unit: "%",
            statistics: Statistics {
                avg,
                max,
                p95: max - 1.,
                ..Default::default()
            },
            interval: 5,
            points: vec![],
        };
        let servers = [
            series("cpu", None, 47.9, 99.1),
            series("diskSpace", Some("/"), 50., 51.),
            series("diskSpace", Some("/data"), 91., 92.),
        ];
        let limits = json!([
            {"machine":"web","metric":"cpu","lte":80},
            {"machine":"web","metric":"cpu","statistic":"max","lt":90},
            {"machine":"web","metric":"diskSpace","lte":90},
            {"machine":"web","metric":"diskSpace","device":"/data","gte":90},
            {"machine":"web","metric":"memory","lte":80},
            {"machine":"off","metric":"cpu","lte":80},
            {"machine":"wbe","metric":"cpu","lte":80},
            {"machine":"web","metric":"cpus","lte":80},
            {"machine":"web","metric":"cpu","lte":80,"gte":1},
            {"machine":"web","metric":"cpu","statistic":"p42","lte":80},
            {"machine":"web","metric":"cpu"},
            {"machine":"web","metric":"cpu","statistic":"p95","lte":98.5},
        ]);
        let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect();
        let results = evaluate(
            limits.as_array().unwrap(),
            Some(&names(&["web", "off"])),
            &names(&["web"]),
            &servers,
        );
        let rows: Vec<_> = results
            .iter()
            .map(|r| {
                (
                    r["name"].as_str().unwrap(),
                    r["passed"].as_bool().unwrap(),
                    r["reason"].as_str().unwrap_or_default(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("web", true, ""),
                ("web", false, ""),
                ("web › /", true, ""),
                ("web › /data", false, ""),
                ("web › /data", true, ""),
                ("web", false, "no monitoring data"),
                ("wbe", false, "unknown machine"),
                ("web", false, "unknown metric"),
                ("web", false, "invalid limit"),
                ("web", false, "invalid limit"),
                ("web", false, "invalid limit"),
                ("web", true, ""),
            ]
        );
        assert_eq!(results.last().unwrap()["metric"], "P95 CPU (%)");
        let settings = br#"{"limits":{"load":[{"machine":"web","metric":"cpu","lte":80}]}}"#;
        assert!(of(settings, "smoke").is_empty());
        assert!(of(b"{", "load").is_empty());
        for text in [&settings[..], br#"{"limits":{,"#] {
            let results = evaluate(&of(text, "load"), None, &names(&[]), &servers);
            assert_eq!(results.len(), 1);
            assert_eq!(results[0]["passed"], false);
            assert_eq!(results[0]["reason"], "invalid monitoring.json");
        }
        assert_eq!(
            describe(&results[1]),
            "Limit FAIL: web · Maximum CPU (%) (observed 99.1, required < 90.0)"
        );
    }
}
