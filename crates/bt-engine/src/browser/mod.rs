//! Browser flows: Playwright's client runs in the flow's isolate and drives a browser through
//! a Playwright browser server (`chromium.launchServer`), one WebSocket and one browser context
//! per user. A new user can take over the WebSocket and context of a user that ended before it
//! on the same worker, which the glue resets to a new user's state ([`Pool`]).
//!
//! Nothing here is used unless the run has a browser flow: then [`Config`] holds the run's
//! endpoints, each user of such a run gets a [`Session`], and the engine loads the glue
//! (`script/browser.js`) and [`CLIENT`]. Without an endpoint given, the run starts its own
//! browser servers from a [`Launch`] ([`server`]).

mod connection;
mod probe;
mod server;
mod version;

pub use connection::{Idle, Pool, Session};
pub use probe::probe;
pub use server::{Launch, READY_TIMEOUT, Servers};
pub(crate) use server::{browsers_for, host_rules};
pub use version::{PLAYWRIGHT, PLAYWRIGHT_INTEGRITY, PLAYWRIGHT_TARBALL};

use bt_plan::model::{BrowserSettings, BrowserViewport};

/// The Playwright client bundle, built by `tools/playwright-client/build.sh`.
pub const CLIENT: &str = include_str!("playwright-client.js");

/// What the browser flows of a run connect to and how their contexts start.
pub struct Config {
    /// Browser server endpoints; a user takes `user id % count`.
    pub endpoints: Vec<url::Url>,
    /// The run does not check certificates (the default; not with `--verify-tls`): the browser
    /// accepts any certificate too, unless a context's own `ignoreHTTPSErrors` says otherwise,
    /// as it does for a flow whose profile sets `http.verifyCertificates`.
    pub ignore_https_errors: bool,
    /// `--viewport`: the page size of every browser flow of the run, instead of what its
    /// settings say.
    pub viewport: Option<BrowserViewport>,
    /// `--network`: the throttling of every browser flow of the run, instead of its `network`
    /// setting. A flow's `vu.browserNetwork()` still sets its own.
    pub network: Option<bt_plan::model::BrowserNetwork>,
    /// `--filmstrip`: a validation that shows every exchange also captures the frames of its
    /// pages.
    pub filmstrip: bool,
    /// Reclaim discarded documents between iterations of a managed headless run.
    pub low_memory: bool,
    /// Browsers were started by bt (`launcher.js`), so internal extensions are available.
    pub managed: bool,
}

impl Config {
    /// Reads `--browser-endpoint` values, each a `ws://` or `wss://` URL or a comma list.
    pub fn new(endpoints: &[String], ignore_https_errors: bool) -> Result<Config, String> {
        let endpoints = endpoints
            .iter()
            .flat_map(|list| list.split(','))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|endpoint| {
                let url = url::Url::parse(endpoint)
                    .map_err(|e| format!("browser endpoint {endpoint}: {e}"))?;
                if !matches!(url.scheme(), "ws" | "wss") || url.host_str().is_none() {
                    return Err(format!(
                        "browser endpoint {endpoint}: expected a ws:// or wss:// URL, as a Playwright browser server prints it"
                    ));
                }
                Ok(url)
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Config {
            endpoints,
            ignore_https_errors,
            viewport: None,
            network: None,
            filmstrip: false,
            low_memory: false,
            managed: false,
        })
    }

    pub(crate) fn endpoint(&self, user: u64) -> Option<&url::Url> {
        (!self.endpoints.is_empty())
            .then(|| &self.endpoints[(user % self.endpoints.len() as u64) as usize])
    }

    /// What the glue starts a user's context with, as JSON: the `newContext` options of the
    /// flow's settings as `context`, its default timeouts in milliseconds, and the throttling
    /// of its pages as `network` (latency in milliseconds, throughput in bytes per second).
    pub(crate) fn context_options(
        &self,
        settings: &BrowserSettings,
        single_iteration: bool,
    ) -> String {
        let mut context = serde_json::to_value(&settings.context)
            .ok()
            .and_then(|value| match value {
                serde_json::Value::Object(map) => Some(map),
                _ => None,
            })
            .unwrap_or_default();
        if let Some(viewport) = self.viewport.as_ref().or(settings.viewport.as_ref()) {
            context.insert(
                "viewport".into(),
                serde_json::json!({ "width": viewport.width, "height": viewport.height }),
            );
        }
        // The flow's `http.proxy`: Playwright takes it per context, credentials included.
        if let Some(proxy) = &settings.proxy {
            let mut value = serde_json::json!({ "server": proxy.url });
            if !proxy.exclude.is_empty() {
                value["bypass"] = proxy.exclude.join(",").into();
            }
            if let Some(username) = &proxy.username {
                value["username"] = username.as_str().into();
                value["password"] = proxy.password.as_deref().unwrap_or("").into();
            }
            context.insert("proxy".into(), value);
        }
        context.insert(
            "ignoreHTTPSErrors".into(),
            settings
                .context
                .ignore_https_errors
                .unwrap_or(self.ignore_https_errors)
                .into(),
        );
        // A zero timeout means none to Playwright: a positive one is at least a millisecond.
        let ms = |d: Option<bt_plan::duration::Dur>| {
            d.map(|d| u64::try_from(d.0.as_millis()).unwrap_or(u64::MAX).max(1))
        };
        // Whether a headless browser identifies as the regular Chrome it is: the glue then
        // gives each page of a context without its own `userAgent` that identity.
        let mut options =
            serde_json::json!({ "context": context, "identity": settings.chrome_identity() });
        // A context that closes with this iteration needs no explicit collection.
        if self.low_memory && (!single_iteration || settings.reuses_context()) {
            options["lowMemory"] = true.into();
        }
        if self.managed {
            options["sharedCdp"] = true.into();
            if self.low_memory {
                options["spaResetReqs"] = 150.into();
            }
        }
        if let Some(filter) = request_filter(settings) {
            options["filter"] = filter;
        }
        // The throttling of the user's pages, as DevTools takes it; none without.
        if let Some(conditions) = self
            .network
            .or(settings.network)
            .and_then(|n| n.conditions())
        {
            options["network"] = serde_json::json!(conditions);
        }
        for (key, value) in [
            ("timeout", ms(settings.timeout)),
            ("navigationTimeout", ms(settings.navigation_timeout)),
        ] {
            if let Some(value) = value {
                options[key] = value.into();
            }
        }
        options.to_string()
    }
}

/// The flow's `block` and `ignore` patterns as the glue matches them (`script/browser.js`):
/// each with its regular expression, a block pattern also with what Chromium blocks by itself
/// (`chromium`, for `Network.setBlockedURLs`) or else pauses for the glue to check (`fetch`, for
/// `Fetch.enable`). None without patterns. A pattern `bt check` rejects is left out; the plan
/// does not get this far with one.
fn request_filter(settings: &BrowserSettings) -> Option<serde_json::Value> {
    use bt_plan::url_pattern::UrlPattern;
    let (block, ignore) = (settings.block_patterns(), settings.ignore_patterns());
    if block.is_empty() && ignore.is_empty() {
        return None;
    }
    let parsed = |list: &[String]| -> Vec<UrlPattern> {
        list.iter()
            .filter_map(|p| UrlPattern::parse(p).ok())
            .collect()
    };
    let block: Vec<serde_json::Value> = parsed(block)
        .iter()
        .map(|p| {
            serde_json::json!({
                "pattern": p.source, "regex": p.regex(),
                "chromium": p.chromium_pattern(), "fetch": p.fetch_patterns(),
            })
        })
        .collect();
    let ignore: Vec<serde_json::Value> = parsed(ignore)
        .iter()
        .map(|p| serde_json::json!({ "pattern": p.source, "regex": p.regex() }))
        .collect();
    Some(serde_json::json!({ "block": block, "ignore": ignore }))
}

/// Milliseconds on a monotonic clock, for the client's `performance.now()`.
pub fn now_ms() -> f64 {
    static ORIGIN: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    ORIGIN
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f64()
        * 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::Digest;

    /// The embedded bundle is the pinned version's, unchanged since it was built.
    #[test]
    fn the_client_bundle_matches_its_header() {
        let mut lines = CLIENT.lines();
        let first = lines.next().unwrap();
        assert_eq!(
            first,
            format!(
                "// Playwright {PLAYWRIGHT} client for bt's browser flows. Generated; do not edit."
            )
        );
        let header: Vec<&str> = CLIENT.lines().take_while(|l| l.starts_with("//")).collect();
        let sum = header
            .iter()
            .find_map(|l| l.strip_prefix("// sha256 of the rest of this file: "))
            .expect("checksum line");
        let start: usize = header.iter().map(|l| l.len() + 1).sum();
        let digest = sha2::Sha256::digest(&CLIENT.as_bytes()[start..]);
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, sum, "the bundle changed after it was built");
        assert!(CLIENT.contains("Licensed under the Apache License, Version 2.0"));
    }

    /// The flow types (`packages/breaktest/playwright.d.ts`) are the pinned version's, unchanged
    /// since tools/playwright-client/build-types.js wrote them.
    #[test]
    fn the_flow_types_match_their_header() {
        const TYPES: &str = include_str!("../../../../packages/breaktest/playwright.d.ts");
        assert_eq!(
            TYPES.lines().next().unwrap(),
            format!(
                "// Playwright {PLAYWRIGHT} types for bt's browser flows. Generated; do not edit."
            )
        );
        let header: Vec<&str> = TYPES.lines().take_while(|l| l.starts_with("//")).collect();
        assert!(
            header.contains(&format!("// Built by tools/playwright-client/build-types.js from playwright-core {PLAYWRIGHT}").as_str()),
            "{header:?}"
        );
        let sum = header
            .iter()
            .find_map(|l| l.strip_prefix("// sha256 of the rest of this file: "))
            .expect("checksum line");
        let start: usize = header.iter().map(|l| l.len() + 1).sum();
        let digest = sha2::Sha256::digest(&TYPES.as_bytes()[start..]);
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, sum, "playwright.d.ts changed after it was generated");
        assert!(TYPES.contains(&format!(
            " * Playwright {PLAYWRIGHT}\n * Copyright (c) Microsoft Corporation."
        )));
        assert!(TYPES.contains("Licensed under the Apache License, Version 2.0"));
    }

    #[test]
    fn endpoints_are_split_checked_and_shared_by_user_id() {
        let config = Config::new(
            &[
                "ws://127.0.0.1:1/a, ws://127.0.0.1:2/b".into(),
                "wss://h/c".into(),
            ],
            false,
        )
        .unwrap();
        assert_eq!(config.endpoints.len(), 3);
        assert_eq!(config.endpoint(4).unwrap().as_str(), "ws://127.0.0.1:2/b");
        for wrong in ["http://127.0.0.1:1/", "127.0.0.1:1", "not a url"] {
            assert!(Config::new(&[wrong.into()], false).is_err(), "{wrong}");
        }
        assert!(Config::new(&[], false).unwrap().endpoint(0).is_none());
    }

    #[test]
    fn only_a_context_that_can_see_another_iteration_needs_collection() {
        let mut config = Config::new(&[], false).unwrap();
        config.low_memory = true;
        let collects = |settings, single_iteration| {
            let json = config.context_options(&settings, single_iteration);
            serde_json::from_str::<serde_json::Value>(&json).unwrap()["lowMemory"] == true
        };
        assert!(!collects(BrowserSettings::default(), true));
        assert!(collects(BrowserSettings::default(), false));
        assert!(collects(
            BrowserSettings {
                new_user_context: Some(bt_plan::model::NewUserContext::Reset),
                ..Default::default()
            },
            true
        ));
    }

    #[test]
    fn the_flows_proxy_is_its_contexts_proxy() {
        let config = Config::new(&[], false).unwrap();
        let options = |settings: &BrowserSettings| -> serde_json::Value {
            serde_json::from_str(&config.context_options(settings, false)).unwrap()
        };
        assert!(options(&BrowserSettings::default())["context"]["proxy"].is_null());
        let settings = BrowserSettings {
            proxy: Some(bt_plan::model::Proxy {
                url: "http://proxy.test:3128".into(),
                username: Some("u".into()),
                password: Some("p".into()),
                exclude: vec!["internal.test".into(), ".corp.test".into()],
            }),
            ..Default::default()
        };
        assert_eq!(
            options(&settings)["context"]["proxy"],
            serde_json::json!({"server": "http://proxy.test:3128", "bypass": "internal.test,.corp.test", "username": "u", "password": "p"})
        );
    }
}
