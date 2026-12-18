//! A readable result name for a request, made of its address: the path, with every part that
//! changes per request, user or run replaced by a placeholder, so requests of one kind share a
//! name and their results one row. Importers write it as a request's `name`; `bt check` suggests
//! it for a request whose address would make a result of its own each time.
//!
//! - Only the path: no scheme, host, port, query or fragment. An empty path is `/`.
//! - `{token}`: a segment with `@`, a UUID, a JWT, base64 (20 characters or more with upper and
//!   lower case and digits), or a word of 12 or more letters and digits mixed.
//! - `{hash}`: hexadecimal words of at least eight characters with letters.
//! - `{ts}`: 10- or 13-digit Unix timestamps before 2100.
//! - `{id}`: a word of 5 or more digits. Words are split at `-`, `_`, `.`, `~`, `+` and `,`,
//!   so a file name keeps its words and extension: `audio-stream-1-{id}.m4s`, `app.{hash}.js`.
//!   Short numbers (`/v2/`, `/2/`) stay.
//! - `{name}` for a plan variable `${name}` (the innermost variable of a function call), and
//!   `{secret}` for a secret (`${__bt_secret.NAME}` and its encoded forms).
//! - Percent-encoded text is judged decoded and kept as written.
//! - At most [`MAX_LENGTH`] characters: middle segments give way to `…`; the last one stays.

/// The longest name, in characters.
pub const MAX_LENGTH: usize = 96;

/// A request's readable name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestName {
    /// The path with placeholders.
    pub name: String,
    /// The host the address names, without port or user; none for a path.
    pub host: Option<String>,
    /// Whether the address has a part that changes: a variable, or a segment the name replaced.
    pub varies: bool,
}

// Placeholders are marked with these while the address is taken apart.
const OPEN: char = '\u{1}';
const CLOSE: char = '\u{2}';

/// The readable name of `address`, plan text (`${name}` a variable, `$${` a literal `${`): a
/// full URL, a path, or a path after a leading `${base}` variable.
pub fn request_name(address: &str) -> RequestName {
    let (marked, mut varies) = mark_variables(address);
    let end = marked.find(['?', '#']).unwrap_or(marked.len());
    let mut rest = &marked[..end];
    let mut host = None;
    if let Some(at) = rest.find("://") {
        let after = &rest[at + 3..];
        let cut = after.find('/').unwrap_or(after.len());
        let authority = &after[..cut];
        let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
        let name = if authority.starts_with('[') {
            authority.split_inclusive(']').next().unwrap_or(authority)
        } else {
            authority.split(':').next().unwrap_or(authority)
        };
        host = Some(unmark(name));
        rest = &after[cut..];
    } else if rest.starts_with(OPEN)
        && let Some(close) = rest.find(CLOSE)
        && rest[close + CLOSE.len_utf8()..].starts_with('/')
    {
        // `${base}/path`: the variable is where the requests go, not a part of the path.
        rest = &rest[close + CLOSE.len_utf8()..];
        varies = rest.contains(OPEN) || marked[end..].contains(OPEN);
    }
    if rest.is_empty() || rest == "/" {
        return RequestName {
            name: "/".into(),
            host,
            varies,
        };
    }
    let mut segments: Vec<String> = Vec::new();
    for segment in rest.split('/') {
        let (text, changed) = segment_name(segment);
        varies |= changed;
        segments.push(text);
    }
    let mut name = segments.join("/");
    if !name.starts_with('/') {
        name.insert(0, '/');
    }
    RequestName {
        name: shorten(&unmark(&name)),
        host,
        varies,
    }
}

/// The address with each variable as a marked placeholder, and whether it has one.
fn mark_variables(address: &str) -> (String, bool) {
    let mut out = String::with_capacity(address.len());
    let mut varies = false;
    let mut rest = address;
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        if let Some(literal) = after.strip_prefix("${") {
            out.push_str("${");
            rest = literal;
            continue;
        }
        let Some(inner) = after.strip_prefix('{') else {
            out.push('$');
            rest = after;
            continue;
        };
        let Some(close) = closing(inner) else {
            out.push('$');
            rest = after;
            continue;
        };
        out.push(OPEN);
        out.push_str(&label(&inner[..close]));
        out.push(CLOSE);
        varies = true;
        rest = &inner[close + 1..];
    }
    out.push_str(rest);
    (out, varies)
}

/// Where the `}` is that closes a `${` whose content starts `text`.
fn closing(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (i, c) in text.char_indices() {
        match c {
            '{' => depth += 1,
            '}' if depth == 0 => return Some(i),
            '}' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// The placeholder word of a variable's content: the variable, the innermost variable of a
/// call, `secret` for a secret.
fn label(inner: &str) -> String {
    if inner.contains("__bt_secret") {
        return "secret".into();
    }
    if let Some(at) = inner.rfind("${") {
        let nested = &inner[at + 2..];
        if let Some(close) = closing(nested) {
            return label(&nested[..close]);
        }
    }
    let name = inner.trim();
    let name = name
        .rsplit(['.', '(', ' '])
        .find(|part| !part.is_empty())
        .unwrap_or(name)
        .trim_end_matches(')');
    let clean: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
        .collect();
    if clean.is_empty() {
        "value".into()
    } else {
        clean
    }
}

fn unmark(text: &str) -> String {
    text.replace(OPEN, "{").replace(CLOSE, "}")
}

fn percent_decoded(text: &str) -> String {
    if !text.contains('%') {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(byte) = text
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

fn is_uuid(text: &str) -> bool {
    let groups: Vec<&str> = text.split('-').collect();
    groups.len() == 5
        && groups
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(g, n)| g.len() == n && g.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// `text` with every UUID in it written as `{token}`, and whether there was one. A UUID is not
/// part of a longer run of letters and digits.
fn without_uuids(text: &str) -> (String, bool) {
    const LENGTH: usize = 36;
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let (mut at, mut copied, mut found) = (0, 0, false);
    while at + LENGTH <= bytes.len() {
        let alone = |b: Option<&u8>| b.is_none_or(|b| !b.is_ascii_alphanumeric());
        if text.is_char_boundary(at)
            && text.is_char_boundary(at + LENGTH)
            && is_uuid(&text[at..at + LENGTH])
            && alone(at.checked_sub(1).and_then(|before| bytes.get(before)))
            && alone(bytes.get(at + LENGTH))
        {
            out.push_str(&text[copied..at]);
            out.push_str("{token}");
            at += LENGTH;
            copied = at;
            found = true;
        } else {
            at += 1;
        }
    }
    out.push_str(&text[copied..]);
    (out, found)
}

fn base64_like(text: &str) -> bool {
    text.len() >= 20
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+=_-".contains(&b))
        && text.bytes().any(|b| b.is_ascii_uppercase())
        && text.bytes().any(|b| b.is_ascii_lowercase())
        && text.bytes().any(|b| b.is_ascii_digit())
}

/// A word of a segment as the name writes it.
fn word_name(word: &str) -> Option<&'static str> {
    let digits = word.bytes().filter(u8::is_ascii_digit).count();
    let letters = word.chars().filter(|c| c.is_alphabetic()).count();
    if digits == word.len() && digits >= 5 {
        let seconds = match word.len() {
            10 | 13 => word[..10].parse::<u64>().ok(),
            _ => None,
        };
        if matches!(seconds, Some(946684800..=4102444799)) {
            Some("{ts}")
        } else {
            Some("{id}")
        }
    } else if word.len() >= 8 && word.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some("{hash}")
    } else if word.len() >= 12
        && digits > 0
        && letters > 0
        && digits + letters == word.chars().count()
    {
        Some("{token}")
    } else {
        None
    }
}

/// A path segment as the name writes it, and whether a part of it was replaced.
fn segment_name(segment: &str) -> (String, bool) {
    if segment.contains(OPEN) {
        return (segment.to_owned(), false);
    }
    let decoded = percent_decoded(segment);
    let whole = decoded.contains('@') || is_uuid(&decoded) || base64_like(&decoded) || {
        // A JWT: three base64url parts.
        let parts: Vec<&str> = decoded.split('.').collect();
        parts.len() == 3
            && parts.iter().all(|p| {
                p.len() >= 8
                    && p.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            })
    };
    if whole {
        return ("{token}".into(), true);
    }
    // A UUID inside a longer segment (`P~<uuid>`, `<uuid>.json`) is one token, not its groups.
    let (decoded, mut changed) = without_uuids(&decoded);
    let mut out = String::with_capacity(decoded.len());
    let mut word = String::new();
    let mut flush = |word: &mut String, out: &mut String| {
        match word_name(word) {
            Some(placeholder) => {
                out.push_str(placeholder);
                changed = true;
            }
            None => out.push_str(word),
        }
        word.clear();
    };
    for c in decoded.chars() {
        if matches!(c, '-' | '_' | '.' | '~' | '+' | ',') {
            flush(&mut word, &mut out);
            out.push(c);
        } else {
            word.push(c);
        }
    }
    flush(&mut word, &mut out);
    if changed {
        (out, true)
    } else {
        // Unchanged: as written, encoded or not.
        (segment.to_owned(), false)
    }
}

/// A name of at most [`MAX_LENGTH`] characters: the first and last segments, and as many
/// before the last as fit, the others as `…`.
fn shorten(name: &str) -> String {
    if name.chars().count() <= MAX_LENGTH {
        return name.to_owned();
    }
    let segments: Vec<&str> = name.split('/').collect();
    let last = segments.last().copied().unwrap_or("");
    let mut kept: Vec<&str> = Vec::new();
    let length = |kept: &[&str]| kept.iter().map(|s| s.chars().count() + 1).sum::<usize>();
    for segment in &segments[..segments.len().saturating_sub(1)] {
        if length(&kept) + segment.chars().count() + last.chars().count() + 3 > MAX_LENGTH {
            break;
        }
        kept.push(segment);
    }
    let mut out = kept.join("/");
    out.push_str("/…/");
    out.push_str(last);
    if out.chars().count() > MAX_LENGTH {
        out = out.chars().take(MAX_LENGTH - 1).collect::<String>() + "…";
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_replace_what_changes_and_keep_the_rest() {
        let name = |address: &str| request_name(address).name;
        for (address, expected) in [
            (
                "https://cdn03.tv.example/bpk-token/1ah@1t4ouzzl01rgh1av2hvs333it14uxdno1blzvaba/dash/combined/2/161228022047873/audio-stream-1-161627778288129.m4s",
                "/bpk-token/{token}/dash/combined/2/{id}/audio-stream-1-{id}.m4s",
            ),
            (
                "/api/orders/550e8400-e29b-41d4-a716-446655440000/items",
                "/api/orders/{token}/items",
            ),
            // A UUID with something before or after it.
            (
                "/guide/2/details/P~0a1b2c3d-e634-11f1-b2b8-0123456789ab",
                "/guide/2/details/P~{token}",
            ),
            (
                "/files/550e8400-e29b-41d4-a716-446655440000.json",
                "/files/{token}.json",
            ),
            ("/objects/0123456789abcdef0123", "/objects/{hash}"),
            (
                "/s/eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N",
                "/s/{token}",
            ),
            ("/api/v2/users/42/posts/7", "/api/v2/users/42/posts/7"),
            ("/static/app.3f9a1c2b.js", "/static/app.{hash}.js"),
            ("/static/app.deadbeef.js", "/static/app.{hash}.js"),
            (
                "/events/1700000000/item-1700000000123",
                "/events/{ts}/item-{ts}",
            ),
            (
                "/files/report%20q3/12345678.pdf",
                "/files/report%20q3/{id}.pdf",
            ),
            ("/zoek/café/bücher", "/zoek/café/bücher"),
            ("https://shop.example", "/"),
            ("https://shop.example/", "/"),
            ("/api/list/", "/api/list/"),
            (
                "/users/${userId}/orders?page=${page}",
                "/users/{userId}/orders",
            ),
            ("/login/${__bt_secret.password}", "/login/{secret}"),
            ("/login/${__bt_secret_url.password}", "/login/{secret}"),
            ("/x/${urlEncode(${token})}", "/x/{token}"),
            ("${baseUrl}/api/items/${id}", "/api/items/{id}"),
            ("/a/b?c=1#d", "/a/b"),
            ("/p/aGVsbG8gd29ybGQgdGhpcyBpcyBCYXNlNjQ", "/p/{token}"),
            ("/user-1234567/avatar", "/user-{id}/avatar"),
            ("/price/$${notavariable}", "/price/${notavariable}"),
        ] {
            assert_eq!(name(address), expected, "{address}");
        }
    }

    #[test]
    fn the_name_says_whether_the_address_changes_and_names_its_host() {
        let fixed = request_name("/api/v2/users");
        assert!(!fixed.varies && fixed.host.is_none());
        let full = request_name("https://user:pw@cdn.example:8443/a/161228022047873");
        assert!(full.varies);
        assert_eq!(full.host.as_deref(), Some("cdn.example"));
        assert!(request_name("/a/${b}").varies);
        assert!(!request_name("${base}/a").varies);
        assert!(request_name("${base}/a?page=${page}").varies);
    }

    #[test]
    fn long_names_keep_their_first_and_last_segments() {
        let address = format!(
            "/{}/end.js",
            (0..40)
                .map(|i| format!("part{i}"))
                .collect::<Vec<_>>()
                .join("/")
        );
        let name = request_name(&address).name;
        assert!(name.chars().count() <= MAX_LENGTH, "{name}");
        assert!(
            name.starts_with("/part0/") && name.ends_with("/…/end.js"),
            "{name}"
        );
    }
}
