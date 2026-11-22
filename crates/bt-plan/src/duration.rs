//! Durations as written in plans: `500ms`, `10s`, `1m`, `2h`, or combined as `1m30s`.

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::borrow::Cow;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Dur(pub Duration);

pub fn parse(text: &str) -> Result<Duration, String> {
    let text = text.trim();
    if text == "0" {
        return Ok(Duration::ZERO);
    }
    let mut total = Duration::ZERO;
    let mut rest = text;
    if rest.is_empty() {
        return Err("empty duration".into());
    }
    while !rest.is_empty() {
        let digits = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(rest.len());
        let (number, tail) = rest.split_at(digits);
        let value: f64 = number.parse().map_err(|_| {
            format!("`{text}` is not a duration; write for example 500ms, 10s or 1m30s")
        })?;
        let unit_len = tail
            .find(|c: char| c.is_ascii_digit())
            .unwrap_or(tail.len());
        let (unit, tail) = tail.split_at(unit_len);
        let seconds = match unit.trim() {
            "ms" => value / 1000.0,
            "s" => value,
            "m" | "min" => value * 60.0,
            "h" => value * 3600.0,
            "" => {
                return Err(format!(
                    "`{text}` has no unit; write for example {text}s or {text}ms"
                ));
            }
            other => {
                return Err(format!(
                    "unknown unit `{other}` in `{text}`; use ms, s, m or h"
                ));
            }
        };
        let part = Duration::try_from_secs_f64(seconds)
            .map_err(|_| format!("`{text}` is outside the supported duration range"))?;
        total = total
            .checked_add(part)
            .ok_or_else(|| format!("`{text}` is outside the supported duration range"))?;
        rest = tail;
    }
    Ok(total)
}

pub fn format(duration: Duration) -> String {
    let ms = duration.as_millis();
    if ms == 0 {
        return "0s".into();
    }
    if !ms.is_multiple_of(1000) {
        return format!("{ms}ms");
    }
    let mut seconds = ms / 1000;
    let mut out = String::new();
    for (unit, size) in [("h", 3600), ("m", 60), ("s", 1)] {
        if seconds >= size {
            out.push_str(&format!("{}{unit}", seconds / size));
            seconds %= size;
        }
    }
    out
}

impl<'de> Deserialize<'de> for Dur {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Text(String),
            Number(f64),
        }
        match Raw::deserialize(deserializer)? {
            Raw::Text(text) => parse(&text).map(Dur).map_err(serde::de::Error::custom),
            Raw::Number(n) if n == 0.0 => Ok(Dur(Duration::ZERO)),
            Raw::Number(n) => Err(serde::de::Error::custom(format!(
                "`{n}` has no unit; write for example {n}s or {n}ms"
            ))),
        }
    }
}

impl Serialize for Dur {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format(self.0))
    }
}

impl JsonSchema for Dur {
    fn schema_name() -> Cow<'static, str> {
        "Duration".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "description": "A duration: 500ms, 10s, 1m, 2h, or combined as 1m30s.",
            "pattern": "^(0|([0-9]+(\\.[0-9]+)?(ms|s|m|min|h))+)$"
        })
    }
}

/// Parses an arrival rate such as `6/min` or `20/s` into arrivals per second.
pub fn parse_rate(text: &str) -> Result<f64, String> {
    let help = || format!("`{text}` is not a rate; write for example 6/min or 20/s");
    let (count, unit) = text.split_once('/').ok_or_else(help)?;
    let count: f64 = count.trim().parse().map_err(|_| help())?;
    // `inf` and `nan` parse as numbers and are not rates.
    if !count.is_finite() {
        return Err(help());
    }
    if count <= 0.0 {
        return Err(format!("the rate must be above zero; found `{text}`"));
    }
    let seconds = match unit.trim() {
        "s" | "sec" => 1.0,
        "m" | "min" => 60.0,
        "h" => 3600.0,
        _ => return Err(help()),
    };
    Ok(count / seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_formats() {
        assert_eq!(parse("500ms").unwrap(), Duration::from_millis(500));
        assert_eq!(parse("1m30s").unwrap(), Duration::from_secs(90));
        assert_eq!(parse("1.5s").unwrap(), Duration::from_millis(1500));
        assert_eq!(parse("10 min").unwrap(), Duration::from_secs(600));
        assert_eq!(parse_rate("6/min").unwrap(), 0.1);
        assert!(parse_rate("fast").is_err());
        assert!(parse("10").unwrap_err().contains("no unit"));
        assert!(parse("10x").unwrap_err().contains("unknown unit"));
        assert!(parse("9999999999999999999999999999999999999999999h").is_err());
        assert!(parse("10000000000000000000s10000000000000000000s").is_err());
        assert_eq!(format(Duration::from_secs(90)), "1m30s");
        assert_eq!(format(Duration::from_millis(250)), "250ms");
    }
}
