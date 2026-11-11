//! Checks on connection settings and defaults.

use super::*;

impl Checker<'_> {
    pub(super) fn defaults(&mut self) {
        let plan = self.plan;
        if let Some(url) = &plan.defaults.http.base_url {
            self.text(0, &at(&[], &["defaults", "http", "baseUrl"]), url);
        }
        if plan.defaults.scripts.timeout.is_some_and(|t| t.0.is_zero()) {
            self.error(0, &at(&[], &["defaults", "scripts", "timeout"]), "script-timeout", "a script time limit must be more than 0s; leave it out for the default of 5s");
        }
        let http = &plan.defaults.http;
        if http.max_connections_per_host == Some(0) {
            self.error(0, &at(&[], &["defaults", "http", "maxConnectionsPerHost"]), "connection-limit", "maxConnectionsPerHost must be at least 1");
        }
        let base = at(&[], &["defaults", "http"]);
        if let Some(address) = &http.source_address
            && address.parse::<std::net::IpAddr>().is_err()
        {
            self.error(0, &at(&base, &["sourceAddress"]), "address", format!("`{address}` is not an IP address"));
        }
        for (host, address) in &http.hosts {
            if address.parse::<std::net::IpAddr>().is_err() {
                self.error(0, &at(&base, &["hosts", host]), "address", format!("`{address}` is not an IP address; `hosts` maps a name to an address"));
            }
        }
        if let Some(proxy) = &http.proxy {
            self.text(0, &at(&base, &["proxy", "url"]), &proxy.url);
            if !proxy.url.contains("${") && !proxy.url.starts_with("http://") {
                self.error(0, &at(&base, &["proxy", "url"]), "proxy", format!("`{}` is not a proxy address; write for example http://proxy.example.com:3128", proxy.url));
            }
        }
        for (index, auth) in http.auth.iter().enumerate() {
            let entry = at(&base, &["auth", &index.to_string()]);
            for (key, value) in [("url", &auth.url), ("username", &auth.username), ("password", &auth.password)] {
                self.text(0, &at(&entry, &[key]), value);
            }
            if !auth.url.is_empty() && !auth.url.contains("${") && !auth.url.starts_with("http://") && !auth.url.starts_with("https://") {
                self.error(0, &at(&entry, &["url"]), "auth", "`url` is the start of the URLs these credentials are for; it must begin with http:// or https://");
            }
        }
        if let Some(certificate) = &http.client_certificate {
            self.file_exists(0, &at(&base, &["clientCertificate", "cert"]), &certificate.cert, "certificate file");
            self.file_exists(0, &at(&base, &["clientCertificate", "key"]), &certificate.key, "key file");
        }
        for (name, value) in &plan.defaults.headers {
            self.text(0, &at(&[], &["defaults", "headers", name]), value);
        }
        for (profile, headers) in &plan.header_profiles {
            for (name, value) in headers {
                self.text(0, &at(&[], &["headerProfiles", profile, name]), value);
            }
        }
    }
}
