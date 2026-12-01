//! Connection settings shared by all users of a run (proxy, fixed host addresses, source
//! address), and the per-user pieces that go with authorization.

use md5::{Digest as _, Md5};
use sha2::Sha256;
use std::collections::HashMap;
use std::net::IpAddr;

/// Connections per host when nothing else is set.
pub const DEFAULT_MAX_CONNECTIONS_PER_HOST: usize = 6;

#[derive(Clone, PartialEq, Eq)]
pub struct HttpSettings {
    /// Connections kept open per origin; requests beyond it wait for a free one.
    pub max_connections_per_host: usize,
    /// Local address to send from.
    pub source: Option<IpAddr>,
    pub proxy: Option<ProxySetting>,
    pub dns_family: bt_plan::model::DnsFamily,
    pub dns_per_user: bool,
    pub dns_server: Option<std::net::SocketAddr>,
    /// Hostnames mapped to an IP or another hostname before DNS resolution.
    pub hosts: HashMap<String, String>,
}

impl Default for HttpSettings {
    fn default() -> Self {
        HttpSettings {
            max_connections_per_host: DEFAULT_MAX_CONNECTIONS_PER_HOST,
            source: None,
            proxy: None,
            dns_family: Default::default(),
            dns_per_user: false,
            dns_server: None,
            hosts: HashMap::new(),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ProxySetting {
    pub host: String,
    pub port: u16,
    /// Ready-made `Proxy-Authorization` value, when the proxy wants credentials.
    pub authorization: Option<String>,
    /// Hosts reached directly: a name, or a suffix that starts with a dot.
    pub exclude: Vec<String>,
}

impl ProxySetting {
    pub fn parse(
        url: &str,
        username: Option<&str>,
        password: Option<&str>,
        exclude: &[String],
    ) -> Result<ProxySetting, String> {
        let parsed = url::Url::parse(url).map_err(|_| format!("`{url}` is not a proxy URL"))?;
        if parsed.scheme() != "http"
            || parsed.host_str().is_none()
            || parsed.path() != "/"
            || parsed.query().is_some()
            || parsed.fragment().is_some()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return Err(
                "proxy must be http://host:port; put credentials in username/password fields"
                    .into(),
            );
        }
        let host = parsed
            .host_str()
            .unwrap()
            .trim_matches(['[', ']'])
            .to_owned();
        let port = parsed
            .port()
            .or_else(|| {
                url.trim_end_matches('/')
                    .rsplit_once(':')
                    .and_then(|(_, port)| port.parse::<u16>().ok())
            })
            .unwrap_or(8080);
        Ok(ProxySetting {
            host,
            port,
            authorization: username.map(|user| basic(user, password.unwrap_or(""))),
            exclude: exclude.to_vec(),
        })
    }

    pub fn applies(&self, host: &str) -> bool {
        !self.exclude.iter().any(|rule| {
            if rule.starts_with('.') {
                host.ends_with(rule.as_str())
            } else {
                host == rule
            }
        })
    }
}

/// Credentials for one request, already filled in for the user that sends it.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Credentials {
    pub username: String,
    pub password: String,
    pub mechanism: bt_plan::model::AuthMechanism,
    pub domain: Option<String>,
    pub prefix: String,
}

impl Credentials {
    /// Whether these credentials go with a request to `url`: its address starts with the
    /// prefix, and for NTLM, which is bound to a connection, it is on the prefix's origin.
    pub fn apply_to(&self, url: &url::Url) -> bool {
        url.as_str().starts_with(&self.prefix)
            && (self.mechanism != bt_plan::model::AuthMechanism::Ntlm
                || self.prefix.is_empty()
                || url::Url::parse(&self.prefix).is_ok_and(|scope| scope.origin() == url.origin()))
    }
}

pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16
            | (*chunk.get(1).unwrap_or(&0) as u32) << 8
            | *chunk.get(2).unwrap_or(&0) as u32;
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

pub fn basic(username: &str, password: &str) -> String {
    format!(
        "Basic {}",
        base64(format!("{username}:{password}").as_bytes())
    )
}

/// What a server asked for in `WWW-Authenticate: Digest …`.
#[derive(Clone, Debug)]
pub struct Challenge {
    pub realm: String,
    pub nonce: String,
    pub opaque: Option<String>,
    pub qop_auth: bool,
    pub sha256: bool,
    /// How often this nonce was used.
    pub count: u32,
}

impl Challenge {
    pub fn parse(header: &str) -> Option<Challenge> {
        let rest = header
            .trim()
            .strip_prefix("Digest")
            .or_else(|| header.trim().strip_prefix("digest"))?;
        let mut fields: HashMap<String, String> = HashMap::new();
        let mut chars = rest.chars().peekable();
        loop {
            while chars.peek().is_some_and(|c| *c == ',' || c.is_whitespace()) {
                chars.next();
            }
            let key: String =
                std::iter::from_fn(|| chars.next_if(|c| *c != '=' && *c != ',')).collect();
            if key.is_empty() || chars.next() != Some('=') {
                break;
            }
            let value = if chars.peek() == Some(&'"') {
                chars.next();
                let mut value = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        '\\' => value.extend(chars.next()),
                        '"' => break,
                        c => value.push(c),
                    }
                }
                value
            } else {
                std::iter::from_fn(|| chars.next_if(|c| *c != ','))
                    .collect::<String>()
                    .trim()
                    .to_owned()
            };
            fields.insert(key.trim().to_ascii_lowercase(), value);
        }
        Some(Challenge {
            realm: fields.remove("realm")?,
            nonce: fields.remove("nonce")?,
            opaque: fields.remove("opaque"),
            qop_auth: fields
                .get("qop")
                .is_some_and(|q| q.split(',').any(|v| v.trim() == "auth")),
            sha256: fields
                .get("algorithm")
                .is_some_and(|a| a.eq_ignore_ascii_case("SHA-256")),
            count: 0,
        })
    }

    fn hash(&self, text: &str) -> String {
        let bytes: Vec<u8> = if self.sha256 {
            Sha256::digest(text.as_bytes()).to_vec()
        } else {
            Md5::digest(text.as_bytes()).to_vec()
        };
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The `Authorization` value answering this challenge for one request.
    pub fn answer(
        &mut self,
        credentials: &Credentials,
        method: &str,
        uri: &str,
        cnonce: u64,
    ) -> String {
        self.answer_with(credentials, method, uri, &format!("{cnonce:016x}"))
    }

    fn answer_with(
        &mut self,
        credentials: &Credentials,
        method: &str,
        uri: &str,
        cnonce: &str,
    ) -> String {
        self.count += 1;
        let ha1 = self.hash(&format!(
            "{}:{}:{}",
            credentials.username, self.realm, credentials.password
        ));
        let ha2 = self.hash(&format!("{method}:{uri}"));
        let mut out = format!(
            "Digest username=\"{}\", realm=\"{}\", nonce=\"{}\", uri=\"{uri}\"",
            credentials.username, self.realm, self.nonce
        );
        if self.qop_auth {
            let nc = format!("{:08x}", self.count);
            let response = self.hash(&format!("{ha1}:{}:{nc}:{cnonce}:auth:{ha2}", self.nonce));
            out.push_str(&format!(
                ", qop=auth, nc={nc}, cnonce=\"{cnonce}\", response=\"{response}\""
            ));
        } else {
            out.push_str(&format!(
                ", response=\"{}\"",
                self.hash(&format!("{ha1}:{}:{ha2}", self.nonce))
            ));
        }
        if self.sha256 {
            out.push_str(", algorithm=SHA-256");
        }
        if let Some(opaque) = &self.opaque {
            out.push_str(&format!(", opaque=\"{opaque}\""));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_answer_matches_the_rfc_example() {
        // RFC 2617, section 3.5.
        let mut challenge = Challenge::parse(r#"Digest realm="testrealm@host.com", qop="auth,auth-int", nonce="dcd98b7102dd2f0e8b11d0f600bfb0c093", opaque="5ccc069c403ebaf9f0171e9517f40e41""#).unwrap();
        let credentials = Credentials {
            username: "Mufasa".into(),
            password: "Circle Of Life".into(),
            mechanism: bt_plan::model::AuthMechanism::Digest,
            domain: None,
            prefix: String::new(),
        };
        let answer = challenge.answer_with(&credentials, "GET", "/dir/index.html", "0a4f113b");
        assert!(
            answer.contains(r#"response="6629fae49393a05397450978507c4ef1""#),
            "{answer}"
        );
        assert!(
            answer.contains(r#"realm="testrealm@host.com""#)
                && answer.contains("nc=00000001")
                && answer.contains("qop=auth"),
            "{answer}"
        );
        assert!(answer.contains(r#"opaque="5ccc069c403ebaf9f0171e9517f40e41""#));
    }

    #[test]
    fn basic_credentials_are_base64() {
        assert_eq!(
            basic("Aladdin", "open sesame"),
            "Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ=="
        );
        assert_eq!(base64(b"a"), "YQ==");
    }

    #[test]
    fn proxy_exclusions_match_names_and_suffixes() {
        let proxy = ProxySetting::parse(
            "http://proxy.example.com:3128",
            Some("u"),
            Some("p"),
            &["localhost".into(), ".internal".into()],
        )
        .unwrap();
        assert_eq!(
            (proxy.host.as_str(), proxy.port),
            ("proxy.example.com", 3128)
        );
        assert!(
            proxy.applies("shop.example.com")
                && !proxy.applies("localhost")
                && !proxy.applies("db.internal")
        );
        assert_eq!(proxy.authorization.as_deref(), Some("Basic dTpw"));
    }
}
