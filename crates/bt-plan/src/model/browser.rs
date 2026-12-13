//! Browser settings of a profile, and what a flow overrides of them: how the page of a
//! browser flow looks and how long its calls may take.

use super::*;

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrowserSettings {
    /// Size of the page in pixels. Playwright's default (1280×720) when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport: Option<BrowserViewport>,
    /// Default time limit of page actions such as `click` and `fill`. Playwright's 30 s when
    /// unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<Dur>,
    /// Default time limit of navigations such as `goto` and `reload`. `timeout` when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub navigation_timeout: Option<Dur>,
    /// Record every request the browser sends as a request sample, through a Chrome DevTools
    /// session per page (Chromium only). Default true. Disabling capture also disables page metrics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture: Option<bool>,
    /// Record Playwright action timings as custom samples. Defaults to on in validation and off in load tests. Independent of request capture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_timings: Option<bool>,
    /// Page metrics to record as custom samples under their transaction: a list of `FCP`,
    /// `LCP`, `CLS`, `INP`, `DOMContentLoaded` and `Load`; `true` for the default set (`LCP`
    /// and `Load`), `false` or `[]` for none. Default `true`. Needs `capture` (the same DevTools session). A flow's
    /// override replaces the list whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metrics: Option<BrowserMetrics>,
    /// Screenshots of the page: of a failed transaction in a run, for its error in the results
    /// store.
    #[serde(default, skip_serializing_if = "BrowserScreenshots::is_empty")]
    pub screenshots: BrowserScreenshots,
    /// Options of the browser context each user gets: a subset of Playwright's
    /// `browser.newContext()` options.
    #[serde(default, skip_serializing_if = "ContextSettings::is_empty")]
    pub context: ContextSettings,
    /// Requests the browser does not send: host patterns (`google-analytics.com` matches that
    /// host and its subdomains, `*.doubleclick.net` only its subdomains, optionally with a
    /// `:port`) or URL globs on the whole URL (`*` any characters but `/`, `**` any
    /// characters). A blocked request is no sample and fails nothing, unless it is a page's
    /// main document. A flow's override replaces the list whole; `[]` blocks nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<Vec<String>>,
    /// Requests sent as usual but not recorded: no sample, nothing in a validation's list, and
    /// a failure fails nothing, unless it is a page's main document. Patterns as for `block`,
    /// which wins when both match. A flow's override replaces the list whole; `[]` ignores
    /// nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignore: Option<Vec<String>>,
    /// Throttling of the user's pages, as Chrome DevTools throttles them: one of DevTools'
    /// presets (`3g`, `slow4g`, `fast4g`), `none`, or `{ latency, downloadKbps, uploadKbps }`.
    /// Every page of the user gets it, popups and the service workers, shared workers and
    /// out-of-process frames of its pages included; `vu.browserNetwork()` sets other
    /// conditions for one user. The latency delays each response at the browser (the server
    /// gets the request at once) and the upload limit slows what reaches the server; the
    /// download limit reaches the server only as TCP backpressure. Request samples show the
    /// times the throttled page sees. A flow's override replaces it whole; `none` turns a
    /// profile's off. Default `none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<BrowserNetwork>,
    /// What a headless browser identifies as. `chrome` (the default): the regular Chrome it
    /// is, as the same build reports when headed, in its user agent and client hints, without
    /// the headless marker. `headless`: its own headless identity (`HeadlessChrome`). A
    /// `context.userAgent` replaces either: the page then sends that user agent, and the client
    /// hints are Playwright's for it. A headed browser identifies as regular Chrome anyway.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headless_identity: Option<HeadlessIdentity>,
    /// What a new user (`newUserEachIteration`) gets of the browser. `new` (the default): a new
    /// connection to the browser and a new context, as a browser started for the user would
    /// have, with its own connections to the site. `reset`: the browser context and page of a
    /// user that ended before it on the same worker, reset to a new user's state: its other
    /// pages closed, its page at `about:blank` with an empty history, cookies, HTTP cache, and
    /// every origin's storage cleared (local and session storage, IndexedDB, Cache Storage,
    /// service workers). Its connections to the site stay open, so the site sees fewer
    /// connections and TLS handshakes than its new users would make (measured: about 11% less
    /// browser CPU, 0.25 instead of 1.2 new connections per user). A context the reset cannot
    /// restore (one the flow routed, gave init scripts, permissions or headers, and the like) is
    /// never handed on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_user_context: Option<NewUserContext>,
    /// Not a setting of its own: the flow's `http.proxy`, which the engine gives its browser
    /// contexts too.
    #[serde(skip)]
    #[schemars(skip)]
    pub proxy: Option<Proxy>,
}

/// Throttling of a user's pages: a preset of Chrome DevTools, `none`, or conditions of its
/// own. The same shapes as `vu.browserNetwork()` takes; both are read here, so a setting and a
/// script agree on what is valid.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(untagged, try_from = "serde_json::Value")]
pub enum BrowserNetwork {
    Preset(BrowserNetworkPreset),
    Custom(BrowserNetworkConditions),
}

/// A throttling preset: Chrome DevTools' own, by the name its menu gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub enum BrowserNetworkPreset {
    /// No throttling; turns off a profile's for a flow or user.
    #[serde(rename = "none")]
    None,
    /// DevTools' "3G": 2000 ms latency, 400 kbit/s down and up.
    #[serde(rename = "3g")]
    ThreeG,
    /// DevTools' "Slow 4G": 562.5 ms latency, 1440 kbit/s down, 675 kbit/s up.
    #[serde(rename = "slow4g")]
    Slow4g,
    /// DevTools' "Fast 4G": 165 ms latency, 8100 kbit/s down, 1350 kbit/s up.
    #[serde(rename = "fast4g")]
    Fast4g,
}

/// Throttling of its own, in DevTools' units for a custom profile. What is left out is not
/// throttled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrowserNetworkConditions {
    /// Added to each request's round trip, for example `150ms`. Default none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Dur")]
    pub latency: Option<Dur>,
    /// Download throughput in kbit/s, above 0. Default unlimited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub download_kbps: Option<f64>,
    /// Upload throughput in kbit/s, above 0. Default unlimited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub upload_kbps: Option<f64>,
}

/// Network conditions as Chrome DevTools takes them (`Network.emulateNetworkConditionsByRule`):
/// latency in milliseconds, throughput in bytes per second, -1 for unlimited.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkConditions {
    pub latency: f64,
    pub download_throughput: f64,
    pub upload_throughput: f64,
}

impl BrowserNetworkPreset {
    /// Every preset, in the order messages list them.
    pub const ALL: [BrowserNetworkPreset; 4] = [
        BrowserNetworkPreset::None,
        BrowserNetworkPreset::ThreeG,
        BrowserNetworkPreset::Slow4g,
        BrowserNetworkPreset::Fast4g,
    ];

    pub fn name(self) -> &'static str {
        match self {
            BrowserNetworkPreset::None => "none",
            BrowserNetworkPreset::ThreeG => "3g",
            BrowserNetworkPreset::Slow4g => "slow4g",
            BrowserNetworkPreset::Fast4g => "fast4g",
        }
    }

    /// The preset as latency in milliseconds and download and upload in kbit/s: Chrome
    /// DevTools' values, which include its request-level correction factors. The one table of
    /// them.
    fn values(self) -> Option<(f64, f64, f64)> {
        match self {
            BrowserNetworkPreset::None => None,
            BrowserNetworkPreset::ThreeG => Some((2000.0, 400.0, 400.0)),
            BrowserNetworkPreset::Slow4g => Some((562.5, 1440.0, 675.0)),
            BrowserNetworkPreset::Fast4g => Some((165.0, 8100.0, 1350.0)),
        }
    }
}

/// kbit/s, as DevTools' custom profiles take them, in bytes per second.
fn kbps_to_bytes(kbps: f64) -> f64 {
    kbps * 1000.0 / 8.0
}

impl BrowserNetwork {
    /// The conditions the browser is given; None for no throttling (`none`, or an object that
    /// sets nothing).
    pub fn conditions(&self) -> Option<NetworkConditions> {
        let (latency, download, upload) = match self {
            BrowserNetwork::Preset(preset) => {
                let (latency, download, upload) = preset.values()?;
                (latency, Some(download), Some(upload))
            }
            BrowserNetwork::Custom(custom) => (
                custom.latency.map_or(0.0, |d| d.0.as_secs_f64() * 1000.0),
                custom.download_kbps,
                custom.upload_kbps,
            ),
        };
        if latency == 0.0 && download.is_none() && upload.is_none() {
            return None;
        }
        Some(NetworkConditions {
            latency,
            download_throughput: download.map_or(-1.0, kbps_to_bytes),
            upload_throughput: upload.map_or(-1.0, kbps_to_bytes),
        })
    }
}

impl TryFrom<serde_json::Value> for BrowserNetwork {
    type Error = String;
    fn try_from(value: serde_json::Value) -> Result<Self, String> {
        let shapes = || {
            let names: Vec<_> = BrowserNetworkPreset::ALL.iter().map(|p| p.name()).collect();
            format!(
                "a preset ({}) or an object {{ latency, downloadKbps, uploadKbps }}",
                names.join(", ")
            )
        };
        match value {
            serde_json::Value::String(name) => BrowserNetworkPreset::ALL
                .into_iter()
                .find(|p| p.name() == name)
                .map(BrowserNetwork::Preset)
                .ok_or_else(|| format!("unknown network preset `{name}`; write {}", shapes())),
            value @ serde_json::Value::Object(_) => {
                let custom: BrowserNetworkConditions =
                    serde_json::from_value(value).map_err(|e| e.to_string())?;
                for (key, kbps) in [
                    ("downloadKbps", custom.download_kbps),
                    ("uploadKbps", custom.upload_kbps),
                ] {
                    if kbps.is_some_and(|k| !(k > 0.0 && k.is_finite())) {
                        return Err(format!(
                            "{key} must be above 0 kbit/s; leave it out for no limit"
                        ));
                    }
                }
                Ok(BrowserNetwork::Custom(custom))
            }
            other => Err(format!("the network is {}, not `{other}`", shapes())),
        }
    }
}

impl JsonSchema for BrowserNetwork {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "BrowserNetwork".into()
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let preset = generator.subschema_for::<BrowserNetworkPreset>();
        let custom = generator.subschema_for::<BrowserNetworkConditions>();
        schemars::json_schema!({ "anyOf": [preset, custom] })
    }
}

/// What a headless browser identifies as: the regular Chrome it is, or its own headless identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub enum HeadlessIdentity {
    /// The regular Chrome it is: user agent and client hints as the same build reports when
    /// headed.
    #[serde(rename = "chrome")]
    Chrome,
    /// Its own headless identity, `HeadlessChrome` in the user agent and client hints.
    #[serde(rename = "headless")]
    Headless,
}

/// What a new user gets of the browser: a reset context of a user before it, or a new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub enum NewUserContext {
    /// A new connection to the browser and a new context (the default).
    #[serde(rename = "new")]
    New,
    /// The context and page of a user that ended, reset to a new user's state; its
    /// connections to the site stay open.
    #[serde(rename = "reset")]
    Reset,
}

/// The page metrics a browser flow can record, in the order results list them.
pub const PAGE_METRICS: [&str; 6] = ["FCP", "LCP", "CLS", "INP", "DOMContentLoaded", "Load"];
/// What `metrics: true` (and no setting) records: LCP and Load, the two most runs report on.
/// INP is never in it: it is the only one that runs a script in the page and turns on the
/// DevTools `Runtime` domain (measured: about 0.2 ms of bt's CPU per page load on its own).
pub const DEFAULT_PAGE_METRICS: [&str; 2] = ["LCP", "Load"];

/// Which page metrics to record: `true` (the default set), `false`, or a list of names.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(untagged, try_from = "RawBrowserMetrics")]
pub enum BrowserMetrics {
    Default(bool),
    Only(Vec<String>),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawBrowserMetrics {
    Default(bool),
    Only(Vec<String>),
}

impl TryFrom<RawBrowserMetrics> for BrowserMetrics {
    type Error = String;
    fn try_from(raw: RawBrowserMetrics) -> Result<Self, String> {
        match raw {
            RawBrowserMetrics::Default(on) => Ok(BrowserMetrics::Default(on)),
            RawBrowserMetrics::Only(names) => {
                if let Some(unknown) = names.iter().find(|n| !PAGE_METRICS.contains(&n.as_str())) {
                    return Err(format!(
                        "unknown page metric `{unknown}`; valid ones are {}",
                        PAGE_METRICS.join(", ")
                    ));
                }
                Ok(BrowserMetrics::Only(names))
            }
        }
    }
}

impl BrowserMetrics {
    /// The metrics selected, in [`PAGE_METRICS`] order.
    pub fn selected(&self) -> Vec<&'static str> {
        match self {
            BrowserMetrics::Default(true) => DEFAULT_PAGE_METRICS.to_vec(),
            BrowserMetrics::Default(false) => Vec::new(),
            BrowserMetrics::Only(names) => PAGE_METRICS
                .into_iter()
                .filter(|m| names.iter().any(|n| n == m))
                .collect(),
        }
    }
}

impl JsonSchema for BrowserMetrics {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "BrowserMetrics".into()
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "anyOf": [
                {"type": "boolean"},
                {"type": "array", "items": {"type": "string", "enum": PAGE_METRICS}, "uniqueItems": true},
            ]
        })
    }
}

/// Screenshots of the page of a failed transaction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrowserScreenshots {
    /// Take one when a transaction that used the browser fails, for its error in the results
    /// store. Default true. Taken only when the run stores error details.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_error: Option<bool>,
    /// Image format: `webp` (lossy, quality 80 unless `quality` says otherwise), `jpeg` or
    /// `png`. Default `webp`.
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub image_type: Option<BrowserScreenshotType>,
    /// Quality of a `jpeg` or `webp` screenshot, from 1 to 100; `webp` at 100 is lossless.
    /// Not for `png`. Default 80 for `webp`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub enum BrowserScreenshotType {
    #[serde(rename = "png")]
    Png,
    #[serde(rename = "jpeg")]
    Jpeg,
    #[serde(rename = "webp")]
    Webp,
}

impl BrowserScreenshots {
    pub fn is_empty(&self) -> bool {
        *self == BrowserScreenshots::default()
    }

    /// These settings on top of `base`, field by field.
    pub fn over(&self, base: &BrowserScreenshots) -> BrowserScreenshots {
        BrowserScreenshots {
            on_error: self.on_error.or(base.on_error),
            image_type: self.image_type.or(base.image_type),
            quality: self.quality.or(base.quality),
        }
    }
}

/// Size of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrowserViewport {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl std::str::FromStr for BrowserViewport {
    type Err = String;
    /// `WIDTHxHEIGHT` in pixels, as `bt validate --viewport 390x844` takes it; `×` and `X`
    /// do too. Each at least 1, as `bt check` asks of a `viewport` setting.
    fn from_str(text: &str) -> Result<Self, String> {
        let fail = || {
            format!(
                "`{text}` is not a viewport size; write WIDTHxHEIGHT in pixels, for example 1280x720 or 390x844"
            )
        };
        let (width, height) = text.trim().split_once(['x', 'X', '×']).ok_or_else(fail)?;
        let number = |part: &str| -> Result<u32, String> {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return Err(fail());
            }
            match part.parse::<u32>() {
                Ok(0) => Err(format!(
                    "`{text}`: the width and the height must be at least 1"
                )),
                Ok(n) => Ok(n),
                Err(_) => Err(format!("`{text}` is too large for a viewport size")),
            }
        };
        Ok(BrowserViewport {
            width: number(width)?,
            height: number(height)?,
        })
    }
}

impl std::fmt::Display for BrowserViewport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x{}", self.width, self.height)
    }
}

/// Options of a user's browser context. Each is Playwright's option of the same name.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContextSettings {
    /// Locale of the page, for example `nl-NL`. Sets `navigator.language` and the
    /// `Accept-Language` header.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
    /// Time zone of the page, for example `Europe/Amsterdam`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone_id: Option<String>,
    /// User agent the page sends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    /// Headers the page sends with every request.
    #[serde(
        default,
        rename = "extraHTTPHeaders",
        skip_serializing_if = "Map::is_empty"
    )]
    pub extra_http_headers: Map<String>,
    /// Accept invalid certificates. Unset, the browser follows the run: it accepts any
    /// certificate unless the profile's `http.verifyCertificates` or `--verify-tls` asks for
    /// checks.
    #[serde(
        default,
        rename = "ignoreHTTPSErrors",
        skip_serializing_if = "Option::is_none"
    )]
    pub ignore_https_errors: Option<bool>,
    /// Run the page's JavaScript. Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub java_script_enabled: Option<bool>,
    /// Device pixel ratio of the page. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_scale_factor: Option<f64>,
    /// Emulate a mobile device: the `meta viewport` tag is honoured. Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_mobile: Option<bool>,
    /// The page supports touch events. Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_touch: Option<bool>,
    /// Value of the `prefers-color-scheme` media feature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_scheme: Option<BrowserColorScheme>,
    /// Value of the `prefers-reduced-motion` media feature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reduced_motion: Option<BrowserReducedMotion>,
    /// Position the page reports. Needs the `geolocation` permission to be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geolocation: Option<BrowserGeolocation>,
    /// Permissions granted to the page, for example `geolocation` or `notifications`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<String>,
    /// Start with the network offline. Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offline: Option<bool>,
    /// Credentials for HTTP authentication.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_credentials: Option<BrowserCredentials>,
    /// Bypass the Content-Security-Policy of pages. Default false.
    #[serde(default, rename = "bypassCSP", skip_serializing_if = "Option::is_none")]
    pub bypass_csp: Option<bool>,
    /// `block` keeps service workers from registering. Default `allow`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_workers: Option<BrowserServiceWorkers>,
    /// Base for relative URLs given to `page.goto()` and similar calls. Defaults to the
    /// profile's `http.baseUrl`.
    #[serde(default, rename = "baseURL", skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub enum BrowserColorScheme {
    #[serde(rename = "light")]
    Light,
    #[serde(rename = "dark")]
    Dark,
    #[serde(rename = "no-preference")]
    NoPreference,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub enum BrowserReducedMotion {
    #[serde(rename = "reduce")]
    Reduce,
    #[serde(rename = "no-preference")]
    NoPreference,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub enum BrowserServiceWorkers {
    #[serde(rename = "allow")]
    Allow,
    #[serde(rename = "block")]
    Block,
}

/// A position on Earth.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrowserGeolocation {
    /// Degrees north, from -90 to 90.
    pub latitude: f64,
    /// Degrees east, from -180 to 180.
    pub longitude: f64,
    /// Accuracy in meters, at least 0. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accuracy: Option<f64>,
}

/// Credentials for HTTP authentication.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrowserCredentials {
    /// Username sent to servers that ask for it.
    pub username: String,
    /// Password sent to servers that ask for it.
    pub password: String,
}

impl ContextSettings {
    pub fn is_empty(&self) -> bool {
        *self == ContextSettings::default()
    }

    /// These options on top of `base`: what is set here wins, field by field.
    pub fn over(&self, base: &ContextSettings) -> ContextSettings {
        ContextSettings {
            locale: self.locale.clone().or_else(|| base.locale.clone()),
            timezone_id: self
                .timezone_id
                .clone()
                .or_else(|| base.timezone_id.clone()),
            user_agent: self.user_agent.clone().or_else(|| base.user_agent.clone()),
            extra_http_headers: if self.extra_http_headers.is_empty() {
                base.extra_http_headers.clone()
            } else {
                self.extra_http_headers.clone()
            },
            ignore_https_errors: self.ignore_https_errors.or(base.ignore_https_errors),
            java_script_enabled: self.java_script_enabled.or(base.java_script_enabled),
            device_scale_factor: self.device_scale_factor.or(base.device_scale_factor),
            is_mobile: self.is_mobile.or(base.is_mobile),
            has_touch: self.has_touch.or(base.has_touch),
            color_scheme: self.color_scheme.or(base.color_scheme),
            reduced_motion: self.reduced_motion.or(base.reduced_motion),
            geolocation: self.geolocation.or(base.geolocation),
            permissions: if self.permissions.is_empty() {
                base.permissions.clone()
            } else {
                self.permissions.clone()
            },
            offline: self.offline.or(base.offline),
            http_credentials: self
                .http_credentials
                .clone()
                .or_else(|| base.http_credentials.clone()),
            bypass_csp: self.bypass_csp.or(base.bypass_csp),
            service_workers: self.service_workers.or(base.service_workers),
            base_url: self.base_url.clone().or_else(|| base.base_url.clone()),
        }
    }
}

impl BrowserSettings {
    pub fn is_empty(&self) -> bool {
        *self == BrowserSettings::default()
    }

    /// These settings on top of `base`: what is set here wins, `context` merges by field.
    pub fn over(&self, base: &BrowserSettings) -> BrowserSettings {
        BrowserSettings {
            viewport: self.viewport.or(base.viewport),
            timeout: self.timeout.or(base.timeout),
            navigation_timeout: self.navigation_timeout.or(base.navigation_timeout),
            capture: self.capture.or(base.capture),
            action_timings: self.action_timings.or(base.action_timings),
            metrics: self.metrics.clone().or_else(|| base.metrics.clone()),
            screenshots: self.screenshots.over(&base.screenshots),
            context: self.context.over(&base.context),
            block: self.block.clone().or_else(|| base.block.clone()),
            ignore: self.ignore.clone().or_else(|| base.ignore.clone()),
            network: self.network.or(base.network),
            headless_identity: self.headless_identity.or(base.headless_identity),
            new_user_context: self.new_user_context.or(base.new_user_context),
            proxy: self.proxy.clone().or_else(|| base.proxy.clone()),
        }
    }

    /// The `block` patterns in force.
    pub fn block_patterns(&self) -> &[String] {
        self.block.as_deref().unwrap_or_default()
    }

    /// Whether a headless browser identifies as the regular Chrome it is (the default).
    pub fn chrome_identity(&self) -> bool {
        self.headless_identity != Some(HeadlessIdentity::Headless)
    }

    /// Whether a new user may take over the reset context of a user before it (`reset`; not
    /// the default).
    pub fn reuses_context(&self) -> bool {
        self.new_user_context == Some(NewUserContext::Reset)
    }

    /// The `ignore` patterns in force.
    pub fn ignore_patterns(&self) -> &[String] {
        self.ignore.as_deref().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::BrowserViewport;

    #[test]
    fn a_viewport_size_is_width_x_height() {
        for text in ["1280x720", "1280X720", "1280×720", " 1280x720 "] {
            assert_eq!(
                text.parse::<BrowserViewport>(),
                Ok(BrowserViewport {
                    width: 1280,
                    height: 720
                }),
                "{text}"
            );
        }
        let size: BrowserViewport = "390x844".parse().unwrap();
        assert_eq!(size.to_string(), "390x844");
        for (text, says) in [
            ("1280", "WIDTHxHEIGHT"),
            ("1280x", "WIDTHxHEIGHT"),
            ("x720", "WIDTHxHEIGHT"),
            ("1280 x 720", "WIDTHxHEIGHT"),
            ("-1x720", "WIDTHxHEIGHT"),
            ("12.5x720", "WIDTHxHEIGHT"),
            ("0x720", "at least 1"),
            ("1280x0", "at least 1"),
            ("99999999999x720", "too large"),
        ] {
            let error = text.parse::<BrowserViewport>().unwrap_err();
            assert!(error.contains(says), "{text}: {error}");
        }
    }
}
