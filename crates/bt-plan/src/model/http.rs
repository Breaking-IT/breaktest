//! Connection settings of a profile, and what a flow overrides of them.

use super::*;

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HttpSettings {
    /// HTTP/1.1 connections per user and origin during parallel requests (default 6).
    /// Time waiting for a slot is excluded from response timing and response timeout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_connections_per_host: Option<u32>,
    /// Read older plans without applying their manual retention setting.
    #[schemars(skip)]
    #[serde(default, rename = "response", skip_serializing)]
    pub legacy_response: Option<ResponsePolicy>,
    /// Prefix for requests that give a `path`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// Time allowed to establish a connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect_timeout: Option<Dur>,
    /// Time allowed to receive a response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_timeout: Option<Dur>,
    /// Follow redirects (301, 302, 303, 307, 308) for every request. Off by default: a
    /// redirect is then the response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_redirects: Option<bool>,
    /// `auto` negotiates: HTTP/2 when the server offers it, HTTP/3 when it advertises it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<HttpVersion>,
    /// Legacy plans can still request a closed HTTP/1 connection.
    #[schemars(skip)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_alive: Option<bool>,
    /// Local IP address to send from, on a machine that has several. Not applied to browser
    /// flows: Chromium cannot be given one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_address: Option<String>,
    /// Send requests through a proxy. Browser flows use it too, per browser context.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<Proxy>,
    /// Address family for connections. Auto accepts both IPv4 and IPv6. Not applied to
    /// browser flows: Chromium has no switch for it and falls back between IPv6 and IPv4 by
    /// itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dns_family: Option<DnsFamily>,
    /// Resolve names independently for each virtual user. Default false. Not applied to
    /// browser flows, whose users share a browser's resolver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dns_per_user: Option<bool>,
    /// DNS server IP address, optionally with a port. Omitted uses the system resolver. Not
    /// applied to browser flows, which use the system's DNS servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dns_server: Option<String>,
    /// Map a hostname to an IP address or another hostname when connecting. Browser flows
    /// use it too (Chromium's `--host-resolver-rules`), in the browser bt starts.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub hosts: Map<String>,
    /// Credentials sent to servers that ask for them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub auth: Vec<Auth>,
    /// Certificate this client presents to servers that ask for one (mutual TLS).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_certificate: Option<ClientCertificate>,
    /// Check server certificates (HTTP, WebSocket, SSE and browser flows) against the public
    /// certificate authorities. Off by default, as in JMeter and NeoLoad: self-signed and
    /// private-CA certificates of test environments are accepted. `bt run --verify-tls`
    /// checks them whatever this says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify_certificates: Option<bool>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DnsFamily {
    #[default]
    Auto,
    Ipv4,
    Ipv6,
}

impl HttpSettings {
    pub fn dns_endpoint(&self) -> Option<std::net::SocketAddr> {
        let server = self.dns_server.as_deref()?;
        server
            .parse::<std::net::IpAddr>()
            .map(|ip| std::net::SocketAddr::new(ip, 53))
            .ok()
            .or_else(|| {
                server
                    .parse::<std::net::SocketAddr>()
                    .ok()
                    .filter(|addr| addr.port() != 0)
            })
    }

    pub fn is_empty(&self) -> bool {
        *self == HttpSettings::default()
    }

    /// These settings on top of `base`: what is set here wins, `hosts` merge by name.
    pub fn over(&self, base: &HttpSettings) -> HttpSettings {
        let mut hosts = base.hosts.clone();
        hosts.extend(self.hosts.iter().map(|(k, v)| (k.clone(), v.clone())));
        HttpSettings {
            max_connections_per_host: self
                .max_connections_per_host
                .or(base.max_connections_per_host),
            legacy_response: None,
            base_url: self.base_url.clone().or_else(|| base.base_url.clone()),
            connect_timeout: self.connect_timeout.or(base.connect_timeout),
            response_timeout: self.response_timeout.or(base.response_timeout),
            follow_redirects: self.follow_redirects.or(base.follow_redirects),
            version: self.version.or(base.version),
            keep_alive: self.keep_alive.or(base.keep_alive),
            source_address: self
                .source_address
                .clone()
                .or_else(|| base.source_address.clone()),
            proxy: self.proxy.clone().or_else(|| base.proxy.clone()),
            dns_family: self.dns_family.or(base.dns_family),
            dns_per_user: self.dns_per_user.or(base.dns_per_user),
            dns_server: self.dns_server.clone().or_else(|| base.dns_server.clone()),
            hosts,
            auth: if self.auth.is_empty() {
                base.auth.clone()
            } else {
                self.auth.clone()
            },
            client_certificate: self
                .client_certificate
                .clone()
                .or_else(|| base.client_certificate.clone()),
            verify_certificates: self.verify_certificates.or(base.verify_certificates),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Proxy {
    /// For example `http://proxy.example.com:3128`.
    pub url: String,
    /// Username for proxy authentication.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// Password for proxy authentication.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    /// Hosts reached directly: a name, or a suffix starting with a dot such as `.internal`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Auth {
    /// Requests whose URL starts with this get the credentials.
    pub url: String,
    /// Username sent for matching URLs.
    pub username: String,
    /// Password sent for matching URLs.
    pub password: String,
    /// Windows domain for NTLM. Alternatively, use DOMAIN\username in the username field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    /// Basic (default), Digest, or connection-bound NTLMv2 over HTTP/1.1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mechanism: Option<AuthMechanism>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum AuthMechanism {
    Basic,
    Digest,
    Ntlm,
}

/// Certificate chain and private key in PEM form, relative to the plan file.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientCertificate {
    /// Project-relative PEM certificate chain file.
    pub cert: String,
    /// Project-relative PEM private key file.
    pub key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub enum HttpVersion {
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "1.1")]
    Http11,
    #[serde(rename = "2")]
    Http2,
    #[serde(rename = "3")]
    Http3,
}
