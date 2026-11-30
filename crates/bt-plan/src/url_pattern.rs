//! The URL patterns of a browser flow's `block` and `ignore` settings.
//!
//! A pattern without a `/` is a **host pattern**: `example.com` matches that host and every
//! subdomain of it, `*.example.com` only its subdomains, with an optional `:port`; any scheme.
//! Any other pattern is a **URL glob**, matched against the whole URL without its fragment:
//! `*` matches any characters but `/`, `**` any characters, every other character itself. A
//! glob that starts with neither `http://`, `https://`, `*://` nor `**` starts with a host and
//! matches either scheme (`cdn.example.com/fonts/**`).
//!
//! Scheme and host are matched without regard to case (browsers send them in lower case), the
//! rest of the URL as written. A port is the URL's port, or its scheme's default (80 for http,
//! 443 for https) when it names none. A host pattern without a port matches any port.
//!
//! This is the only implementation of the language. The glue that matches requests in the
//! browser (`bt-engine`'s `script/browser.js`) runs the regular expression [`UrlPattern::regex`]
//! gives, with JavaScript's `RegExp`; the expression is written so that the `regex` crate and
//! `RegExp` read it the same way, and both run one table of cases
//! (`tests/url-patterns.json`).

/// A checked pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlPattern {
    /// As written.
    pub source: String,
    kind: Kind,
    /// A regular expression on the whole URL.
    regex: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    /// A host (lower case), whether it matches only its subdomains, and a port.
    Host {
        host: String,
        subdomains_only: bool,
        port: Option<u16>,
    },
    /// The glob, with `*://` put in front when it starts with a host, scheme and host lower
    /// case.
    Glob(String),
}

/// What an error message shows as valid patterns.
const EXAMPLES: &str = "for example `google-analytics.com`, `*.doubleclick.net` or `https://cdn.example.com/**/*.woff2`";

impl UrlPattern {
    /// Checks `source`; the error says what is wrong and shows valid patterns.
    pub fn parse(source: &str) -> Result<UrlPattern, String> {
        let fail = |why: &str| Err(format!("`{source}` {why}; {EXAMPLES}"));
        if source.trim().is_empty() {
            return Err(format!("a pattern cannot be empty; {EXAMPLES}"));
        }
        if let Some(c) = source.chars().find(|c| c.is_whitespace() || c.is_control()) {
            return fail(&format!(
                "contains {c:?}, which a request URL never does: the browser percent-encodes it (`%20` for a space)"
            ));
        }
        if source.contains('#') {
            return fail(
                "contains `#`: request URLs are matched without their fragment, so it can never match",
            );
        }
        if source.contains('{') || source.contains('}') {
            return fail(
                "contains `{` or `}`: alternatives such as `{a,b}` are not supported; write one pattern for each",
            );
        }
        if let Some(c) = source
            .chars()
            .find(|c| matches!(c, '"' | '<' | '>' | '`' | '\\'))
        {
            return fail(&format!(
                "contains `{c}`, which a request URL never does: the browser percent-encodes it"
            ));
        }
        if source.contains("***") {
            return fail(
                "has three `*` in a row: `*` matches any characters but `/`, `**` any characters",
            );
        }
        let kind = if source.contains('/') {
            glob(source)?
        } else {
            host(source)?
        };
        let regex = match &kind {
            Kind::Host {
                host,
                subdomains_only,
                port,
            } => host_regex(host, *subdomains_only, *port),
            Kind::Glob(glob) => glob_regex(glob),
        };
        Ok(UrlPattern {
            source: source.to_owned(),
            kind,
            regex,
        })
    }

    /// The regular expression on a whole URL that matches what the pattern matches. The
    /// `regex` crate and JavaScript's `RegExp` (without flags) read it the same way.
    pub fn regex(&self) -> &str {
        &self.regex
    }

    /// Whether `url`, without its fragment, matches. For checks and tests; the browser glue
    /// runs [`UrlPattern::regex`].
    pub fn is_match(&self, url: &str) -> bool {
        let url = url.split('#').next().unwrap_or(url);
        regex::Regex::new(&self.regex).is_ok_and(|r| r.is_match(url))
    }

    /// The same pattern in the URLPattern syntax of Chromium's `Network.setBlockedURLs`, when
    /// that says exactly the same: a host pattern without a port, or with one that is no
    /// scheme's default. None for the rest.
    pub fn chromium_pattern(&self) -> Option<String> {
        let Kind::Host {
            host,
            subdomains_only,
            port,
        } = &self.kind
        else {
            return None;
        };
        let port = match port {
            None => "*".to_owned(),
            Some(80 | 443) => return None,
            Some(port) => port.to_string(),
        };
        let prefix = if *subdomains_only { "*." } else { "{*.}?" };
        Some(format!("*://{prefix}{host}:{port}/*"))
    }

    /// Patterns for Chromium's `Fetch.enable` (`*` any characters, `?` one, `\` escapes) that
    /// match at least every URL this pattern does: the requests the browser pauses for an
    /// exact check.
    pub fn fetch_patterns(&self) -> Vec<String> {
        match &self.kind {
            Kind::Host {
                host,
                subdomains_only,
                ..
            } => {
                let mut patterns = vec![format!("*://*.{host}*")];
                if !subdomains_only {
                    patterns.insert(0, format!("*://{host}*"));
                }
                patterns
            }
            Kind::Glob(glob) => {
                let mut coarse = String::new();
                for c in glob.chars() {
                    match c {
                        '*' if coarse.ends_with('*') => {}
                        '?' => coarse.push_str("\\?"),
                        c => coarse.push(c),
                    }
                }
                vec![coarse]
            }
        }
    }

    /// Whether it is a host pattern.
    pub fn is_host(&self) -> bool {
        matches!(self.kind, Kind::Host { .. })
    }
}

/// `*.`, a host and a port, all checked.
fn host(source: &str) -> Result<Kind, String> {
    let fail = |why: String| {
        Err(format!(
            "`{source}` {why}; a pattern without `/` is a host pattern (`example.com` or `*.example.com`, optionally with `:port`), one with `/` a URL glob: {EXAMPLES}"
        ))
    };
    let lower = source.to_ascii_lowercase();
    let (subdomains_only, rest) = match lower.strip_prefix("*.") {
        Some(rest) => (true, rest),
        None => (false, lower.as_str()),
    };
    if rest.starts_with('[') {
        return fail(
            "is an IPv6 address, which host patterns do not take: write a URL glob such as `http://[::1]:8080/**`".into(),
        );
    }
    let (name, port) = match rest.rsplit_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (rest, None),
    };
    if name.contains('*') {
        return fail("has a `*` that is not a leading `*.`".into());
    }
    if let Some(c) = name.chars().find(|c| matches!(c, '?' | ':' | '@')) {
        return fail(format!("is not a host name (`{c}` cannot be in one)"));
    }
    if let Some(bad) = name.split('.').find(|label| {
        label.is_empty()
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    }) {
        return fail(if bad.is_empty() {
            "has an empty label (`..`, or a `.` at its start or end)".into()
        } else {
            format!("is not a host name (`{bad}` is not a label of one)")
        });
    }
    let port = match port {
        None => None,
        Some(port) => match port.parse::<u16>() {
            Ok(port) if port > 0 => Some(port),
            _ => {
                return fail(format!(
                    "has `{port}` for its port, which is not 1 to 65535"
                ));
            }
        },
    };
    Ok(Kind::Host {
        host: name.to_owned(),
        subdomains_only,
        port,
    })
}

/// The glob as it is matched: `*://` in front when it starts with a host, scheme and host in
/// lower case.
fn glob(source: &str) -> Result<Kind, String> {
    let fail = |why: &str| Err(format!("`{source}` {why}; {EXAMPLES}"));
    if source.starts_with('/') {
        return fail(
            "starts with `/`: a path alone names no host; write `**/path/**` for any host or `https://example.com/path/**`",
        );
    }
    let scheme_end = source.find("://").filter(|&end| {
        let scheme = &source[..end];
        scheme == "*"
            || scheme
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    });
    let full = match scheme_end {
        Some(end) => {
            let scheme = source[..end].to_ascii_lowercase();
            if !matches!(scheme.as_str(), "http" | "https" | "*") {
                return fail(&format!(
                    "is for `{scheme}:` URLs: only http and https requests are blocked or ignored (a page's WebSocket connections are neither recorded nor blocked)"
                ));
            }
            source.to_owned()
        }
        None if source.starts_with("**") => source.to_owned(),
        None => format!("*://{source}"),
    };
    // Scheme and host in lower case: up to the first `/` after `://`, or the first `/`.
    let scheme = full.find("://").map(|at| &full[..at]);
    let authority_start = scheme.map_or(0, |s| s.len() + 3);
    let authority_end = full[authority_start..]
        .find('/')
        .map_or(full.len(), |at| authority_start + at);
    let authority = &full[authority_start..authority_end];
    if scheme.is_some() && authority.is_empty() {
        return fail("has no host after `://`; write `*` for any host");
    }
    let scheme = scheme.unwrap_or("").to_ascii_lowercase();
    for (named, default) in [("http", ":80"), ("https", ":443")] {
        if scheme == named && authority.ends_with(default) {
            return fail(&format!(
                "names port {}, the default of {named}, which the browser leaves out of URLs, so it can never match; drop `{default}`",
                &default[1..]
            ));
        }
    }
    Ok(Kind::Glob(format!(
        "{}{}",
        full[..authority_end].to_ascii_lowercase(),
        &full[authority_end..]
    )))
}

/// Escapes `c` so that both regular expression flavours read it literally.
fn escape(c: char, out: &mut String) {
    if matches!(
        c,
        '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '|' | '[' | ']' | '{' | '}' | '^' | '$'
    ) {
        out.push('\\');
    }
    out.push(c);
}

fn literal(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        escape(c, &mut out);
    }
    out
}

fn host_regex(host: &str, subdomains_only: bool, port: Option<u16>) -> String {
    // Credentials, then the subdomains, then the host.
    let sub = if subdomains_only {
        "[^/?#@:]+\\."
    } else {
        "(?:[^/?#@:]+\\.)?"
    };
    let host = format!("(?:[^/?#@]*@)?{sub}{}", literal(host));
    let end = "(?:[/?#]|$)";
    match port {
        None => format!("^https?://{host}(?::[0-9]+)?{end}"),
        Some(80) => format!("^(?:http://{host}(?::80)?|https://{host}:80){end}"),
        Some(443) => format!("^(?:https://{host}(?::443)?|http://{host}:443){end}"),
        Some(port) => format!("^https?://{host}:{port}{end}"),
    }
}

fn glob_regex(glob: &str) -> String {
    let mut out = String::from("^");
    let mut chars = glob.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '*' {
            if chars.peek() == Some(&'*') {
                chars.next();
                out.push_str(".*");
            } else {
                out.push_str("[^/]*");
            }
        } else {
            escape(c, &mut out);
        }
    }
    out.push('$');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cases() -> serde_json::Value {
        serde_json::from_str(include_str!("../tests/url-patterns.json")).unwrap()
    }

    /// The shared table, run here with the `regex` crate and in bt-engine with `RegExp`.
    #[test]
    fn the_shared_cases_hold() {
        let cases = cases();
        for case in cases["matches"].as_array().unwrap() {
            let source = case["pattern"].as_str().unwrap();
            let pattern = UrlPattern::parse(source).unwrap_or_else(|e| panic!("{e}"));
            for url in case["match"].as_array().unwrap() {
                let url = url.as_str().unwrap();
                assert!(pattern.is_match(url), "{source} should match {url}");
            }
            for url in case["miss"].as_array().unwrap() {
                let url = url.as_str().unwrap();
                assert!(!pattern.is_match(url), "{source} should not match {url}");
            }
        }
        for case in cases["malformed"].as_array().unwrap() {
            let source = case["pattern"].as_str().unwrap();
            let error = UrlPattern::parse(source).expect_err(source);
            let says = case["says"].as_str().unwrap();
            assert!(error.contains(says), "{source}: {error}");
            assert!(error.contains("for example"), "{source}: {error}");
        }
    }

    #[test]
    fn chromium_gets_host_patterns_whose_port_is_no_default() {
        let chromium = |s: &str| UrlPattern::parse(s).unwrap().chromium_pattern();
        assert_eq!(
            chromium("Google-Analytics.com").as_deref(),
            Some("*://{*.}?google-analytics.com:*/*")
        );
        assert_eq!(
            chromium("*.doubleclick.net").as_deref(),
            Some("*://*.doubleclick.net:*/*")
        );
        assert_eq!(
            chromium("localhost:8080").as_deref(),
            Some("*://{*.}?localhost:8080/*")
        );
        assert_eq!(chromium("example.com:443"), None);
        assert_eq!(chromium("**/collect?*"), None);
    }

    #[test]
    fn fetch_patterns_cover_what_the_pattern_matches() {
        let fetch = |s: &str| UrlPattern::parse(s).unwrap().fetch_patterns();
        assert_eq!(
            fetch("example.com"),
            ["*://example.com*", "*://*.example.com*"]
        );
        assert_eq!(fetch("*.example.com:443"), ["*://*.example.com*"]);
        assert_eq!(fetch("**/collect?*"), ["*/collect\\?*"]);
        assert_eq!(
            fetch("CDN.example.com/Fonts/**/*.woff2"),
            ["*://cdn.example.com/Fonts/*/*.woff2"]
        );
        // For every case of the table: what the pattern matches, a Fetch pattern matches too.
        for case in cases()["matches"].as_array().unwrap() {
            let pattern = UrlPattern::parse(case["pattern"].as_str().unwrap()).unwrap();
            let coarse: Vec<regex::Regex> = pattern
                .fetch_patterns()
                .iter()
                .map(|p| {
                    let mut re = String::from("^");
                    let mut chars = p.chars();
                    while let Some(c) = chars.next() {
                        match c {
                            '*' => re.push_str(".*"),
                            '?' => re.push('.'),
                            '\\' => escape(chars.next().unwrap(), &mut re),
                            c => escape(c, &mut re),
                        }
                    }
                    re.push('$');
                    regex::Regex::new(&re).unwrap()
                })
                .collect();
            for url in case["match"].as_array().unwrap() {
                // Requests reach Chromium's Fetch domain without their fragment.
                let url = url.as_str().unwrap().split('#').next().unwrap();
                assert!(
                    coarse.iter().any(|r| r.is_match(url)),
                    "{}: no Fetch pattern matches {url}",
                    pattern.source
                );
            }
        }
    }
}
