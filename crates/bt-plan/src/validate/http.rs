//! Checks on profiles, their connection settings, and what flows override of them.

use super::*;

impl Checker<'_> {
    /// Connection settings a browser flow's browser does not follow: said once where each is
    /// set (the profile, or the flow's overrides), for each browser flow it applies to.
    /// `hosts` and `proxy` the browser does follow.
    pub(super) fn browser_network(&mut self) {
        let plan = self.plan;
        let mut said = BTreeSet::new();
        for (id, flow) in plan.flows.iter().filter(|(_, f)| f.browser == Some(true)) {
            // The profiles it runs with: its own or the default one in a validation, and
            // those of the tests that run it.
            let mut profiles = vec![flow.profile.as_deref().or(plan.default_profile())];
            for test in plan.tests.values() {
                let runs = test
                    .flows
                    .iter()
                    .map(|w| &w.flow)
                    .chain(&test.setup)
                    .chain(&test.teardown)
                    .any(|f| f == id);
                if runs {
                    profiles.push(test.profile.as_deref().or(plan.default_profile()));
                }
            }
            let own = flow.overrides.as_ref().map(|o| &o.http);
            for profile in profiles {
                let base = profile.and_then(|p| plan.profiles.get(p).map(|f| (p, &f.http)));
                for key in ["dnsFamily", "dnsServer", "sourceAddress"] {
                    let set = |h: &HttpSettings| match key {
                        "dnsFamily" => h.dns_family.is_some_and(|f| f != DnsFamily::Auto),
                        "dnsServer" => h.dns_server.is_some(),
                        _ => h.source_address.is_some(),
                    };
                    let path = if own.is_some_and(set) {
                        at(&[], &["flows", id, "overrides", "http", key])
                    } else if let Some((name, _)) = base.filter(|(_, h)| set(h)) {
                        at(&[], &["profiles", name, "http", key])
                    } else {
                        continue;
                    };
                    if !said.insert(path.clone()) {
                        continue;
                    }
                    let why = match key {
                        "dnsFamily" => {
                            "Chromium has no switch for the address family: it connects over IPv6 or IPv4 as the system offers, falling back from one to the other by itself"
                        }
                        "dnsServer" => {
                            "Chromium resolves names with the system's DNS servers (a server of its own it takes only as DNS over HTTPS)"
                        }
                        _ => "Chromium cannot be given a local address to send from",
                    };
                    self.warning(
                        0,
                        &path,
                        "browser-network",
                        format!("`{key}` applies to protocol requests only, not to browser flow `{id}`: {why}"),
                    );
                }
            }
        }
    }

    pub(super) fn settings(&mut self) {
        let plan = self.plan;
        for (name, profile) in &plan.profiles {
            let base = at(&[], &["profiles", name]);
            self.http(&at(&base, &["http"]), &profile.http);
            self.browser(
                &at(&base, &["browser"]),
                &profile.browser,
                profile.http.base_url.as_deref(),
            );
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
            // The site the flow runs against: its own base URL, else its profile's.
            let base_url = overrides.http.base_url.as_deref().or_else(|| {
                let profile = flow.profile.as_deref().or_else(|| plan.default_profile())?;
                plan.profiles.get(profile)?.http.base_url.as_deref()
            });
            self.browser(&at(&base, &["browser"]), &overrides.browser, base_url);
            for (key, set) in [
                (
                    "maxConnectionsPerHost",
                    overrides.http.max_connections_per_host.is_some(),
                ),
                (
                    "clientCertificate",
                    overrides.http.client_certificate.is_some(),
                ),
                (
                    "verifyCertificates",
                    overrides.http.verify_certificates.is_some(),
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

    /// `base_url`: the site the settings' flows run against, for the check that `block` keeps
    /// it.
    fn browser(&mut self, base: &[String], browser: &BrowserSettings, base_url: Option<&str>) {
        self.request_filters(base, browser, base_url);
        if let Some(viewport) = &browser.viewport {
            for (key, value) in [("width", viewport.width), ("height", viewport.height)] {
                if value == 0 {
                    self.error(
                        0,
                        &at(base, &["viewport", key]),
                        "viewport",
                        format!("viewport {key} must be at least 1"),
                    );
                }
            }
        }
        for (key, value) in [
            ("timeout", browser.timeout),
            ("navigationTimeout", browser.navigation_timeout),
        ] {
            if value.is_some_and(|d| d.0.is_zero()) {
                self.error(
                    0,
                    &at(base, &[key]),
                    "browser-timeout",
                    format!("{key} must be longer than zero"),
                );
            }
        }
        let screenshots = &browser.screenshots;
        if let Some(quality) = screenshots.quality {
            let path = at(base, &["screenshots", "quality"]);
            if !(1..=100).contains(&quality) {
                self.error(
                    0,
                    &path,
                    "screenshot-quality",
                    "quality must be between 1 and 100",
                );
            } else if screenshots.image_type == Some(BrowserScreenshotType::Png) {
                self.error(
                    0,
                    &path,
                    "screenshot-quality",
                    "quality is for jpeg and webp screenshots; png has none",
                );
            }
        }
        let context = &browser.context;
        let path = at(base, &["context"]);
        if let Some(factor) = context.device_scale_factor
            && !(factor > 0.0 && factor.is_finite())
        {
            self.error(
                0,
                &at(&path, &["deviceScaleFactor"]),
                "device-scale-factor",
                "deviceScaleFactor must be above 0",
            );
        }
        if let Some(position) = &context.geolocation {
            let geolocation = at(&path, &["geolocation"]);
            for (key, value, limit) in [
                ("latitude", position.latitude, 90.0),
                ("longitude", position.longitude, 180.0),
            ] {
                if !(-limit..=limit).contains(&value) {
                    self.error(
                        0,
                        &at(&geolocation, &[key]),
                        "geolocation",
                        format!("{key} must be between -{limit} and {limit}"),
                    );
                }
            }
            if position
                .accuracy
                .is_some_and(|a| !(a >= 0.0 && a.is_finite()))
            {
                self.error(
                    0,
                    &at(&geolocation, &["accuracy"]),
                    "geolocation",
                    "accuracy must be at least 0",
                );
            }
        }
    }

    /// `block` and `ignore`: each pattern well-formed, none in both lists, and no block of
    /// the test's own site.
    fn request_filters(
        &mut self,
        base: &[String],
        browser: &BrowserSettings,
        base_url: Option<&str>,
    ) {
        use crate::url_pattern::UrlPattern;
        let block = browser.block_patterns();
        // The base URL as the browser requests it: with a path.
        let site = base_url.filter(|url| !url.contains("${")).map(|url| {
            let authority = url.find("://").map_or(0, |at| at + 3);
            if url[authority..].contains('/') {
                url.to_owned()
            } else {
                format!("{url}/")
            }
        });
        for (key, list) in [("block", block), ("ignore", browser.ignore_patterns())] {
            for (index, source) in list.iter().enumerate() {
                let path = at(base, &[key, &index.to_string()]);
                let pattern = match UrlPattern::parse(source) {
                    Ok(pattern) => pattern,
                    Err(message) => {
                        self.error(0, &path, "browser-pattern", message);
                        continue;
                    }
                };
                if list[..index].contains(source) {
                    self.warning(
                        0,
                        &path,
                        "browser-pattern",
                        format!("`{source}` is in `{key}` twice"),
                    );
                }
                if key == "ignore" && block.contains(source) {
                    self.warning(
                        0,
                        &path,
                        "browser-pattern",
                        format!(
                            "`{source}` is in both `block` and `ignore`: block wins, the browser does not send these requests"
                        ),
                    );
                }
                if key == "block"
                    && let Some(url) = &site
                    && pattern.is_match(url)
                {
                    self.warning(
                        0,
                        &path,
                        "browser-pattern",
                        format!(
                            "`{source}` blocks `{url}`, the base URL: the test's own site would be blocked, and a page load of it fails"
                        ),
                    );
                }
            }
        }
    }
}
