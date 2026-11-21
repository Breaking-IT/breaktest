//! Checks on a response.

use super::*;

/// A check on the response. Every key given must hold. Any check on `status`, also inside
/// `not`, replaces the rule that a 4xx or 5xx response fails.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Assert {
    /// Accepted status: a code, a class such as `2xx`, or a list of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<StatusCheck>,
    /// A response header: present, or with `contains`, `equals` or `regex` on its value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<HeaderCheck>,
    /// Text that must occur in the input (`in`, the body by default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contains: Option<String>,
    /// Text that must not occur in the input. Same as `not: { contains: ... }`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_contains: Option<String>,
    /// Regular expression that must match somewhere in the input. Perl and Java syntax is accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regex: Option<String>,
    /// JSONPath that must select something; with `equals`, the value it must have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jsonpath: Option<String>,
    /// With `jsonpath`, the value selected; without, the whole input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equals: Option<Scalar>,
    /// What `contains`, `notContains`, `regex`, `equals` and `jsonpath` test: `body` (default),
    /// `headers`, `status`, `url`, `requestHeaders` or `{ variable: "name" }`.
    #[serde(default, rename = "in", skip_serializing_if = "Option::is_none")]
    pub input: Option<Input>,
    /// Bytes received for the response: `{ min: 100, max: "2MB" }`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<SizeCheck>,
    /// Time the request took: `{ max: "2s" }`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<DurationCheck>,
    /// Same as `duration: {max: ...}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_duration: Option<Dur>,
    /// Same as `size: {max: ...}`, in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_size: Option<u64>,
    /// Checks that must all be false, for example `not: { status: 500 }` or
    /// `not: { contains: "Error" }`. As JMeter's "Not": each key inside is negated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not: Option<Box<Assert>>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum StatusCheck {
    One(StatusCode),
    Any(Vec<StatusCode>),
}

/// A status code such as `200`, or a class such as `2xx`.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum StatusCode {
    Code(u16),
    Text(String),
}

impl StatusCheck {
    pub fn codes(&self) -> Vec<&StatusCode> {
        match self {
            StatusCheck::One(code) => vec![code],
            StatusCheck::Any(codes) => codes.iter().collect(),
        }
    }
}

impl StatusCode {
    /// The codes accepted, as an inclusive range.
    pub fn range(&self) -> Result<(u16, u16), String> {
        let check = |code: u16| {
            if (100..=599).contains(&code) {
                Ok((code, code))
            } else {
                Err(format!("{code} is not an HTTP status code"))
            }
        };
        match self {
            StatusCode::Code(code) => check(*code),
            StatusCode::Text(text) => {
                let text = text.trim();
                if let Ok(code) = text.parse::<u16>() {
                    return check(code);
                }
                match text.as_bytes() {
                    [digit @ b'1'..=b'5', b'x' | b'X', b'x' | b'X'] => {
                        let base = u16::from(digit - b'0') * 100;
                        Ok((base, base + 99))
                    }
                    _ => Err(format!(
                        "`{text}` is not a status code or a class such as `2xx`"
                    )),
                }
            }
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HeaderCheck {
    /// Header name, any case.
    pub name: String,
    /// Text the value must contain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contains: Option<String>,
    /// The whole value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equals: Option<String>,
    /// Regular expression the value must match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regex: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SizeCheck {
    /// Smallest accepted response size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<Size>,
    /// Largest accepted response size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<Size>,
}

/// A number of bytes, or text with a unit: `512`, `100KB`, `2MB`, `1GB` (units of 1024).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Size {
    Bytes(u64),
    Text(String),
}

impl Size {
    pub fn bytes(&self) -> Result<u64, String> {
        match self {
            Size::Bytes(n) => Ok(*n),
            Size::Text(text) => {
                let text = text.trim();
                let split = text
                    .find(|c: char| !(c.is_ascii_digit() || c == '.'))
                    .unwrap_or(text.len());
                let (number, unit) = text.split_at(split);
                let number: f64 = number.parse().map_err(|_| {
                    format!("`{text}` is not a size; write for example 512, 100KB or 2MB")
                })?;
                let factor: u64 = match unit.trim().to_ascii_lowercase().as_str() {
                    "" | "b" => 1,
                    "kb" | "kib" | "k" => 1 << 10,
                    "mb" | "mib" | "m" => 1 << 20,
                    "gb" | "gib" | "g" => 1 << 30,
                    _ => {
                        return Err(format!(
                            "`{text}` is not a size; units are B, KB, MB and GB"
                        ));
                    }
                };
                Ok((number * factor as f64).round() as u64)
            }
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DurationCheck {
    /// Longest accepted time, for example `2s` or `500ms`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<Dur>,
}
