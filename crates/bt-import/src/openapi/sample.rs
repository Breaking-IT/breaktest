//! Stable placeholders for values a schema describes without an example: the same field name
//! gives the same value in every request, and different fields different ones, so a value is
//! easy to find and replace across the generated functions.

use serde_json::Value;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Samples {
    /// The field that first got each number, so two fields do not share one by accident.
    numbers: HashMap<String, String>,
}

fn fnv(text: &str, salt: u8) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64 ^ u64::from(salt);
    for byte in text.bytes() {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// `days` after 2000-01-01 as `yyyy-mm-dd`.
fn date(days: u64) -> String {
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days as i64 + 10957 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

impl Samples {
    pub(super) fn create(&mut self, schema: &Value, kind: &str, field: &str) -> Value {
        let seed = fnv(field, 0) & (i64::MAX as u64);
        match kind {
            "integer" | "number" => self.number(schema, kind == "integer", field, seed),
            "boolean" => Value::Bool(true),
            "null" => Value::Null,
            _ => Value::String(string(schema, field, seed)),
        }
    }

    fn number(&mut self, schema: &Value, integer: bool, field: &str, seed: u64) -> Value {
        const SAFE: f64 = 9_007_199_254_740_991.0;
        let (mut low, mut high) = match schema["format"].as_str() {
            Some("int32") => (f64::from(i32::MIN), f64::from(i32::MAX)),
            _ => (-SAFE, SAFE),
        };
        if let Some(minimum) = schema["minimum"].as_f64() {
            low = low.max(minimum);
        }
        if let Some(maximum) = schema["maximum"].as_f64() {
            high = high.min(maximum);
        }
        // OpenAPI 3.1 gives the exclusive bound itself; 3.0 a flag beside minimum or maximum.
        let (exclusive_low, exclusive_high) =
            (&schema["exclusiveMinimum"], &schema["exclusiveMaximum"]);
        if let Some(bound) = exclusive_low.as_f64() {
            low = low.max(bound);
        }
        if let Some(bound) = exclusive_high.as_f64() {
            high = high.min(bound);
        }
        let declared = schema["multipleOf"].as_f64().filter(|step| *step > 0.0);
        let mut step = declared.unwrap_or(if integer { 1.0 } else { 0.001 });
        if integer && step.fract() != 0.0 {
            step = 1.0;
        }
        // A bound that is a multiple of the step is one: 0.07 / 0.01 is not quite 7.
        let near = |quotient: f64| {
            let whole = quotient.round();
            if (quotient - whole).abs() < 1e-9 * whole.abs().max(1.0) {
                whole
            } else {
                quotient
            }
        };
        let mut first = near(low / step).ceil();
        let mut last = near(high / step).floor();
        if (exclusive_low.is_number() || exclusive_low == &Value::Bool(true)) && first * step == low
        {
            first += 1.0;
        }
        if (exclusive_high.is_number() || exclusive_high == &Value::Bool(true))
            && last * step == high
        {
            last -= 1.0;
        }
        let write = |candidate: f64| {
            let value = candidate * step;
            if integer || value.fract() == 0.0 {
                Value::from(value as i64)
            } else {
                // Six decimals hide the noise of binary fractions (0.1 + 0.2).
                Value::from(format!("{value:.6}").parse::<f64>().unwrap_or(value))
            }
        };
        if first > last && !integer && declared.is_none() && low <= high {
            // A range narrower than the sampler's own step: its middle is in it.
            return Value::from((low + high) / 2.0);
        }
        if first > last {
            // No value fits the bounds as written: the lower one is the closest.
            return write(first);
        }
        let count = last - first + 1.0;
        let mut candidate = ((10_000_000 + seed % 90_000_000) as f64 / step).floor();
        if candidate < first || candidate > last {
            candidate = first + (seed as f64 % count).floor();
        }
        let mut value = write(candidate);
        for _ in 0..100 {
            match self.numbers.get(&value.to_string()) {
                Some(owner) if owner != field => {
                    candidate = first + (candidate - first + 104_729.0) % count;
                    value = write(candidate);
                }
                _ => break,
            }
        }
        self.numbers
            .entry(value.to_string())
            .or_insert_with(|| field.to_owned());
        value
    }
}

fn string(schema: &Value, field: &str, seed: u64) -> String {
    let token = format!("{:016x}{:016x}", fnv(field, 0), fnv(field, 1));
    let name: String = field
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let format = schema["format"].as_str().unwrap_or_default();
    let mut value = match format {
        "date" => date(seed % 36525),
        "date-time" => format!("{}T12:34:56Z", date(seed % 36525)),
        "uuid" => format!(
            "{}-{}-{}-{}-{}",
            &token[..8],
            &token[8..12],
            &token[12..16],
            &token[16..20],
            &token[20..]
        ),
        "email" => format!("sample_{}@example.com", &token[..12]),
        "uri" | "url" => format!("https://example.com/sample/{}", &token[..12]),
        _ => format!("sample_{name}_{}", &token[..12]),
    };
    // A value with a format keeps it; only a free text follows the length bounds.
    if matches!(
        format,
        "date" | "date-time" | "uuid" | "email" | "uri" | "url"
    ) {
        return value;
    }
    let min = schema["minLength"].as_u64().unwrap_or(0).min(10_000) as usize;
    let max = schema["maxLength"]
        .as_u64()
        .map_or(usize::MAX, |max| max as usize);
    if value.chars().count() > max {
        // Keep the distinguishing token even for short, constrained strings.
        value = token[..max.min(token.len())].to_owned();
    }
    while value.len() < min.min(max) {
        let rest = min.min(max) - value.len();
        value.push_str(&token[..rest.min(token.len())]);
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_field_keeps_its_value_and_fields_differ() {
        let mut samples = Samples::default();
        let text = json!({"type": "string"});
        let id = samples.create(&text, "string", "id");
        assert_eq!(id, samples.create(&text, "string", "id"));
        assert_ne!(id, samples.create(&text, "string", "name"));
        assert!(id.as_str().unwrap().starts_with("sample_id_"), "{id}");
        let number = json!({"type": "integer"});
        let a = samples.create(&number, "integer", "petId");
        assert_eq!(a, samples.create(&number, "integer", "petId"));
        assert_ne!(a, samples.create(&number, "integer", "orderId"));
        assert!(
            (10_000_000..100_000_000).contains(&a.as_i64().unwrap()),
            "{a}"
        );
    }

    #[test]
    fn numbers_follow_their_bounds_and_strings_their_format_and_length() {
        let mut samples = Samples::default();
        let bounded = json!({"minimum": 1, "maximum": 5});
        let value = samples
            .create(&bounded, "integer", "quantity")
            .as_i64()
            .unwrap();
        assert!((1..=5).contains(&value), "{value}");
        let exclusive =
            json!({"minimum": 0, "exclusiveMinimum": true, "maximum": 1, "multipleOf": 0.25});
        let value = samples
            .create(&exclusive, "number", "ratio")
            .as_f64()
            .unwrap();
        assert!(
            value > 0.0 && value <= 1.0 && (value * 4.0).fract() == 0.0,
            "{value}"
        );
        let short = json!({"maxLength": 4});
        assert_eq!(
            samples
                .create(&short, "string", "code")
                .as_str()
                .unwrap()
                .len(),
            4
        );
        let long = json!({"minLength": 60});
        assert_eq!(
            samples
                .create(&long, "string", "note")
                .as_str()
                .unwrap()
                .len(),
            60
        );
        let day = samples.create(&json!({"format": "date"}), "string", "born");
        let day = day.as_str().unwrap();
        assert!(day.len() == 10 && day.starts_with('2'), "{day}");
        assert_eq!(date(0), "2000-01-01");
        assert_eq!(date(366), "2001-01-01");
        let uuid = samples.create(&json!({"format": "uuid"}), "string", "ref");
        assert_eq!(uuid.as_str().unwrap().len(), 36);
        // A range narrower than the default step still gets a value inside it.
        let narrow = json!({"minimum": 0.0001, "maximum": 0.0002});
        let value = samples.create(&narrow, "number", "rate").as_f64().unwrap();
        assert!((0.0001..=0.0002).contains(&value), "{value}");
    }
}
