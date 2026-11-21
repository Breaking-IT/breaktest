//! Turns one or more curl commands into a plan.
//!
//! The command is split as a POSIX shell does (quotes, `$'…'`, backslash line continuations;
//! several commands separated by newlines, `;` or `&&`, as browsers write "Copy all as cURL"),
//! its options are read as curl reads them, and the requests go through the HAR converter, so
//! the plan has the same shape as a HAR import.

use crate::har::{AuthSetting, Connection, Entry, Har, Options, Param, Post, ProxySetting};
use std::path::{Path, PathBuf};

/// Options that take a value. Everything else that starts with `-` is a switch.
const SHORT_WITH_VALUE: &str = "HXdFubAexowTmErKyYzCcDQtUP";
const LONG_WITH_VALUE: &[&str] = &[
    "header",
    "request",
    "data",
    "data-raw",
    "data-binary",
    "data-ascii",
    "data-urlencode",
    "json",
    "form",
    "form-string",
    "user",
    "cookie",
    "user-agent",
    "referer",
    "proxy",
    "proxy-user",
    "noproxy",
    "resolve",
    "connect-to",
    "connect-timeout",
    "max-time",
    "cert",
    "key",
    "cert-type",
    "key-type",
    "cacert",
    "capath",
    "pass",
    "url",
    "output",
    "write-out",
    "cookie-jar",
    "dump-header",
    "retry",
    "retry-delay",
    "retry-max-time",
    "limit-rate",
    "max-redirs",
    "interface",
    "local-port",
    "upload-file",
    "range",
    "oauth2-bearer",
    "aws-sigv4",
    "max-filesize",
    "keepalive-time",
    "proto",
    "proto-redir",
    "trace",
    "trace-ascii",
    "stderr",
    "config",
    "ciphers",
    "tls-max",
    "expect100-timeout",
    "happy-eyeballs-timeout-ms",
    "dns-servers",
    "socks5",
    "socks5-hostname",
    "preproxy",
    "request-target",
    "unix-socket",
    "abstract-unix-socket",
    "variable",
    "url-query",
    "etag-save",
    "etag-compare",
    "time-cond",
    "continue-at",
    "proxy-cacert",
    "proxy-cert",
    "proxy-key",
    "output-dir",
    "create-file-mode",
    "speed-limit",
    "speed-time",
    "parallel-max",
    "login-options",
    "sasl-authzid",
    "service-name",
    "proxy-header",
    "hostpubmd5",
    "pubkey",
    "krb",
    "mail-from",
    "mail-rcpt",
    "quote",
    "ftp-port",
    "telnet-option",
    "netrc-file",
    "ech",
    "ipfs-gateway",
];
/// Switches with no effect on what is sent, or with one the plan already has.
const QUIET_SWITCHES: &[&str] = &[
    "silent",
    "show-error",
    "verbose",
    "include",
    "fail",
    "fail-with-body",
    "globoff",
    "no-buffer",
    "progress-bar",
    "no-progress-meter",
    "remote-name",
    "remote-name-all",
    "remote-header-name",
    "create-dirs",
    "raw",
    "tcp-nodelay",
    "tcp-fastopen",
    "path-as-is",
    "styled-output",
    "no-styled-output",
    "ipv4",
    "ipv6",
    "fail-early",
    "location-trusted",
    "basic",
    "no-keepalive",
    "no-sessionid",
    "no-alpn",
    "no-npn",
    "disable",
    "show-headers",
    "retry-all-errors",
    "retry-connrefused",
    "suppress-connect-headers",
    "ssl",
    "ssl-reqd",
    "tlsv1",
    "tlsv1.0",
    "tlsv1.1",
    "tlsv1.2",
    "tlsv1.3",
    "sslv2",
    "sslv3",
    "xattr",
    "junk-session-cookies",
];

/// The words of each command in `text`.
pub fn split_commands(text: &str) -> Result<Vec<Vec<String>>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut commands: Vec<Vec<String>> = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut i = 0;
    let end_word = |word: &mut String, in_word: &mut bool, words: &mut Vec<String>| {
        if *in_word {
            words.push(std::mem::take(word));
            *in_word = false;
        }
    };
    let end_command = |words: &mut Vec<String>, commands: &mut Vec<Vec<String>>| {
        if !words.is_empty() {
            commands.push(std::mem::take(words));
        }
    };
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\\' if chars.get(i + 1) == Some(&'\n') => i += 2,
            '\\' if chars.get(i + 1) == Some(&'\r') && chars.get(i + 2) == Some(&'\n') => i += 3,
            // cmd.exe continuation, as Windows browsers copy it.
            '^' if chars.get(i + 1) == Some(&'\n')
                || (chars.get(i + 1) == Some(&'\r') && chars.get(i + 2) == Some(&'\n')) =>
            {
                i += if chars[i + 1] == '\r' { 3 } else { 2 }
            }
            '\\' => {
                if let Some(&next) = chars.get(i + 1) {
                    word.push(next);
                }
                in_word = true;
                i += 2;
            }
            '\'' => {
                let close = chars[i + 1..]
                    .iter()
                    .position(|&x| x == '\'')
                    .ok_or("a single quote is not closed")?;
                word.extend(&chars[i + 1..i + 1 + close]);
                in_word = true;
                i += close + 2;
            }
            '$' if chars.get(i + 1) == Some(&'\'') => {
                i += 2;
                loop {
                    let Some(&x) = chars.get(i) else {
                        return Err("a $'…' quote is not closed".into());
                    };
                    i += 1;
                    match x {
                        '\'' => break,
                        '\\' => {
                            let Some(&e) = chars.get(i) else {
                                return Err("a $'…' quote is not closed".into());
                            };
                            i += 1;
                            match e {
                                'n' => word.push('\n'),
                                't' => word.push('\t'),
                                'r' => word.push('\r'),
                                'e' | 'E' => word.push('\u{1b}'),
                                '0' => word.push('\0'),
                                'x' | 'u' | 'U' => {
                                    let max = match e {
                                        'x' => 2,
                                        'u' => 4,
                                        _ => 8,
                                    };
                                    let digits: String = chars[i..]
                                        .iter()
                                        .take(max)
                                        .take_while(|d| d.is_ascii_hexdigit())
                                        .collect();
                                    i += digits.len();
                                    match u32::from_str_radix(&digits, 16)
                                        .ok()
                                        .and_then(char::from_u32)
                                    {
                                        Some(decoded) => word.push(decoded),
                                        None => {
                                            word.push('\\');
                                            word.push(e);
                                        }
                                    }
                                }
                                other @ ('\\' | '\'' | '"' | '?') => word.push(other),
                                other => {
                                    word.push('\\');
                                    word.push(other);
                                }
                            }
                        }
                        other => word.push(other),
                    }
                }
                in_word = true;
            }
            '"' => {
                i += 1;
                loop {
                    let Some(&x) = chars.get(i) else {
                        return Err("a double quote is not closed".into());
                    };
                    i += 1;
                    match x {
                        '"' => break,
                        '\\' if matches!(chars.get(i), Some('"' | '\\' | '$' | '`')) => {
                            word.push(chars[i]);
                            i += 1;
                        }
                        '\\' if chars.get(i) == Some(&'\n') => i += 1,
                        other => word.push(other),
                    }
                }
                in_word = true;
            }
            ' ' | '\t' => {
                end_word(&mut word, &mut in_word, &mut words);
                i += 1;
            }
            '\n' | '\r' | ';' => {
                end_word(&mut word, &mut in_word, &mut words);
                end_command(&mut words, &mut commands);
                i += 1;
            }
            '&' | '|' if chars.get(i + 1) == Some(&c) => {
                end_word(&mut word, &mut in_word, &mut words);
                end_command(&mut words, &mut commands);
                i += 2;
            }
            '#' if !in_word => {
                // A comment, to the end of the line.
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            other => {
                word.push(other);
                in_word = true;
                i += 1;
            }
        }
    }
    end_word(&mut word, &mut in_word, &mut words);
    end_command(&mut words, &mut commands);
    // A prompt (`$ curl …`) is not part of the command.
    for command in &mut commands {
        if command.first().is_some_and(|w| w == "$") {
            command.remove(0);
        }
    }
    Ok(commands)
}

/// Text form-encoded as curl's `--data-urlencode` does it.
pub fn form_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// One request read from a command.
#[derive(Debug, Clone, Default)]
struct Command {
    unsupported_auth: Option<String>,
    urls: Vec<String>,
    method: Option<String>,
    headers: Vec<(String, String)>,
    data: Vec<String>,
    json: bool,
    form: Vec<Param>,
    get: bool,
    head: bool,
    upload: Option<String>,
}

fn has_header(headers: &[(String, String)], name: &str) -> bool {
    headers.iter().any(|(n, _)| n.eq_ignore_ascii_case(name))
}

fn set_header(headers: &mut Vec<(String, String)>, name: &str, value: &str) {
    headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
    headers.push((name.to_owned(), value.to_owned()));
}

/// The result of reading curl commands: the requests as a recording, and what was not taken.
pub struct Parsed {
    pub har: Har,
    pub notes: Vec<String>,
}

/// Reads the curl commands in `text`. Files named with `@file` are read relative to `dir`.
pub fn parse(text: &str, dir: &Path) -> Result<Parsed, String> {
    parse_words(split_commands(text)?, Some(dir))
}

/// Reads commands that are already split into words. Without `dir`, `@file` references are
/// not read (reported instead), for callers that must not touch the file system.
pub fn parse_words(commands: Vec<Vec<String>>, dir: Option<&Path>) -> Result<Parsed, String> {
    let mut notes: Vec<String> = Vec::new();
    let mut connection = Connection {
        keep_cookie_headers: true,
        ..Default::default()
    };
    let mut entries = Vec::new();
    let mut found = 0;
    let mut unresolved_origins = Vec::new();
    for words in commands {
        let Some(program) = words.first() else {
            continue;
        };
        let program = program.rsplit(['/', '\\']).next().unwrap_or(program);
        if !matches!(program, "curl" | "curl.exe") {
            notes.push(format!(
                "`{}` is not a curl command and is left out",
                words.join(" ")
            ));
            continue;
        }
        found += 1;
        let command = read_command(&words[1..], dir, &mut connection, &mut notes)?;
        if let Some(method) = &command.unsupported_auth {
            notes.push(format!("curl command {found}: review authentication before replay; `--{method}` is unsupported and its credentials were omitted"));
            for raw in &command.urls {
                let url = url::Url::parse(&with_scheme(raw)).map_err(|_| {
                    format!("curl command {found}: invalid URL for unresolved authentication")
                })?;
                if !url.username().is_empty() || url.password().is_some() {
                    return Err(format!(
                        "curl command {found}: remove credentials embedded in the URL before importing unsupported authentication"
                    ));
                }
                unresolved_origins.push(format!("{}/", url.origin().ascii_serialization()));
            }
        }
        for url in &command.urls {
            entries.push(entry(&command, url, entries.len(), &connection, &mut notes));
        }
    }
    if connection
        .auth
        .iter()
        .any(|auth| unresolved_origins.contains(&auth.url))
    {
        return Err("cannot combine unresolved and configured authentication for the same origin in a shared profile; import the commands separately".into());
    }
    if found == 0 {
        return Err("no curl command found; paste a command that starts with `curl`".into());
    }
    if entries.is_empty() {
        return Err("the curl command has no URL".into());
    }
    notes.sort();
    notes.dedup();
    Ok(Parsed {
        har: Har {
            entries,
            connection,
        },
        notes,
    })
}

fn read_file(dir: Option<&Path>, name: &str, notes: &mut Vec<String>) -> Option<String> {
    let Some(dir) = dir else {
        notes.push(format!(
            "`@{name}` is not read here; add the file's content to the request"
        ));
        return None;
    };
    if name == "-" {
        notes.push(
            "data read from standard input (`@-`) is not in the command; the body is left empty"
                .into(),
        );
        return None;
    }
    let path: PathBuf = dir.join(name);
    match std::fs::read(&path) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) => Some(text),
            Err(_) => {
                notes.push(format!(
                    "`{name}` is not text; send it with `body: {{file: {name}}}` instead"
                ));
                None
            }
        },
        Err(_) => {
            notes.push(format!(
                "cannot read `{name}`; the body that refers to it is left empty"
            ));
            None
        }
    }
}

fn seconds_to_ms(value: &str, option: &str, notes: &mut Vec<String>) -> Option<u64> {
    match value.trim().parse::<f64>() {
        Ok(seconds) if seconds >= 0.0 => Some((seconds * 1000.0).round() as u64),
        _ => {
            notes.push(format!(
                "`--{option} {value}` is not a number of seconds and is left out"
            ));
            None
        }
    }
}

fn read_command(
    words: &[String],
    dir: Option<&Path>,
    connection: &mut Connection,
    notes: &mut Vec<String>,
) -> Result<Command, String> {
    let mut command = Command::default();
    let mut user: Option<String> = None;
    let mut digest = false;
    let mut i = 0;
    let mut options_done = false;
    while i < words.len() {
        let word = &words[i];
        i += 1;
        // Normalise every option to (long name, value).
        let (name, inline): (String, Option<String>) = if options_done
            || !word.starts_with('-')
            || word == "-"
        {
            command.urls.push(word.clone());
            continue;
        } else if word == "--" {
            options_done = true;
            continue;
        } else if let Some(long) = word.strip_prefix("--") {
            match long.split_once('=') {
                Some((n, v)) if LONG_WITH_VALUE.contains(&n) => (n.to_owned(), Some(v.to_owned())),
                _ => (long.to_owned(), None),
            }
        } else {
            // Short options, possibly combined (`-sSL`) or with the value attached (`-XPOST`).
            let flags: Vec<char> = word[1..].chars().collect();
            let mut expanded = Vec::new();
            let mut k = 0;
            while k < flags.len() {
                let flag = flags[k];
                if SHORT_WITH_VALUE.contains(flag) {
                    let rest: String = flags[k + 1..].iter().collect();
                    expanded.push((flag, if rest.is_empty() { None } else { Some(rest) }));
                    break;
                }
                expanded.push((flag, None));
                k += 1;
            }
            let last = expanded.len() - 1;
            for (index, (flag, attached)) in expanded.into_iter().enumerate() {
                let long = short_name(flag);
                let value = if SHORT_WITH_VALUE.contains(flag) && index == last {
                    match attached {
                        Some(v) => Some(v),
                        None => {
                            let v = words
                                .get(i)
                                .cloned()
                                .ok_or(format!("-{flag} needs a value"))?;
                            i += 1;
                            Some(v)
                        }
                    }
                } else {
                    None
                };
                apply(
                    &mut command,
                    connection,
                    &mut user,
                    &mut digest,
                    &long,
                    value.as_deref(),
                    dir,
                    notes,
                );
            }
            continue;
        };
        let value = if LONG_WITH_VALUE.contains(&name.as_str()) {
            match inline {
                Some(v) => Some(v),
                None => {
                    let v = words
                        .get(i)
                        .cloned()
                        .ok_or(format!("--{name} needs a value"))?;
                    i += 1;
                    Some(v)
                }
            }
        } else {
            None
        };
        apply(
            &mut command,
            connection,
            &mut user,
            &mut digest,
            &name,
            value.as_deref(),
            dir,
            notes,
        );
    }
    if let Some(user) = user.filter(|_| command.unsupported_auth.is_none()) {
        let (username, password) = user.split_once(':').map(|(u, p)| (u.to_owned(), p.to_owned())).unwrap_or_else(|| {
            notes.push("`-u` gives no password; curl would ask for it. Fill in `password` under the profile's `http.auth`".into());
            (user.clone(), String::new())
        });
        for url in &command.urls {
            let url = url::Url::parse(&with_scheme(url))
                .map_err(|_| "invalid URL for curl authentication")?;
            // The engine matches URL prefixes. End the authority at a slash so another host
            // whose name starts the same way cannot inherit this credential.
            let origin = format!("{}/", url.origin().ascii_serialization());
            if !connection
                .auth
                .iter()
                .any(|a| a.url == origin && a.username == username)
            {
                connection.auth.push(AuthSetting {
                    url: origin,
                    username: username.clone(),
                    password: password.clone(),
                    digest,
                });
            }
        }
    }
    Ok(command)
}

fn short_name(flag: char) -> String {
    match flag {
        'H' => "header",
        'X' => "request",
        'd' => "data",
        'F' => "form",
        'u' => "user",
        'b' => "cookie",
        'A' => "user-agent",
        'e' => "referer",
        'x' => "proxy",
        'o' => "output",
        'w' => "write-out",
        'T' => "upload-file",
        'm' => "max-time",
        'E' => "cert",
        'r' => "range",
        'K' => "config",
        'U' => "proxy-user",
        'c' => "cookie-jar",
        'D' => "dump-header",
        'C' => "continue-at",
        'L' => "location",
        'k' => "insecure",
        'G' => "get",
        'I' => "head",
        's' => "silent",
        'S' => "show-error",
        'v' => "verbose",
        'i' => "include",
        'f' => "fail",
        'g' => "globoff",
        'O' => "remote-name",
        'N' => "no-buffer",
        'J' => "remote-header-name",
        '0' => "http1.0",
        '4' => "ipv4",
        '6' => "ipv6",
        '#' => "progress-bar",
        'y' => "speed-time",
        'Y' => "speed-limit",
        'z' => "time-cond",
        'Q' => "quote",
        't' => "telnet-option",
        'P' => "ftp-port",
        'j' => "junk-session-cookies",
        other => return format!("-{other}"),
    }
    .to_owned()
}

#[allow(clippy::too_many_arguments)]
fn apply(
    command: &mut Command,
    connection: &mut Connection,
    user: &mut Option<String>,
    digest: &mut bool,
    name: &str,
    value: Option<&str>,
    dir: Option<&Path>,
    notes: &mut Vec<String>,
) {
    let value = value.unwrap_or("");
    match name {
        "url" => command.urls.push(value.to_owned()),
        "request" => command.method = Some(value.to_ascii_uppercase()),
        "header" => {
            if let Some(file) = value.strip_prefix('@') {
                if let Some(text) = read_file(dir, file, notes) {
                    for line in text.lines().filter(|l| !l.trim().is_empty()) {
                        apply(command, connection, user, digest, "header", Some(line), dir, notes);
                    }
                }
            } else if let Some((n, v)) = value.split_once(':') {
                let v = v.trim();
                // `Name:` with nothing after it removes a header curl would add.
                if !v.is_empty() {
                    command.headers.push((n.trim().to_owned(), v.to_owned()));
                }
            } else if let Some(n) = value.strip_suffix(';') {
                command.headers.push((n.trim().to_owned(), String::new()));
            }
        }
        "data" | "data-ascii" => match value.strip_prefix('@') {
            Some(file) => {
                if let Some(text) = read_file(dir, file, notes) {
                    command.data.push(text.replace(['\r', '\n'], ""));
                }
            }
            None => command.data.push(value.to_owned()),
        },
        "data-binary" | "json" => {
            if name == "json" {
                command.json = true;
            }
            match value.strip_prefix('@') {
                Some(file) => {
                    if let Some(text) = read_file(dir, file, notes) {
                        command.data.push(text);
                    }
                }
                None => command.data.push(value.to_owned()),
            }
        }
        "data-raw" => command.data.push(value.to_owned()),
        "data-urlencode" => {
            // `content`, `=content`, `name=content`, `@file` or `name@file`.
            let encoded = if let Some(content) = value.strip_prefix('=') {
                form_encode(content)
            } else if let Some((key, content)) = value.split_once('=').filter(|(k, _)| !k.contains('@')) {
                format!("{key}={}", form_encode(content))
            } else if let Some((key, file)) = value.split_once('@') {
                let content = read_file(dir, file, notes).unwrap_or_default();
                if key.is_empty() { form_encode(&content) } else { format!("{key}={}", form_encode(&content)) }
            } else {
                form_encode(value)
            };
            command.data.push(encoded);
        }
        "form" | "form-string" => {
            let Some((field, rest)) = value.split_once('=') else {
                notes.push(format!("`-F {value}` has no `=` and is left out"));
                return;
            };
            if name == "form" && (rest.starts_with('@') || rest.starts_with('<')) {
                let mut parts = rest[1..].split(';');
                let file = parts.next().unwrap_or("").trim_matches('"').to_owned();
                let mut content_type = None;
                let mut file_name = Path::new(&file).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| file.clone());
                for part in parts {
                    match part.split_once('=') {
                        Some(("type", t)) => content_type = Some(t.to_owned()),
                        Some(("filename", f)) => file_name = f.trim_matches('"').to_owned(),
                        _ => {}
                    }
                }
                let content = read_file(dir, &file, notes).unwrap_or_default();
                if rest.starts_with('<') {
                    command.form.push(Param { name: field.to_owned(), value: content, file_name: None, content_type });
                } else {
                    command.form.push(Param { name: field.to_owned(), value: content, file_name: Some(file_name), content_type });
                }
            } else {
                let (text, content_type) = match rest.split_once(";type=") {
                    Some((t, ct)) if name == "form" => (t.to_owned(), Some(ct.to_owned())),
                    _ => (rest.to_owned(), None),
                };
                command.form.push(Param { name: field.to_owned(), value: text.trim_matches('"').to_owned(), file_name: None, content_type });
            }
        }
        "get" => command.get = true,
        "head" => command.head = true,
        "upload-file" => command.upload = Some(value.to_owned()),
        "user" => *user = Some(value.to_owned()),
        "digest" => *digest = true,
        "ntlm" | "ntlm-wb" | "negotiate" | "anyauth" | "aws-sigv4" => command.unsupported_auth = Some(name.to_owned()),
        "oauth2-bearer" => command.headers.push(("Authorization".into(), format!("Bearer {value}"))),
        "cookie" => {
            if value.contains('=') {
                command.headers.push(("Cookie".into(), value.to_owned()));
            } else {
                notes.push(format!("`-b {value}` reads cookies from a file, which is left out; the plan's cookie manager keeps the cookies servers set"));
            }
        }
        "user-agent" => command.headers.push(("User-Agent".into(), value.to_owned())),
        "referer" => {
            let referer = value.trim_end_matches(";auto").trim_start_matches(";auto");
            if !referer.is_empty() {
                command.headers.push(("Referer".into(), referer.to_owned()));
            }
        }
        "proxy" => {
            if value.is_empty() {
                connection.proxy = None;
                return;
            }
            let url = if value.contains("://") { value.to_owned() } else { format!("http://{value}") };
            let (scheme, rest) = url.split_once("://").unwrap_or(("http", &url));
            let (credentials, host) = rest.rsplit_once('@').map(|(c, h)| (Some(c), h)).unwrap_or((None, rest));
            if !matches!(scheme, "http" | "https") {
                notes.push(format!("the {scheme} proxy `{value}` is written as given; the engine supports HTTP proxies"));
            }
            let proxy = connection.proxy.get_or_insert_with(ProxySetting::default);
            proxy.url = format!("{scheme}://{}", host.trim_end_matches('/'));
            if let Some(credentials) = credentials {
                let (u, p) = credentials.split_once(':').unwrap_or((credentials, ""));
                proxy.username = Some(percent_decode(u));
                proxy.password = Some(percent_decode(p));
            }
        }
        "proxy-user" => {
            let proxy = connection.proxy.get_or_insert_with(ProxySetting::default);
            let (u, p) = value.split_once(':').unwrap_or((value, ""));
            proxy.username = Some(u.to_owned());
            proxy.password = Some(p.to_owned());
        }
        "noproxy" => {
            let proxy = connection.proxy.get_or_insert_with(ProxySetting::default);
            proxy.exclude = value.split(',').map(str::trim).filter(|h| !h.is_empty()).map(str::to_owned).collect();
        }
        "resolve" => {
            // host:port:address[,address…]; `+` marks a temporary entry.
            let entry = value.trim_start_matches('+');
            let mut parts = entry.splitn(3, ':');
            match (parts.next(), parts.next(), parts.next()) {
                (Some(host), Some(_port), Some(addresses)) if host != "*" => {
                    let first = addresses.split(',').next().unwrap_or("").trim_matches(['[', ']']);
                    if first.parse::<std::net::IpAddr>().is_ok() {
                        connection.hosts.retain(|(h, _)| h != host);
                        connection.hosts.push((host.to_owned(), first.to_owned()));
                        if addresses.contains(',') {
                            notes.push(format!("`--resolve {value}`: only the first address is used"));
                        }
                    } else {
                        notes.push(format!("`--resolve {value}` does not end in an IP address and is left out"));
                    }
                }
                _ => notes.push(format!("`--resolve {value}` is not host:port:address and is left out")),
            }
        }
        "connect-to" => notes.push(format!("`--connect-to {value}` is left out; use the profile's `http.hosts` to send a host name to another address")),
        "connect-timeout" => connection.connect_timeout_ms = seconds_to_ms(value, name, notes).or(connection.connect_timeout_ms),
        "max-time" => connection.response_timeout_ms = seconds_to_ms(value, name, notes).or(connection.response_timeout_ms),
        "location" => connection.follow_redirects = true,
        "insecure" => notes.push("`-k`: certificates are not checked only when the plan runs with `bt run --insecure`".into()),
        "compressed" => {}
        "cert" => {
            // file[:password]; a Windows path `C:\…` keeps its colon.
            let (file, password) = match value.rsplit_once(':') {
                Some((f, p)) if !(f.len() == 1 && p.starts_with('\\')) => (f.to_owned(), Some(p.to_owned())),
                _ => (value.to_owned(), None),
            };
            if password.is_some() {
                notes.push("the client certificate's password is left out; the engine reads unencrypted PEM keys".into());
            }
            let key = connection.client_certificate.as_ref().map(|(_, k)| k.clone()).filter(|k| !k.is_empty());
            connection.client_certificate = Some((file.clone(), key.unwrap_or(file)));
        }
        "key" => {
            let cert = connection.client_certificate.as_ref().map(|(c, _)| c.clone()).unwrap_or_default();
            connection.client_certificate = Some((cert, value.to_owned()));
        }
        "cert-type" | "key-type" if !value.eq_ignore_ascii_case("pem") => notes.push(format!("`--{name} {value}`: the engine reads PEM files; convert the certificate to PEM")),
        "cacert" | "capath" => notes.push(format!("`--{name}` is left out; add the certificate authority to the system's trust store, or run with `--insecure`")),
        "http1.0" => notes.push("`--http1.0` is sent as HTTP/1.1".into()),
        "http1.1" => connection.version = Some("1.1".into()),
        "http2" | "http2-prior-knowledge" => connection.version = Some("2".into()),
        "http3" | "http3-only" => connection.version = Some("3".into()),
        "url-query" => {
            for url in &mut command.urls {
                url.push(if url.contains('?') { '&' } else { '?' });
                url.push_str(value.trim_start_matches('+'));
            }
        }
        "config" => notes.push(format!("`-K {value}`: options in a config file are left out")),
        "output" | "write-out" | "cookie-jar" | "dump-header" | "stderr" | "trace" | "trace-ascii" | "output-dir" | "retry" | "retry-delay" | "retry-max-time" | "limit-rate"
        | "max-redirs" | "keepalive-time" | "create-file-mode" | "parallel-max" | "speed-limit" | "speed-time" | "etag-save" | "etag-compare" => {}
        other if QUIET_SWITCHES.contains(&other) || other.starts_with("tlsv") || other.starts_with("ssl") || other.starts_with("no-") => {}
        other if LONG_WITH_VALUE.contains(&other) => notes.push(format!("`--{other} {value}` is left out")),
        other => notes.push(format!("`{}{other}` is not known and is left out", if other.starts_with('-') { "" } else { "--" })),
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(
                std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("zz"),
                16,
            ) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn with_scheme(url: &str) -> String {
    if url.contains("://") {
        url.to_owned()
    } else {
        format!("http://{url}")
    }
}

fn entry(
    command: &Command,
    url: &str,
    index: usize,
    _connection: &Connection,
    notes: &mut Vec<String>,
) -> Entry {
    let mut url = with_scheme(url);
    let mut headers = command.headers.clone();
    let body = command.data.join("&");
    let has_data = !command.data.is_empty();
    let mut post = None;
    let mut method = if command.head { "HEAD" } else { "GET" }.to_owned();
    if command.get && has_data {
        url.push(if url.contains('?') { '&' } else { '?' });
        url.push_str(&body);
    } else if !command.form.is_empty() {
        method = "POST".into();
        if has_data {
            notes.push(
                "`-d` and `-F` together: curl refuses this; the `-d` data is left out".into(),
            );
        }
        post = Some(Post {
            base64_encoded: false,
            mime: "multipart/form-data".into(),
            text: None,
            params: command.form.clone(),
        });
    } else if has_data {
        method = "POST".into();
        if command.json {
            if !has_header(&headers, "content-type") {
                headers.push(("Content-Type".into(), "application/json".into()));
            }
            if !has_header(&headers, "accept") {
                headers.push(("Accept".into(), "application/json".into()));
            }
        } else if !has_header(&headers, "content-type") {
            headers.push((
                "Content-Type".into(),
                "application/x-www-form-urlencoded".into(),
            ));
        }
        let mime = headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case("content-type"))
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        post = Some(Post {
            base64_encoded: false,
            mime,
            text: Some(body),
            params: Vec::new(),
        });
    } else if let Some(file) = &command.upload {
        method = "PUT".into();
        notes.push(format!("`-T {file}`: the file is sent as the body; it is referred to as `body: {{file: {file}}}` only after you change the request"));
        post = Some(Post {
            base64_encoded: false,
            mime: String::new(),
            text: None,
            params: Vec::new(),
        });
    }
    if let Some(explicit) = &command.method {
        method = explicit.clone();
    }
    if let Some(Post { mime, .. }) = &post {
        if mime.starts_with("multipart/") {
            set_header(&mut headers, "Content-Type", "multipart/form-data");
        }
    }
    if url.contains(['{', '[']) && !url.contains("${") {
        notes.push(format!(
            "`{url}` uses curl's URL globbing (`{{…}}` or `[…]`), which is sent as written"
        ));
    }
    let host = crate::har::host_of(&url);
    let start = index as f64 * 1000.0;
    Entry {
        index,
        start_ms: start,
        end_ms: start + 1.0,
        method,
        url,
        host,
        status: 0,
        headers,
        post,
        redirect: String::new(),
        from_cache: false,
        has_server_ip: true,
        has_timing: true,
        transaction_id: "curl".into(),
        transaction_name: String::new(),
        streaming: false,
        websocket: None,
        websocket_truncated: false,
        sse: None,
        sse_truncated: false,
        response_headers: Vec::new(),
        response_body: None,
        response_mime: String::new(),
        resource_type: String::new(),
    }
}

/// Converts curl commands to a plan: the plan as data, files to write beside it, and notes.
/// [`convert`] without reading any file the command names.
pub fn convert_without_files(text: &str, name: &str) -> Result<crate::har::Converted, String> {
    Ok(convert_parsed(
        parse_words(split_commands(text)?, None)?,
        name,
    ))
}

pub fn convert(text: &str, dir: &Path, name: &str) -> Result<crate::har::Converted, String> {
    let parsed = parse(text, dir)?;
    Ok(convert_parsed(parsed, name))
}

pub fn convert_parsed(mut parsed: Parsed, name: &str) -> crate::har::Converted {
    for entry in &mut parsed.har.entries {
        entry.transaction_name = name.to_owned();
    }
    let options = Options {
        name: name.to_owned(),
        delay: crate::har::Delay::None,
        ignore_errors: false,
        record_ids: false,
        ..Default::default()
    };
    let mut converted = crate::har::convert(&parsed.har, &options);
    let mut notes = parsed.notes;
    notes.append(&mut converted.notes);
    converted.notes = notes;
    converted
}
