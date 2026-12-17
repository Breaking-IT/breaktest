//! Native template functions. Invalid inputs return a recorded template error, never panic.
use base64::Engine;
use sha2::Digest;
use std::{cell::RefCell, collections::HashMap};
pub(crate) mod dates;

pub struct Context<'a> {
    pub rng: &'a mut fastrand::Rng,
    pub user: u64,
    pub iteration: u64,
    pub slots: &'a HashMap<String, usize>,
    pub vars: &'a RefCell<Vec<Option<String>>>,
    pub extra: &'a RefCell<HashMap<String, String>>,
    pub params: &'a HashMap<String, String>,
}
impl Context<'_> {
    fn get(&self, name: &str) -> Option<String> {
        self.slots
            .get(name)
            .and_then(|i| self.vars.borrow()[*i].clone())
            .or_else(|| self.extra.borrow().get(name).cloned())
    }
    fn set(&self, name: &str, value: String) {
        if let Some(slot) = self.slots.get(name) {
            self.vars.borrow_mut()[*slot] = Some(value);
        } else {
            self.extra.borrow_mut().insert(name.into(), value);
        }
    }
}
pub type Function = fn(&mut Context<'_>, &[String], &mut String) -> Result<(), String>;
macro_rules! functions {
    ($($name:ident),* $(,)?) => {
        const FUNCTIONS: &[(&str, Function)] = &[$((stringify!($name), $name)),*];
        /// Which function to run; matched as an enum, not by comparing names on every call.
        #[allow(non_camel_case_types)]
        #[derive(Clone, Copy)]
        enum Name { $($name),* }
        $(#[allow(non_snake_case)] fn $name(c: &mut Context<'_>, a: &[String], out: &mut String) -> Result<(), String> { execute(Name::$name, c, a, out) })*
    }
}
functions!(
    lower,
    upper,
    random,
    randomString,
    uuid,
    time,
    timeShift,
    epochMs,
    epochSeconds,
    urlEncode,
    urlDecode,
    base64,
    base64Decode,
    digest,
    unescapeHtml,
    escapeHtml,
    char,
    substring,
    replace,
    __strReplace,
    length,
    sum,
    pick,
    env,
    param,
    var,
    defined,
    iteration,
    user,
    store
);
pub fn lookup(name: &str) -> Option<Function> {
    FUNCTIONS.iter().find(|(n, _)| *n == name).map(|(_, f)| *f)
}
fn integer(s: &str) -> Result<i64, String> {
    s.trim()
        .parse()
        .map_err(|_| format!("expected an integer, got `{s}`"))
}
fn number(s: &str) -> Result<f64, String> {
    s.trim()
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("expected a finite number, got `{s}`"))
}
fn execute(name: Name, c: &mut Context<'_>, a: &[String], out: &mut String) -> Result<(), String> {
    let value = match name {
        Name::lower => a[0].to_lowercase(),
        Name::upper => a[0].to_uppercase(),
        Name::random => {
            let (min, max) = (integer(&a[0])?, integer(&a[1])?);
            if min > max {
                return Err("random min exceeds max".into());
            }
            c.rng.i64(min..=max).to_string()
        }
        Name::randomString => {
            let n = integer(&a[0])?;
            if !(0..=1_048_576).contains(&n) {
                return Err("randomString length must be 0..1048576".into());
            }
            let chars: Vec<char> = a
                .get(1)
                .map(String::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789")
                .chars()
                .collect();
            (0..n).map(|_| chars[c.rng.usize(..chars.len())]).collect()
        }
        Name::uuid => {
            let mut b = [0u8; 16];
            c.rng.fill(&mut b);
            b[6] = (b[6] & 15) | 64;
            b[8] = (b[8] & 63) | 128;
            let hex = hex(&b);
            format!(
                "{}-{}-{}-{}-{}",
                &hex[..8],
                &hex[8..12],
                &hex[12..16],
                &hex[16..20],
                &hex[20..]
            )
        }
        Name::time => dates::time(a.first().map(String::as_str).unwrap_or(""))?,
        Name::timeShift => dates::shift(&a[0], &a[1], a.get(2).map(String::as_str))?,
        Name::epochMs => chrono::Local::now().timestamp_millis().to_string(),
        Name::epochSeconds => chrono::Local::now().timestamp().to_string(),
        Name::urlEncode => url::form_urlencoded::byte_serialize(a[0].as_bytes()).collect(),
        Name::urlDecode => {
            // Form URL decoding: '+' is a space, percent escapes are UTF-8.
            let bytes = a[0].as_bytes();
            let mut result = Vec::new();
            let mut i = 0;
            while i < bytes.len() {
                match bytes[i] {
                    b'+' => result.push(b' '),
                    b'%' => {
                        if i + 2 >= bytes.len() {
                            return Err("incomplete percent escape".into());
                        }
                        let h = (bytes[i + 1] as char)
                            .to_digit(16)
                            .zip((bytes[i + 2] as char).to_digit(16))
                            .ok_or("invalid percent escape")?;
                        result.push((h.0 * 16 + h.1) as u8);
                        i += 2
                    }
                    v => result.push(v),
                }
                i += 1;
            }
            String::from_utf8(result).map_err(|_| "decoded URL is not UTF-8")?
        }
        Name::base64 => base64::engine::general_purpose::STANDARD.encode(a[0].as_bytes()),
        Name::base64Decode => String::from_utf8(
            base64::engine::general_purpose::STANDARD
                .decode(&a[0])
                .map_err(|_| "invalid base64")?,
        )
        .map_err(|_| "decoded base64 is not UTF-8")?,
        Name::digest => match a[0].to_ascii_lowercase().replace('-', "").as_str() {
            "md5" => hex(&md5::Md5::digest(&a[1])),
            "sha1" => hex(&sha1::Sha1::digest(&a[1])),
            "sha256" => hex(&sha2::Sha256::digest(&a[1])),
            "sha384" => hex(&sha2::Sha384::digest(&a[1])),
            "sha512" => hex(&sha2::Sha512::digest(&a[1])),
            _ => return Err("digest supports MD5, SHA-1, SHA-256, SHA-384, SHA-512".into()),
        },
        Name::unescapeHtml => html_escape::decode_html_entities(&a[0]).into_owned(),
        Name::escapeHtml => html_escape::encode_safe(&a[0]).into_owned(),
        Name::char => {
            let mut s = String::new();
            for arg in a {
                let n = integer(arg)?;
                s.push(
                    u32::try_from(n)
                        .ok()
                        .and_then(char::from_u32)
                        .ok_or("invalid Unicode character code")?,
                )
            }
            s
        }
        Name::substring => {
            let start = integer(&a[1])?;
            let end = if let Some(e) = a.get(2) {
                integer(e)?
            } else {
                a[0].chars().count() as i64
            };
            if start < 0 || end < start || end > a[0].chars().count() as i64 {
                return Err("substring indices are outside the text".into());
            }
            a[0].chars()
                .skip(start as usize)
                .take((end - start) as usize)
                .collect()
        }
        Name::replace => a[0].replace(&a[1], &a[2]),
        Name::__strReplace => {
            let result = a[0].replace(&a[1], &a[2]);
            if let Some(name) = a.get(3).filter(|s| !s.is_empty()) {
                c.set(name, result.clone());
            }
            result
        }
        Name::length => a[0].chars().count().to_string(),
        Name::sum => {
            let mut total = 0.;
            for arg in a {
                total += number(arg)?;
            }
            if !total.is_finite() {
                return Err("sum overflow".into());
            }
            total.to_string()
        }
        Name::pick => a[c.rng.usize(..a.len())].clone(),
        // The Cloud credential belongs to bt itself, never to a downloaded flow.
        Name::env if a[0].eq_ignore_ascii_case("BT_CLOUD_TOKEN") => {
            a.get(1).cloned().unwrap_or_default()
        }
        Name::env => std::env::var(&a[0])
            .ok()
            .or_else(|| a.get(1).cloned())
            .unwrap_or_default(),
        Name::param => c
            .params
            .get(&a[0])
            .cloned()
            .or_else(|| a.get(1).cloned())
            .unwrap_or_default(),
        Name::var => c
            .get(&a[0])
            .or_else(|| a.get(1).cloned())
            .unwrap_or_else(|| format!("${{{}}}", a[0])),
        Name::defined => c.get(&a[0]).is_some().to_string(),
        Name::iteration => c.iteration.to_string(),
        Name::user => c.user.to_string(),
        Name::store => {
            if !bt_plan::template::is_name(&a[0]) {
                return Err("store needs a valid variable name".into());
            }
            c.set(&a[0], a[1].clone());
            a[1].clone()
        }
    };
    out.push_str(&value);
    Ok(())
}
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(s, "{byte:02x}");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    fn call(name: &str, args: &[&str]) -> Result<String, String> {
        let mut rng = fastrand::Rng::with_seed(42);
        let mut out = String::new();
        lookup(name).unwrap()(
            &mut Context {
                rng: &mut rng,
                user: 7,
                iteration: 2,
                slots: &HashMap::new(),
                vars: &RefCell::new(vec![]),
                extra: &RefCell::new(HashMap::new()),
                params: &HashMap::new(),
            },
            &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            &mut out,
        )?;
        Ok(out)
    }
    #[test]
    fn registry_matches() {
        assert_eq!(
            bt_plan::functions::SIGNATURES
                .iter()
                .map(|s| s.name)
                .collect::<Vec<_>>(),
            FUNCTIONS.iter().map(|(n, _)| *n).collect::<Vec<_>>()
        );
    }
    #[test]
    fn jmeter_equivalents() {
        for (name, args, expected) in [
            ("lower", vec!["AÑB"], "añb"),
            ("upper", vec!["añb"], "AÑB"),
            ("random", vec!["4", "4"], "4"),
            ("randomString", vec!["3", "a"], "aaa"),
            ("urlEncode", vec!["a b+é"], "a+b%2B%C3%A9"),
            ("urlDecode", vec!["a+b%2B%C3%A9"], "a b+é"),
            ("base64", vec!["hello"], "aGVsbG8="),
            ("base64Decode", vec!["aGVsbG8="], "hello"),
            (
                "digest",
                vec!["MD5", "hello"],
                "5d41402abc4b2a76b9719d911017c592",
            ),
            ("escapeHtml", vec!["<x>"], "&lt;x&gt;"),
            ("unescapeHtml", vec!["&amp;"], "&"),
            ("char", vec!["65", "66"], "AB"),
            ("substring", vec!["abc", "1", "3"], "bc"),
            ("replace", vec!["aba", "a", "c"], "cbc"),
            ("__strReplace", vec!["a.b.a", ".", "-"], "a-b-a"),
            ("__strReplace", vec!["a-b-a", "-", "", ""], "aba"),
            ("__strReplace", vec!["ab", "", "-"], "-a-b-"),
            ("length", vec!["éx"], "2"),
            ("sum", vec!["1", "2.5"], "3.5"),
            ("pick", vec!["a"], "a"),
            ("env", vec!["BT_NONEXISTENT_WP5", "fallback"], "fallback"),
            ("param", vec!["missing", "default"], "default"),
            ("var", vec!["missing", "fallback"], "fallback"),
            ("defined", vec!["missing"], "false"),
            ("iteration", vec![], "2"),
            ("user", vec![], "7"),
            ("store", vec!["name", "value"], "value"),
        ] {
            assert_eq!(call(name, &args).unwrap(), expected, "{name}");
        }
        let id = call("uuid", &[]).unwrap();
        assert!(
            regex::Regex::new(
                r"^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$"
            )
            .unwrap()
            .is_match(&id)
        );
        for name in ["epochMs", "epochSeconds", "time"] {
            assert!(call(name, &[]).unwrap().parse::<i64>().unwrap() > 0);
        }
        assert_eq!(
            call("timeShift", &["yyyy-MM-dd", "P2D", "2026-11-11"]).unwrap(),
            "2026-11-13"
        );
        assert_eq!(call("time", &["'literal'"]).unwrap(), "literal");
        assert_eq!(call("time", &["''"]).unwrap(), "'");
    }
    #[test]
    fn invalid_inputs_do_not_panic() {
        for (name, args) in [
            ("random", vec!["9", "1"]),
            ("char", vec!["-1"]),
            ("substring", vec!["x", "2"]),
            ("base64Decode", vec!["!"]),
            ("randomString", vec!["-1"]),
        ] {
            assert!(call(name, &args).is_err());
        }
    }
}
