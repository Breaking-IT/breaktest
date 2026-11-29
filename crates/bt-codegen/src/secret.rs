//! Secrets in imported plans: the plan variable that stands for one, and the TypeScript that
//! reads it spelled as the recording had it.
//!
//! `${__bt_secret.NAME}` is the secret as it is, `vu.secret("NAME")`. `${__bt_secret_<kind>.NAME}`
//! is the secret encoded, `kind` one of the closed set [`SECRET_KINDS`]. Each kind is a fixed
//! function of the secret: nothing of the recording is in it.
//!
//! - `url` `encodeURIComponent`; `url-p` with `+` for a space (the form encoding of earlier
//!   imports, also read as `form`); `url-f` what `URLSearchParams` and form submissions write
//!   (also `! ' ( ) ~` escaped, `+` for a space); `url-u` RFC 3986's unreserved set (also
//!   `! ' ( ) *` escaped); `url-i` `encodeURI` (`; , / ? : @ & = + $ #` kept). Each with a
//!   trailing `l` for lower-case hex: `url-l`, `url-pl`, `url-fl`, `url-ul`, `url-il`.
//! - `json` `JSON.stringify` without its quotes; `json-s` with `\/` for `/`; `json-a` every
//!   character from U+0080 on as `\uxxxx` (`json-au` upper-case hex; `json-as`, `json-aus` with
//!   `\/` too); `json-x` every character as `\uxxxx` (`json-xu` upper-case).
//! - `html` `& < > "` as `&amp; &lt; &gt; &quot;`; `html-39`, `html-x27`, `html-apos` also `'`
//!   as `&#39;`, `&#x27;` or `&apos;`; `html-34` `"` as `&#34;`; `html-34-39` both.

use bt_plan::ts_syntax::quote;

/// A plan variable with this prefix is the secret after it, as it is.
pub const SECRET_PREFIX: &str = "__bt_secret.";

/// Every kind of encoded secret, with its encoding (`url`, `json` or `html`).
pub const SECRET_KINDS: [(&str, &str); 24] = [
    ("url", "url"),
    ("url-l", "url"),
    ("url-p", "url"),
    ("url-pl", "url"),
    ("url-f", "url"),
    ("url-fl", "url"),
    ("url-u", "url"),
    ("url-ul", "url"),
    ("url-i", "url"),
    ("url-il", "url"),
    ("json", "json"),
    ("json-s", "json"),
    ("json-a", "json"),
    ("json-au", "json"),
    ("json-as", "json"),
    ("json-aus", "json"),
    ("json-x", "json"),
    ("json-xu", "json"),
    ("html", "html"),
    ("html-39", "html"),
    ("html-x27", "html"),
    ("html-apos", "html"),
    ("html-34", "html"),
    ("html-34-39", "html"),
];

/// A kind as this version writes it: `raw`, one of [`SECRET_KINDS`], `form` (earlier imports)
/// as `url-p`, and any other kind of a known encoding (earlier imports wrote spellings into it)
/// as that encoding's standard kind.
pub fn secret_kind(kind: &str) -> &'static str {
    if kind == "form" {
        return "url-p";
    }
    if let Some((known, _)) = SECRET_KINDS.iter().find(|(k, _)| *k == kind) {
        return known;
    }
    match kind.split('-').next() {
        Some("url") => "url",
        Some("json") => "json",
        Some("html") => "html",
        _ => "raw",
    }
}

/// The encoding of a kind: `raw`, `url`, `json` or `html`.
pub fn secret_encoding(kind: &str) -> &'static str {
    match secret_kind(kind) {
        "raw" => "raw",
        known => SECRET_KINDS
            .iter()
            .find(|(k, _)| *k == known)
            .map_or("raw", |(_, encoding)| encoding),
    }
}

/// The plan variable of secret `name` spelled as `kind` says.
pub fn secret_variable(kind: &str, name: &str) -> String {
    match secret_kind(kind) {
        "raw" => format!("{SECRET_PREFIX}{name}"),
        kind => format!("__bt_secret_{kind}.{name}"),
    }
}

/// The kind and the name of a secret's plan variable, as written (`form` and the kinds of
/// earlier imports included).
pub fn secret_parts(variable: &str) -> Option<(&str, &str)> {
    if let Some(name) = variable.strip_prefix(SECRET_PREFIX) {
        return Some(("raw", name));
    }
    let (kind, name) = variable.strip_prefix("__bt_secret_")?.split_once('.')?;
    matches!(
        kind.split('-').next(),
        Some("url" | "json" | "html" | "form")
    )
    .then_some((kind, name))
}

/// The TypeScript that reads the secret a plan variable names, spelled as the variable's kind
/// says; none for another variable.
pub fn secret_expression(variable: &str) -> Option<String> {
    let (kind, name) = secret_parts(variable)?;
    let read = format!("vu.secret({})", quote(name));
    let escape = |set: &str| {
        format!(".replace(/[{set}]/g, (c) => \"%\" + c.charCodeAt(0).toString(16).toUpperCase())")
    };
    let lower = ".replace(/%[0-9A-F]{2}/g, (m) => m.toLowerCase())";
    let plus = ".replace(/%20/g, \"+\")";
    let unicode = |upper: bool| {
        let case = if upper { ".toUpperCase()" } else { "" };
        format!("(c) => \"\\\\u\" + c.charCodeAt(0).toString(16){case}.padStart(4, \"0\")")
    };
    let html = |quote_as: &str, apostrophe: Option<&str>| {
        let mut code = format!(
            "{read}.replace(/&/g, \"&amp;\").replace(/</g, \"&lt;\").replace(/>/g, \"&gt;\").replace(/\"/g, \"{quote_as}\")"
        );
        if let Some(apostrophe) = apostrophe {
            code.push_str(&format!(".replace(/'/g, \"{apostrophe}\")"));
        }
        code
    };
    let kind = secret_kind(kind);
    let url = |base: String| {
        if kind.len() > 3 && kind.ends_with('l') {
            base + lower
        } else {
            base
        }
    };
    let component = format!("encodeURIComponent({read})");
    let json = format!("JSON.stringify({read}).slice(1, -1)");
    Some(match kind {
        "url" | "url-l" => url(component),
        "url-p" | "url-pl" => url(component + plus),
        "url-f" | "url-fl" => url(component + &escape("!'()~") + plus),
        "url-u" | "url-ul" => url(component + &escape("!'()*")),
        "url-i" | "url-il" => url(format!("encodeURI({read})")),
        "json" => json,
        "json-s" => json + ".replace(/\\//g, \"\\\\/\")",
        "json-a" | "json-au" | "json-as" | "json-aus" => {
            let mut code = format!(
                "{json}.replace(/[\\u0080-\\uffff]/g, {})",
                unicode(kind.contains('u'))
            );
            if kind.ends_with('s') {
                code.push_str(".replace(/\\//g, \"\\\\/\")");
            }
            code
        }
        "json-x" | "json-xu" => format!(
            "{read}.split(\"\").map({}).join(\"\")",
            unicode(kind == "json-xu")
        ),
        "html" => html("&quot;", None),
        "html-39" => html("&quot;", Some("&#39;")),
        "html-x27" => html("&quot;", Some("&#x27;")),
        "html-apos" => html("&quot;", Some("&apos;")),
        "html-34" => html("&#34;", None),
        "html-34-39" => html("&#34;", Some("&#39;")),
        _ => read,
    })
}

/// `value` spelled as `kind` (one of [`SECRET_KINDS`], or `raw`): what [`secret_expression`]
/// gives at run time, for finding the kind of a recorded spelling.
pub fn secret_spelling(kind: &str, value: &str) -> String {
    let kind = secret_kind(kind);
    let hex = |b: u8, lower: bool| {
        if lower {
            format!("%{b:02x}")
        } else {
            format!("%{b:02X}")
        }
    };
    let percent = |keep: &dyn Fn(char) -> bool, plus: bool, lower: bool| {
        let mut out = String::new();
        for c in value.chars() {
            if c == ' ' && plus {
                out.push('+');
            } else if c.is_ascii_alphanumeric() || keep(c) {
                out.push(c);
            } else {
                let mut buffer = [0; 4];
                for b in c.encode_utf8(&mut buffer).bytes() {
                    out.push_str(&hex(b, lower));
                }
            }
        }
        out
    };
    let component = |c: char| "-_.!~*'()".contains(c);
    let lower = kind.starts_with("url-") && kind.ends_with('l');
    let units = |c: char, upper: bool| -> String {
        let mut buffer = [0; 2];
        c.encode_utf16(&mut buffer)
            .iter()
            .map(|u| {
                if upper {
                    format!("\\u{u:04X}")
                } else {
                    format!("\\u{u:04x}")
                }
            })
            .collect()
    };
    let json = || {
        let quoted = serde_json::to_string(value).unwrap_or_default();
        quoted[1..quoted.len() - 1].to_owned()
    };
    let html = |quote_as: &str, apostrophe: Option<&str>| {
        let mut out = String::new();
        for c in value.chars() {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str(quote_as),
                '\'' if apostrophe.is_some() => out.push_str(apostrophe.unwrap_or_default()),
                c => out.push(c),
            }
        }
        out
    };
    match kind {
        "url" | "url-l" => percent(&component, false, lower),
        "url-p" | "url-pl" => percent(&component, true, lower),
        "url-f" | "url-fl" => percent(&|c| "*-._".contains(c), true, lower),
        "url-u" | "url-ul" => percent(&|c| "-._~".contains(c), false, lower),
        "url-i" | "url-il" => percent(&|c| component(c) || ";,/?:@&=+$#".contains(c), false, lower),
        "json" => json(),
        "json-s" => json().replace('/', "\\/"),
        "json-a" | "json-au" | "json-as" | "json-aus" => {
            let upper = kind.contains('u');
            let mut out: String = json()
                .chars()
                .map(|c| {
                    if (c as u32) < 0x80 {
                        c.to_string()
                    } else {
                        units(c, upper)
                    }
                })
                .collect();
            if kind.ends_with('s') {
                out = out.replace('/', "\\/");
            }
            out
        }
        "json-x" | "json-xu" => value.chars().map(|c| units(c, kind == "json-xu")).collect(),
        "html" => html("&quot;", None),
        "html-39" => html("&quot;", Some("&#39;")),
        "html-x27" => html("&quot;", Some("&#x27;")),
        "html-apos" => html("&quot;", Some("&apos;")),
        "html-34" => html("&#34;", None),
        "html-34-39" => html("&#34;", Some("&#39;")),
        _ => value.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each kind's TypeScript, run by Node, spells a secret as [`secret_spelling`] does.
    #[test]
    fn every_kind_spells_the_secret_as_its_expression_does() {
        let secrets = [
            "a'b\"c&d<e f/g",
            "p@ss w0rd!~*()%+=?#;,:$",
            "é€😀\u{1}\t\n\\",
            "",
        ];
        let mut expressions = Vec::new();
        let mut expected = Vec::new();
        for secret in secrets {
            for (kind, _) in SECRET_KINDS {
                expressions.push(format!(
                    "((vu) => {})({{ secret: () => {} }})",
                    secret_expression(&secret_variable(kind, "x")).unwrap(),
                    serde_json::to_string(secret).unwrap()
                ));
                expected.push(secret_spelling(kind, secret));
            }
        }
        let script = format!(
            "process.stdout.write(JSON.stringify([{}]));",
            expressions.join(",\n")
        );
        let output = std::process::Command::new("node")
            .arg("-e")
            .arg(&script)
            .output()
            .expect("node");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let got: Vec<String> = serde_json::from_slice(&output.stdout).unwrap();
        for ((got, expected), expression) in got.iter().zip(&expected).zip(&expressions) {
            assert_eq!(got, expected, "{expression}");
        }
    }

    #[test]
    fn earlier_kinds_still_read() {
        assert_eq!(
            secret_expression("__bt_secret_form.pw").as_deref(),
            Some("encodeURIComponent(vu.secret(\"pw\")).replace(/%20/g, \"+\")")
        );
        assert_eq!(
            secret_expression("__bt_secret_url.pw").as_deref(),
            Some("encodeURIComponent(vu.secret(\"pw\"))")
        );
        // A kind of 53e8d21f with spellings in it: the standard encoding, nothing of it kept.
        let old = secret_expression("__bt_secret_url-5b5b2225323022.pw").unwrap();
        assert_eq!(old, "encodeURIComponent(vu.secret(\"pw\"))");
        assert_eq!(secret_kind("form"), "url-p");
        assert_eq!(secret_encoding("form"), "url");
        assert!(secret_parts("__bt_secret_other.pw").is_none());
    }
}
