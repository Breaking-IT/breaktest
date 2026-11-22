//! Checks on profiles, their connection settings, and what flows override of them.

use super::*;

impl Checker<'_> {
    pub(super) fn settings(&mut self) {
        let plan = self.plan;
        for (name, profile) in &plan.profiles {
            let base = at(&[], &["profiles", name]);
            self.http(&at(&base, &["http"]), &profile.http);
            if let Some(certificate) = &profile.http.client_certificate {
                self.file_exists(
                    0,
                    &at(&base, &["http", "clientCertificate", "cert"]),
                    &certificate.cert,
                    "certificate file",
                );
                self.file_exists(
                    0,
                    &at(&base, &["http", "clientCertificate", "key"]),
                    &certificate.key,
                    "key file",
                );
            }
            for (header, value) in &profile.headers {
                self.text(0, &at(&base, &["headers", header]), value);
            }
        }
        for (id, flow) in &plan.flows {
            let base = at(&[], &["flows", id]);
            if let Some(profile) = &flow.profile
                && !plan.profiles.contains_key(profile)
            {
                let known = plan
                    .profiles
                    .keys()
                    .map(|k| format!("`{k}`"))
                    .collect::<Vec<_>>()
                    .join(", ");
                self.error(
                    0,
                    &at(&base, &["profile"]),
                    "unknown-profile",
                    format!("profile `{profile}` does not exist; defined: {known}"),
                );
            }
            let Some(overrides) = &flow.overrides else {
                continue;
            };
            let base = at(&base, &["overrides"]);
            self.http(&at(&base, &["http"]), &overrides.http);
            for (key, set) in [
                (
                    "maxConnectionsPerHost",
                    overrides.http.max_connections_per_host.is_some(),
                ),
                (
                    "clientCertificate",
                    overrides.http.client_certificate.is_some(),
                ),
            ] {
                if set {
                    self.error(
                        0,
                        &at(&base, &["http", key]),
                        "flow-override",
                        format!(
                            "`{key}` is set per profile, not per flow; move it to the profiles"
                        ),
                    );
                }
            }
            for (header, value) in &overrides.headers {
                self.text(0, &at(&base, &["headers", header]), value);
            }
            for (variable, value) in &overrides.variables {
                self.define(0, &at(&base, &["variables", variable]), variable);
                self.scalar(0, &at(&base, &["variables", variable]), value);
            }
        }
        for (set, headers) in &plan.shared.headers {
            for (name, value) in headers {
                self.text(0, &at(&[], &["shared", "headers", set, name]), value);
            }
        }
    }

    fn http(&mut self, base: &[String], http: &HttpSettings) {
        if let Some(url) = &http.base_url {
            self.text(0, &at(base, &["baseUrl"]), url);
        }
        if http.max_connections_per_host == Some(0) {
            self.error(
                0,
                &at(base, &["maxConnectionsPerHost"]),
                "connection-limit",
                "maxConnectionsPerHost must be at least 1",
            );
        }
        if let Some(address) = &http.source_address
            && address.parse::<std::net::IpAddr>().is_err()
        {
            self.error(
                0,
                &at(base, &["sourceAddress"]),
                "address",
                format!("`{address}` is not an IP address"),
            );
        }
        if http.dns_server.is_some() && http.dns_endpoint().is_none() {
            self.error(
                0,
                &at(base, &["dnsServer"]),
                "address",
                "DNS server must be an IP address, optionally with a nonzero port",
            );
        }
        for (host, address) in &http.hosts {
            let hostname = address
                .strip_suffix('.')
                .unwrap_or(address)
                .split('.')
                .all(|label| {
                    !label.is_empty()
                        && label.len() <= 63
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                });
            if address.parse::<std::net::IpAddr>().is_err()
                && (!hostname
                    || address.len() > 254
                    || address.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
            {
                self.error(
                    0,
                    &at(base, &["hosts", host]),
                    "address",
                    format!("`{address}` is not an IP address or hostname"),
                );
            }
        }
        if let Some(proxy) = &http.proxy {
            self.text(0, &at(base, &["proxy", "url"]), &proxy.url);
            if !proxy.url.contains("${") && !proxy.url.starts_with("http://") {
                self.error(0, &at(base, &["proxy", "url"]), "proxy", format!("`{}` is not a proxy address; write for example http://proxy.example.com:3128", proxy.url));
            }
        }
        for (index, auth) in http.auth.iter().enumerate() {
            let entry = at(base, &["auth", &index.to_string()]);
            for (key, value) in [
                ("url", &auth.url),
                ("username", &auth.username),
                ("password", &auth.password),
            ] {
                self.text(0, &at(&entry, &[key]), value);
            }
            if !auth.url.is_empty()
                && !auth.url.contains("${")
                && !auth.url.starts_with("http://")
                && !auth.url.starts_with("https://")
            {
                self.error(0, &at(&entry, &["url"]), "auth", "`url` is the start of the URLs these credentials are for; it must begin with http:// or https://");
            }
        }
    }
}
