//! A request the user's browser sent, as an ordinary request sample. The glue
//! (`script/browser.js`, `script/browser-capture.js`) follows it through the page's DevTools
//! `Network.*` events and hands over one finished record; this records it like an HTTP
//! request, with its phases, in the transaction and retry attempt it started in.
use super::request::{charset_of, decode_text};
use super::*;
use crate::http::{ConnectionInfo, DIAGNOSTIC_LIMIT, ResponseStats};

/// One finished browser request, as `script/browser-capture.js` makes it and `browser.js`
/// adds what it belongs to. Times are milliseconds.
#[derive(serde::Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct BrowserRequest {
    pub name: String,
    pub url: String,
    pub method: String,
    pub resource_type: String,
    pub rule_source: Option<Vec<String>>,
    /// The page's main-frame document.
    pub document: bool,
    pub status: u16,
    /// `HTTP/1.1`, `HTTP/2` or `HTTP/3`.
    pub protocol: String,
    pub tls_version: Option<String>,
    pub remote_ip: Option<String>,
    pub remote_port: Option<u16>,
    /// Wall-clock start on the browser's machine, milliseconds since the Unix epoch.
    pub start_epoch_ms: f64,
    pub elapsed_ms: f64,
    pub ttfb_ms: f64,
    pub dns_ms: Option<f64>,
    pub connect_ms: Option<f64>,
    pub ssl_ms: Option<f64>,
    pub gap_ms: f64,
    pub wait_ms: f64,
    pub receive_ms: f64,
    pub reused: bool,
    /// An estimate: request line, headers and body as HTTP/1.1 would send them.
    pub sent: f64,
    /// Bytes received on the wire, headers included (`encodedDataLength`).
    pub received: f64,
    /// The body's bytes on the wire; none when Chromium's count cannot be trusted and nothing
    /// else gives it (`browser-capture.js`, `bodyOnWire`).
    #[serde(default)]
    pub encoded_bytes: Option<f64>,
    pub decoded_bytes: f64,
    pub compression: Option<String>,
    /// The page cancelled it after its response arrived (aborted, or left behind by a
    /// navigation): no failure, but its body may be incomplete.
    pub aborted: bool,
    pub error: Option<String>,
    /// The transaction index in this flow scope, or -1.
    #[serde(default = "none")]
    pub tx: i32,
    /// The retry attempt index in this flow scope, or -1.
    #[serde(default = "none")]
    pub retry: i32,
    /// The name of the transaction it started in.
    pub parent: Option<String>,
    /// It started in an earlier flow scope of the user: `tx` and `retry` are -1.
    pub stale: bool,
    // What inspection shows: present in a validation run, and for a failed request when a
    // sink keeps error details.
    pub request_headers: Option<String>,
    pub response_headers: Option<String>,
    pub request_body: Option<String>,
    pub request_body_base64: Option<String>,
    pub request_body_size: u64,
    pub content_type: Option<String>,
    pub body: Option<String>,
    pub body_base64: Option<String>,
    pub body_error: Option<String>,
    // Which request it is, in a validation run (`links` of `browser-capture.js`): unique per
    // hop within the run, the hop it was redirected from, and what made the page send it.
    pub request_id: Option<String>,
    pub redirected_from: Option<String>,
    pub initiator: Option<serde_json::Value>,
    /// The cookies the browser sent with it, without their values; `[]` when it reported
    /// sending none, absent when it did not say.
    pub cookies: Option<serde_json::Value>,
    /// The cookies it had for the request but withheld, with Chromium's reasons, no values.
    pub cookies_blocked: Option<serde_json::Value>,
}

fn none() -> i32 {
    -1
}

/// One page metric of a page load or of the interactions in a transaction, as
/// `script/browser.js` hands it over.
#[derive(serde::Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct PageMetric {
    /// `FCP`, `LCP`, `CLS`, `INP`, `DOMContentLoaded` or `Load`.
    pub name: String,
    /// Milliseconds, or the score for `unit: "score"` (CLS).
    pub value: f64,
    /// `ms` or `score`.
    pub unit: String,
    /// The transaction index in this flow scope, or -1.
    #[serde(default = "none")]
    pub tx: i32,
    /// The retry attempt index in this flow scope, or -1.
    #[serde(default = "none")]
    pub retry: i32,
    /// The name of the transaction it belongs to.
    pub parent: Option<String>,
    /// The path of the page load's document (`/checkout`): its context outside any transaction.
    pub page: Option<String>,
    /// When a time from the navigation's start was reached, on the browser's wall clock in
    /// milliseconds since the Unix epoch; none for a score and for INP. A validation places
    /// the navigation's start by it; the sample itself is recorded when it is handed over.
    pub epoch_ms: Option<f64>,
    /// LCP: the URL of its image, when it is one.
    pub url: Option<String>,
    /// LCP: its element (`img#hero`), in a validation run.
    pub element: Option<String>,
}

/// A page metric's value as a custom sample's duration: milliseconds as they are, a score
/// (CLS) times 1000, so that it survives the results' millisecond resolution (0.075 is 75).
pub const SCORE_SCALE: f64 = 1000.0;

/// What a browser transaction reports of the browser as it ends (`script/browser.js`): the
/// error that failed it, once for a failure, and a screenshot of the page.
#[derive(serde::Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct BrowserTxEnd {
    /// Why it failed, without ANSI colour codes; none when it did not fail of its own.
    pub message: Option<String>,
    /// The URL of the page.
    pub url: String,
    /// The screenshot, base64.
    pub image: Option<String>,
    pub mime_type: String,
    pub source: String,
    pub captured_at: u64,
    /// A validation run's event shows the screenshot.
    pub show: bool,
    /// In a validation run: what `block` and `ignore` patterns kept out of the transaction,
    /// as `[{ pattern, blocked, ignored }]`.
    pub filtered: Option<serde_json::Value>,
    /// In a validation run, of a failed transaction: the page's title and the start of its
    /// visible text.
    pub title: Option<String>,
    pub text: Option<String>,
}

/// A validation event shows a screenshot's image up to this size; a larger one only by its size.
const SHOWN_IMAGE_LIMIT: usize = 1024 * 1024;

impl BrowserTxEnd {
    /// Adds what a later report says: its error replaces an earlier one, its image is added.
    pub(super) fn add(&mut self, later: BrowserTxEnd) {
        if later.message.is_some() {
            self.message = later.message;
            self.url = later.url;
        }
        if later.image.is_some() {
            self.image = later.image;
            self.mime_type = later.mime_type;
            self.source = later.source;
            self.captured_at = later.captured_at;
            self.show = later.show;
        }
        if later.filtered.is_some() {
            self.filtered = later.filtered;
        }
        if later.title.is_some() || later.text.is_some() {
            self.title = later.title;
            self.text = later.text;
        }
    }

    /// What a validation run's event shows of the page a failed transaction left: `{ title,
    /// text }`, the text cut at 2000 characters by the glue.
    pub(super) fn page(&self) -> Option<serde_json::Value> {
        (self.title.is_some() || self.text.is_some())
            .then(|| serde_json::json!({"title": self.title, "text": self.text}))
    }

    /// The error detail of the failed transaction, with the screenshot unless the event shows it.
    pub(super) fn detail(&self) -> Option<bt_sink::ErrorDetail<'_>> {
        let message = self.message.as_deref()?;
        Some(bt_sink::ErrorDetail {
            url: &self.url,
            message,
            protocol: bt_sink::BROWSER,
            screenshot: self.image.as_deref().filter(|_| !self.show).map(|data| {
                bt_sink::Screenshot {
                    mime_type: &self.mime_type,
                    data,
                }
            }),
            ..Default::default()
        })
    }

    /// What a validation run's event shows of the screenshot: `{ mimeType, width, height,
    /// size, base64? }`, the image left out past 1 MiB.
    pub(super) fn shown(&self) -> Option<serde_json::Value> {
        use base64::Engine as _;
        let encoded = self.image.as_deref().filter(|_| self.show)?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .ok()?;
        let (width, height) = image_size(&bytes).unwrap_or_default();
        let mut shown = serde_json::json!({
            "mimeType": self.mime_type, "width": width, "height": height, "size": bytes.len(),
            "source": self.source, "capturedAt": self.captured_at,
        });
        if bytes.len() <= SHOWN_IMAGE_LIMIT {
            shown["base64"] = encoded.into();
        }
        Some(shown)
    }
}

/// Width and height of a PNG, JPEG or WebP image, from its header.
pub(super) fn image_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let be16 = |at: usize| Some(u16::from_be_bytes([*bytes.get(at)?, *bytes.get(at + 1)?]));
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.get(12..16) == Some(b"IHDR") {
        let be32 = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
        return Some((be32(16)?, be32(20)?));
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return webp_size(bytes);
    }
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    // JPEG: the segments up to the first start of frame (SOF0 to SOF15, without DHT, JPG and
    // DAC), whose header holds the height and the width.
    let mut at = 2;
    while *bytes.get(at)? == 0xff {
        let marker = *bytes.get(at + 1)?;
        if (0xc0..=0xcf).contains(&marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            return Some((u32::from(be16(at + 7)?), u32::from(be16(at + 5)?)));
        }
        at += 2 + usize::from(be16(at + 2)?);
    }
    None
}

/// Width and height of a WebP image: its first chunk is a lossy frame (`VP8 `), a lossless one
/// (`VP8L`) or the extended header (`VP8X`).
fn webp_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let at = |from: usize, len: usize| bytes.get(from..from + len);
    let le = |from: usize, len: usize| {
        at(from, len).map(|b| b.iter().rev().fold(0u32, |n, &x| n << 8 | u32::from(x)))
    };
    match at(12, 4)? {
        b"VP8 " if at(23, 3)? == [0x9d, 0x01, 0x2a] => {
            Some((le(26, 2)? & 0x3fff, le(28, 2)? & 0x3fff))
        }
        b"VP8L" if *bytes.get(20)? == 0x2f => {
            let bits = le(21, 4)?;
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        b"VP8X" => Some((le(24, 3)? + 1, le(27, 3)? + 1)),
        _ => None,
    }
}

fn millis(ms: f64) -> Duration {
    Duration::from_secs_f64(if ms.is_finite() { ms.max(0.0) } else { 0.0 } / 1000.0)
}

/// At most `limit` bytes of `text`, cut at a character boundary; whether it was cut.
fn cut(text: &str, limit: usize) -> (&str, bool) {
    if text.len() <= limit {
        return (text, false);
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (&text[..end], true)
}

impl User<'_> {
    /// Records `request`. `tx` is its transaction when that is still open; `ended` the one
    /// it started in when that ended before it finished: it keeps the transaction's name and
    /// adds nothing to it.
    pub(super) fn record_browser_request(
        &self,
        request: &BrowserRequest,
        tx: Option<&Tx>,
        ended: Option<&Tx>,
    ) {
        let elapsed = millis(request.elapsed_ms);
        // Chromium's wall clock for its start: the same clock as bt's when the browser runs
        // on this machine. A start that would end in the future is moved back.
        let now = Instant::now();
        let wall_now = std::time::SystemTime::now();
        let start_wall = std::time::UNIX_EPOCH + millis(request.start_epoch_ms);
        let ago = wall_now
            .duration_since(start_wall)
            .unwrap_or_default()
            .max(elapsed);
        let started = now.checked_sub(ago).unwrap_or(now);
        let end = wall_now - (ago - elapsed);
        let inspect = request.request_headers.is_some();
        let sent = request.sent.max(0.0) as u64;
        let received = request.received.max(0.0) as u64;
        if let Some(tx) = tx {
            tx.add_sample(elapsed);
            tx.sent.set(tx.sent.get() + sent);
            tx.received.set(tx.received.get() + received);
        }
        let destination = request.remote_ip.as_deref().and_then(|ip| {
            ip.trim_start_matches('[')
                .trim_end_matches(']')
                .parse::<std::net::IpAddr>()
                .ok()
        });
        let stats = ResponseStats {
            started: Some(started),
            connection: ConnectionInfo {
                dns_ms: request.dns_ms,
                connection_ms: request.connect_ms,
                ssl_ms: request.ssl_ms,
                source: None,
                destination: destination
                    .zip(request.remote_port)
                    .map(|(ip, port)| std::net::SocketAddr::new(ip, port)),
                tls_version: request.tls_version.clone().map(std::borrow::Cow::Owned),
            },
            reused: request.reused,
            ttfb_ms: request.ttfb_ms,
            wait_ms: request.wait_ms,
            overhead_ms: 0.0,
            after_duration_ms: None,
            prior_ms: 0.0,
            gap_ms: request.gap_ms,
            receive_ms: request.receive_ms,
            total_ms: request.elapsed_ms.max(0.0),
            encoded_bytes: request.encoded_bytes.map(|bytes| bytes.max(0.0) as u64),
            decoded_bytes: Some(request.decoded_bytes.max(0.0) as u64),
            compression: request.compression.clone(),
            measured: None,
        };
        let (body, sent_body) = if inspect {
            self.browser_bodies(request)
        } else {
            (None, None)
        };
        let error = request.error.as_deref();
        let message = error.unwrap_or("");
        let responded = request.status > 0;
        let detail = inspect.then(|| bt_sink::ErrorDetail {
            url: &request.url,
            assertions: if responded { message } else { "" },
            message: if responded { "" } else { message },
            request_headers: request.request_headers.as_deref().unwrap_or(""),
            response_headers: request.response_headers.as_deref().unwrap_or(""),
            response_body: body.as_deref(),
            request_body: sent_body.as_deref(),
            protocol: &request.protocol,
            screenshot: None,
        });
        let setup = [request.dns_ms, request.connect_ms, request.ssl_ms];
        let sample = Sample {
            flow: self.validation_flow,
            attempted_ip: destination,
            response_stats: Some(&stats),
            detail: detail.as_ref(),
            ok: error.is_none(),
            elapsed,
            latency: millis(request.ttfb_ms).min(elapsed),
            connect: setup
                .iter()
                .any(Option::is_some)
                .then(|| millis(setup.iter().flatten().sum())),
            sent,
            received,
            status: request.status,
            error,
            browser: true,
            ..Sample::new(Kind::Request, &request.name).in_transaction(tx.or(ended))
        };
        let sample = match (tx.or(ended), request.parent.as_deref()) {
            (None, Some(parent)) => Sample {
                parent: Some(parent),
                ..sample
            },
            _ => sample,
        };
        self.recorder.borrow_mut().record_at(&sample, end);
    }

    /// Records page metric `metric` as a custom sample under transaction `tx`, or `ended`, the
    /// one it belongs to when that ended already (it keeps its name and adds nothing to it).
    /// It is named after that transaction, or outside any after its page's path
    /// ([`bt_sink::page_metric_name`]: `Log in › LCP`), which tells it apart from the flow's own
    /// custom samples. It is no request: it counts toward no request count, rate or bytes, it
    /// never fails, and it adds nothing to a `sumSamples` transaction's time.
    pub(super) fn record_page_metric(
        &self,
        metric: &PageMetric,
        tx: Option<&Tx>,
        ended: Option<&Tx>,
    ) {
        let score = metric.unit == "score";
        let elapsed = millis(if score {
            metric.value * SCORE_SCALE
        } else {
            metric.value
        });
        // Recorded now: a sink's sample times only move forward (BreakTest DB refuses a time
        // before what it was told is complete), and LCP and CLS are known only when final.
        let end = std::time::SystemTime::now();
        let owner = tx.or(ended).map(|t| t.name.as_str());
        let context = owner
            .or(metric.parent.as_deref())
            .or(metric.page.as_deref())
            .unwrap_or("/");
        let name = bt_sink::page_metric_name(context, &metric.name);
        let shown = (self.verbose && self.recorder.borrow().json).then(|| {
            let mut shown = serde_json::json!({
                "metric": metric.name, "page": metric.page,
                "value": metric.value, "unit": metric.unit,
                "url": metric.url, "element": metric.element,
            });
            // A time from the navigation's start: where the navigation started, on the clock
            // of the samples' `startMs` (Chromium's wall clock, as for its requests).
            if let Some(reached) = metric.epoch_ms.filter(|ms| ms.is_finite() && *ms > 0.0) {
                let started = std::time::UNIX_EPOCH + millis(reached - metric.value);
                let ago = end.duration_since(started).unwrap_or_default();
                let at = Instant::now().checked_sub(ago).unwrap_or_else(Instant::now);
                shown["navigationStartMs"] = self.recorder.borrow().origin_ms(at).into();
            }
            shown
        });
        let sample = Sample {
            flow: self.validation_flow,
            elapsed,
            page_metric: shown.as_ref(),
            ..Sample::new(Kind::Custom, &name).in_transaction(tx.or(ended))
        };
        let sample = match (tx.or(ended), metric.parent.as_deref()) {
            (None, Some(parent)) => Sample {
                parent: Some(parent),
                ..sample
            },
            _ => sample,
        };
        self.recorder.borrow_mut().record_at(&sample, end);
    }

    /// The response and request bodies of `request` as inspection shows them, and what the
    /// next request event carries besides (in a validation run that prints events).
    fn browser_bodies(&self, request: &BrowserRequest) -> (Option<String>, Option<String>) {
        use base64::Engine as _;
        let base64 = &base64::engine::general_purpose::STANDARD;
        let shows = self.verbose && self.recorder.borrow().json;
        // Validation shows bodies whole, as for protocol requests, up to the size a script
        // may read; a failed request in a load run keeps what error details keep.
        let limit = if shows {
            crate::http::BODY_LIMIT
        } else {
            DIAGNOSTIC_LIMIT
        };
        let content_type = request.content_type.as_deref().unwrap_or("");
        let mut shown = serde_json::Map::new();
        shown.insert("method".into(), request.method.as_str().into());
        shown.insert("resourceType".into(), request.resource_type.as_str().into());
        if request.aborted {
            shown.insert("aborted".into(), true.into());
        }
        if let Some(source) = &request.rule_source {
            shown.insert("ruleSource".into(), serde_json::json!(source));
        }
        if let Some(id) = &request.request_id {
            shown.insert("requestId".into(), id.as_str().into());
        }
        if let Some(from) = &request.redirected_from {
            shown.insert("redirectedFrom".into(), from.as_str().into());
        }
        if let Some(initiator) = &request.initiator {
            shown.insert("initiator".into(), initiator.clone());
        }
        if let Some(cookies) = &request.cookies {
            shown.insert("cookies".into(), cookies.clone());
        }
        if let Some(blocked) = &request.cookies_blocked {
            shown.insert("cookiesBlocked".into(), blocked.clone());
        }
        let mut truncated = false;
        let body = if let Some(text) = &request.body {
            let (part, was_cut) = cut(text, limit);
            truncated = was_cut;
            Some(part.to_owned())
        } else if let Some(encoded) = &request.body_base64 {
            let bytes = base64.decode(encoded).unwrap_or_default();
            match super::inspect::image_type(&bytes, Some(content_type)) {
                Some(mime_type) if shows => {
                    let mut image = serde_json::json!({"mimeType": mime_type, "size": bytes.len()});
                    if bytes.len() <= limit {
                        image["base64"] = encoded.as_str().into();
                    } else {
                        truncated = true;
                    }
                    shown.insert("responseImage".into(), image);
                    None
                }
                _ if super::inspect::is_binary(&bytes, charset_of(content_type))
                    || bytes.contains(&0) =>
                {
                    // Noted, not shown: a font, a WebAssembly module, an image in a run.
                    Some(format!("binary, {} bytes", bytes.len()))
                }
                _ => {
                    truncated = bytes.len() > limit;
                    Some(decode_text(
                        &bytes,
                        charset_of(content_type).unwrap_or(encoding_rs::UTF_8),
                        limit,
                    ))
                }
            }
        } else {
            None
        };
        if let Some(why) = &request.body_error {
            shown.insert("responseBodyUnavailable".into(), why.as_str().into());
        }
        shown.insert("responseBodyTruncated".into(), truncated.into());
        let mut binary_size = 0;
        let sent_body = if let Some(text) = &request.request_body {
            Some(cut(text, limit).0.to_owned())
        } else if let Some(encoded) = &request.request_body_base64 {
            let bytes = base64.decode(encoded).unwrap_or_default();
            match String::from_utf8(bytes) {
                Ok(text) => Some(cut(&text, limit).0.to_owned()),
                Err(error) => {
                    binary_size = error.as_bytes().len();
                    shown.insert("requestBodyBase64".into(), encoded.as_str().into());
                    None
                }
            }
        } else {
            None
        };
        if request.request_body_size > 0 {
            shown.insert("requestBodySize".into(), request.request_body_size.into());
            // CDP may return only the inline parts of an upload.
            let shown_bytes = sent_body.as_ref().map_or(binary_size, String::len);
            shown.insert(
                "requestBodyTruncated".into(),
                ((shown_bytes as u64) < request.request_body_size).into(),
            );
        }
        if shows {
            self.recorder.borrow().inspect.show(shown);
        }
        (body, sent_body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_sizes_come_from_png_jpeg_and_webp_headers() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend_from_slice(&1280u32.to_be_bytes());
        png.extend_from_slice(&720u32.to_be_bytes());
        assert_eq!(image_size(&png), Some((1280, 720)));
        // SOI, an APP0 segment, then SOF0 with height 600 and width 800.
        let jpeg = [
            0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0, 0xff, 0xc0, 0, 11, 8, 0x02, 0x58, 0x03, 0x20, 1, 1,
            0x11, 0,
        ];
        assert_eq!(image_size(&jpeg), Some((800, 600)));
        // WebP: a lossy frame (width 1280, height 720), a lossless one and the extended header.
        let riff = |chunk: &[u8], body: &[u8]| {
            let mut v = b"RIFF\0\0\0\0WEBP".to_vec();
            v.extend_from_slice(chunk);
            v.extend_from_slice(&[0; 4]);
            v.extend_from_slice(body);
            v
        };
        let lossy = riff(
            b"VP8 ",
            &[0x50, 0x02, 0, 0x9d, 0x01, 0x2a, 0x00, 0x05, 0xd0, 0x02],
        );
        assert_eq!(image_size(&lossy), Some((1280, 720)));
        let bits = 1279u32 | 719 << 14;
        let mut body = vec![0x2f];
        body.extend_from_slice(&bits.to_le_bytes());
        assert_eq!(image_size(&riff(b"VP8L", &body)), Some((1280, 720)));
        let extended = riff(b"VP8X", &[0, 0, 0, 0, 0xff, 0x04, 0, 0xcf, 0x02, 0]);
        assert_eq!(image_size(&extended), Some((1280, 720)));
        assert_eq!(image_size(&lossy[..20]), None);
        assert_eq!(image_size(b"GIF89a"), None);
        assert_eq!(image_size(&jpeg[..12]), None);
    }
}
