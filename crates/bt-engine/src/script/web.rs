//! Natives that do not touch the user: random bytes, digests, HMAC, Base64, Java-pattern
//! dates, text encodings, URLs, XML and files.

use super::host::*;
use base64::Engine as _;
use sha2::Digest;
use sha2::digest::core_api::BlockSizeUser;

pub(super) fn random_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    use ring::rand::SecureRandom;
    let length = args.get(0).uint32_value(scope).unwrap_or(0).min(65536) as usize;
    let mut bytes = vec![0; length];
    if ring::rand::SystemRandom::new().fill(&mut bytes).is_err() {
        return throw(scope, "the system gave no random bytes");
    }
    rv.set(bytes_value(scope, bytes));
}

#[derive(Clone, Copy)]
enum Algorithm {
    Md5,
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

/// `SHA-256`, `sha256`, `HmacSHA256` (Java's name) and the like.
fn algorithm(name: &str) -> Result<Algorithm, String> {
    let plain: String = name
        .to_ascii_uppercase()
        .chars()
        .filter(|c| *c != '-' && *c != '_')
        .collect();
    match plain.strip_prefix("HMAC").unwrap_or(&plain) {
        "MD5" => Ok(Algorithm::Md5),
        "SHA1" => Ok(Algorithm::Sha1),
        "SHA256" => Ok(Algorithm::Sha256),
        "SHA384" => Ok(Algorithm::Sha384),
        "SHA512" => Ok(Algorithm::Sha512),
        _ => Err(format!(
            "`{name}` is not a supported algorithm; use MD5, SHA-1, SHA-256, SHA-384 or SHA-512"
        )),
    }
}

fn digest(algorithm: Algorithm, data: &[u8]) -> Vec<u8> {
    match algorithm {
        Algorithm::Md5 => md5::Md5::digest(data).to_vec(),
        Algorithm::Sha1 => sha1::Sha1::digest(data).to_vec(),
        Algorithm::Sha256 => sha2::Sha256::digest(data).to_vec(),
        Algorithm::Sha384 => sha2::Sha384::digest(data).to_vec(),
        Algorithm::Sha512 => sha2::Sha512::digest(data).to_vec(),
    }
}

/// HMAC (RFC 2104) over any of the digests.
fn mac<D: Digest + BlockSizeUser>(key: &[u8], data: &[u8]) -> Vec<u8> {
    let block = D::block_size();
    let mut key = if key.len() > block {
        D::digest(key).to_vec()
    } else {
        key.to_vec()
    };
    key.resize(block, 0);
    let pad = |byte: u8| key.iter().map(|k| k ^ byte).collect::<Vec<u8>>();
    let inner = D::new()
        .chain_update(pad(0x36))
        .chain_update(data)
        .finalize();
    D::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .to_vec()
}

fn hmac(algorithm: Algorithm, key: &[u8], data: &[u8]) -> Vec<u8> {
    match algorithm {
        Algorithm::Md5 => mac::<md5::Md5>(key, data),
        Algorithm::Sha1 => mac::<sha1::Sha1>(key, data),
        Algorithm::Sha256 => mac::<sha2::Sha256>(key, data),
        Algorithm::Sha384 => mac::<sha2::Sha384>(key, data),
        Algorithm::Sha512 => mac::<sha2::Sha512>(key, data),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Hands out a digest as `hex`, `base64` or `bytes` (a Uint8Array).
fn encoded(scope: &mut v8::PinScope, rv: &mut v8::ReturnValue, bytes: Vec<u8>, encoding: &str) {
    match encoding {
        "hex" => set_text(scope, rv, &hex(&bytes)),
        "base64" => set_text(
            scope,
            rv,
            &base64::engine::general_purpose::STANDARD.encode(&bytes),
        ),
        "bytes" => rv.set(bytes_value(scope, bytes)),
        other => throw(
            scope,
            &format!("`{other}` is not an encoding; use \"hex\", \"base64\" or \"bytes\""),
        ),
    }
}

pub(super) fn digest_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let name = arg(scope, &args, 0);
    let data = bytes_arg(scope, args.get(1));
    let encoding = arg(scope, &args, 2);
    match algorithm(&name) {
        Ok(algorithm) => encoded(scope, &mut rv, digest(algorithm, &data), &encoding),
        Err(error) => throw(scope, &error),
    }
}

pub(super) fn hmac_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let name = arg(scope, &args, 0);
    let key = bytes_arg(scope, args.get(1));
    let data = bytes_arg(scope, args.get(2));
    let encoding = arg(scope, &args, 3);
    match algorithm(&name) {
        Ok(algorithm) => encoded(scope, &mut rv, hmac(algorithm, &key, &data), &encoding),
        Err(error) => throw(scope, &error),
    }
}

/// `atob` (0) and `btoa` (1), on "binary strings": one character per byte.
pub(super) fn base64_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let input = arg(scope, &args, 1);
    if op(scope, &args) == 0 {
        let compact: String = input.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        let decoded =
            base64::engine::general_purpose::STANDARD_NO_PAD.decode(compact.trim_end_matches('='));
        match decoded {
            Ok(bytes) => set_text(
                scope,
                &mut rv,
                &bytes.iter().map(|&b| b as char).collect::<String>(),
            ),
            Err(_) => throw(scope, "atob: the text is not Base64"),
        }
    } else {
        let mut bytes = Vec::with_capacity(input.len());
        for c in input.chars() {
            if c as u32 > 0xff {
                return throw(
                    scope,
                    "btoa: the text has a character outside Latin-1; encode it first, for example with TextEncoder",
                );
            }
            bytes.push(c as u32 as u8);
        }
        set_text(
            scope,
            &mut rv,
            &base64::engine::general_purpose::STANDARD.encode(bytes),
        );
    }
}

/// `format(millis, pattern)` (0) and `parseDate(text, pattern)` (1), in Java pattern letters
/// and the local time zone.
pub(super) fn date_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone};
    let pattern = arg(scope, &args, 2);
    if op(scope, &args) == 2 {
        let amount = arg(scope, &args, 1);
        let base = arg(scope, &args, 3);
        return match crate::functions::dates::shift(&pattern, &amount, Some(&base)) {
            Ok(result) => set_text(scope, &mut rv, &result),
            Err(error) => throw(scope, &error),
        };
    }
    let format = match crate::functions::dates::pattern(&pattern) {
        Ok(format) => format,
        Err(error) => return throw(scope, &format!("date pattern `{pattern}`: {error}")),
    };
    if op(scope, &args) == 0 {
        let millis = args.get(1).number_value(scope).unwrap_or(f64::NAN);
        let Some(date) = (millis.is_finite())
            .then(|| Local.timestamp_millis_opt(millis as i64).single())
            .flatten()
        else {
            return throw(scope, "format: not a valid date");
        };
        let mut out = String::new();
        use std::fmt::Write;
        if write!(out, "{}", date.format(&format)).is_err() {
            return throw(
                scope,
                &format!("date pattern `{pattern}` cannot be used to format"),
            );
        }
        set_text(scope, &mut rv, &out);
    } else {
        let text = arg(scope, &args, 1);
        let parsed = DateTime::parse_from_str(&text, &format)
            .map(|d| d.timestamp_millis())
            .ok()
            .or_else(|| {
                let naive = NaiveDateTime::parse_from_str(&text, &format)
                    .ok()
                    .or_else(|| {
                        NaiveDate::parse_from_str(&text, &format)
                            .ok()
                            .and_then(|d| d.and_hms_opt(0, 0, 0))
                    })?;
                Local
                    .from_local_datetime(&naive)
                    .earliest()
                    .map(|d| d.timestamp_millis())
            });
        match parsed {
            Some(millis) => set_number(scope, &mut rv, millis as f64),
            None => throw(
                scope,
                &format!("parseDate: `{text}` does not match `{pattern}`"),
            ),
        }
    }
}

fn encoding_of(label: &str) -> Option<&'static encoding_rs::Encoding> {
    encoding_rs::Encoding::for_label(label.trim().as_bytes())
}

/// TextEncoder.encode (0), TextDecoder.decode (1) and the name of an encoding label (2).
pub(super) fn text_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    match op(scope, &args) {
        0 => {
            let text = arg(scope, &args, 1);
            rv.set(bytes_value(scope, text.into_bytes()));
        }
        1 => {
            let bytes = bytes_arg(scope, args.get(1));
            let label = arg(scope, &args, 2);
            let Some(encoding) = encoding_of(&label) else {
                return throw_type(scope, &format!("`{label}` is not a text encoding"));
            };
            let (text, _) = encoding.decode_with_bom_removal(&bytes);
            set_text(scope, &mut rv, &text);
        }
        _ => {
            let label = arg(scope, &args, 1);
            match encoding_of(&label) {
                Some(encoding) => set_text(scope, &mut rv, &encoding.name().to_ascii_lowercase()),
                None => throw(scope, &format!("`{label}` is not a text encoding")),
            }
        }
    }
}

/// `new URL(href, base)` (0) and a setter (1): both give every part, in the order of `PARTS`
/// in the prelude.
pub(super) fn url_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    use url::quirks;
    let href = arg(scope, &args, 1);
    let url = if op(scope, &args) == 0 {
        let base = optional_arg(scope, &args, 2);
        let parsed = match &base {
            Some(base) => url::Url::parse(base).and_then(|base| base.join(&href)),
            None => url::Url::parse(&href),
        };
        match parsed {
            Ok(url) => url,
            Err(error) => {
                return throw_type(scope, &format!("`{href}` is not a valid URL: {error}"));
            }
        }
    } else {
        let Ok(mut url) = url::Url::parse(&href) else {
            return throw_type(scope, "not a valid URL");
        };
        let part = arg(scope, &args, 2);
        let value = arg(scope, &args, 3);
        let changed = match part.as_str() {
            "href" => quirks::set_href(&mut url, &value).map_err(|e| e.to_string()),
            "protocol" => {
                quirks::set_protocol(&mut url, &value).map_err(|_| "not a protocol".into())
            }
            "username" => quirks::set_username(&mut url, &value)
                .map_err(|_| "this URL cannot have a username".into()),
            "password" => quirks::set_password(&mut url, &value)
                .map_err(|_| "this URL cannot have a password".into()),
            "host" => quirks::set_host(&mut url, &value).map_err(|_| "not a host".into()),
            "hostname" => {
                quirks::set_hostname(&mut url, &value).map_err(|_| "not a host name".into())
            }
            "port" => quirks::set_port(&mut url, &value).map_err(|_| "not a port".into()),
            "pathname" => {
                quirks::set_pathname(&mut url, &value);
                Ok(())
            }
            "search" => {
                quirks::set_search(&mut url, &value);
                Ok(())
            }
            _ => {
                quirks::set_hash(&mut url, &value);
                Ok(())
            }
        };
        // Browsers ignore a setter given a value they cannot use; so do we, but say why for `href`.
        if let Err(error) = changed
            && part == "href"
        {
            return throw_type(scope, &format!("`{value}` is not a valid URL: {error}"));
        }
        url
    };
    let parts = [
        quirks::href(&url),
        quirks::protocol(&url),
        quirks::username(&url),
        quirks::password(&url),
        quirks::host(&url),
        quirks::hostname(&url),
        quirks::port(&url),
        quirks::pathname(&url),
        quirks::search(&url),
        quirks::hash(&url),
    ];
    let origin = quirks::origin(&url);
    let mut items: Vec<&str> = parts.to_vec();
    items.push(&origin);
    rv.set(text_array(scope, &items));
}

/// `xml.parse` (0: checks the document and gives its text) and `.find(xpath)` (1: every node
/// selected, as [text, xml]).
pub(super) fn xml_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let source = arg(scope, &args, 1);
    if op(scope, &args) == 0 {
        match sxd_document::parser::parse(&source) {
            Ok(package) => {
                let text: String = package
                    .as_document()
                    .root()
                    .children()
                    .iter()
                    .map(|child| match child {
                        sxd_document::dom::ChildOfRoot::Element(e) => {
                            sxd_xpath::nodeset::Node::Element(*e).string_value()
                        }
                        _ => String::new(),
                    })
                    .collect();
                set_text(scope, &mut rv, &text);
            }
            Err(error) => throw(
                scope,
                &format!("xml.parse: the text is not well-formed XML ({error:?})"),
            ),
        }
        return;
    }
    let path = arg(scope, &args, 2);
    let mut texts = Vec::new();
    let mut fragments = Vec::new();
    let query = |fragment| crate::xpath::XPathQuery::new(&path, [], fragment);
    match (query(false), query(true)) {
        (Ok(text), Ok(xml)) => {
            text.select(&source, &mut texts);
            xml.select(&source, &mut fragments);
        }
        (Err(error), _) | (_, Err(error)) => return throw(scope, &format!("`{path}`: {error}")),
    }
    let found: Vec<v8::Local<v8::Value>> = texts
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let xml = fragments.get(i).map_or(text.as_str(), String::as_str);
            text_array(scope, &[text, xml])
        })
        .collect();
    rv.set(v8::Array::new_with_elements(scope, &found).into());
}

/// `files.read` (0) and `files.append` (1); paths are relative to the plan's folder.
pub(super) fn file_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let host = host(scope);
    let relative = arg(scope, &args, 1);
    let path = host.runtime.path(&relative);
    if op(scope, &args) == 0 {
        // What this thread appended must be on disk before it is read back.
        if host.appended.replace(false) {
            host.runtime.flush();
        }
        match bt_plan::archive::read_for_script(&path) {
            Ok(bytes) => set_text(scope, &mut rv, &String::from_utf8_lossy(&bytes)),
            Err(error) => throw(scope, &format!("cannot read {}: {error}", path.display())),
        }
    } else {
        let text = arg(scope, &args, 2);
        host.appended.set(true);
        // An archive is never written to: appends go next to it.
        host.runtime.append(bt_plan::archive::writable(&path), text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc_4231_and_2202() {
        assert_eq!(
            hex(&hmac(
                Algorithm::Sha256,
                b"Jefe",
                b"what do ya want for nothing?"
            )),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert_eq!(
            hex(&hmac(
                Algorithm::Md5,
                b"Jefe",
                b"what do ya want for nothing?"
            )),
            "750c783e6ab0b503eaa86e310a5db738"
        );
        assert_eq!(
            hex(&hmac(
                Algorithm::Sha1,
                &[0xaa; 80],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "aa4ae5e15272d00e95705637ce8a3b55ed402112"
        );
        assert!(
            algorithm("HmacSHA512").is_ok()
                && algorithm("sha-384").is_ok()
                && algorithm("SHA3").is_err()
        );
    }
}
