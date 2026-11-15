//! Connection settings shared by all requests.

use super::*;

#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HttpDefaults {
    /// HTTP/1.1 connections per user and origin during parallel requests (default 6).
    /// Time waiting for a slot is excluded from response timing and response timeout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_connections_per_host: Option<u32>,
    /// Default response body retention. Omitted: keep only for analysis/validation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<ResponsePolicy>,
    /// Prefix for requests that give a `path`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect_timeout: Option<Dur>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_timeout: Option<Dur>,
    /// Follow redirects (301, 302, 303, 307, 308) for every request. Off by default: a
    /// redirect is then the response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_redirects: Option<bool>,
    /// `auto` negotiates: HTTP/2 when the server offers it, HTTP/3 when it advertises it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<HttpVersion>,
    /// Keep connections open between requests. Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_alive: Option<bool>,
    /// Local IP address to send from, on a machine that has several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_address: Option<String>,
    /// Send requests through a proxy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<Proxy>,
    /// Host names resolved to a fixed address instead of through DNS.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub hosts: Map<String>,
    /// Credentials sent to servers that ask for them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub auth: Vec<Auth>,
    /// Give every user a browser-like cache: unchanged resources are not fetched again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<bool>,
    /// Honor cache freshness headers (default true); false always revalidates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_expires: Option<bool>,
    /// Certificate this client presents to servers that ask for one (mutual TLS).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_certificate: Option<ClientCertificate>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Proxy {
    /// For example `http://proxy.example.com:3128`.
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    /// Hosts reached directly: a name, or a suffix starting with a dot such as `.internal`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Auth {
    /// Requests whose URL starts with this get the credentials.
    pub url: String,
    pub username: String,
    pub password: String,
    /// `basic` (default) sends the credentials with every request; `digest` answers the server's challenge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mechanism: Option<AuthMechanism>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum AuthMechanism {
    Basic,
    Digest,
}

/// Certificate chain and private key in PEM form, relative to the plan file.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientCertificate {
    pub cert: String,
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

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CookieDefaults {
    #[serde(default = "yes")]
    pub enabled: bool,
}

impl Default for CookieDefaults {
    fn default() -> Self {
        CookieDefaults { enabled: true }
    }
}
