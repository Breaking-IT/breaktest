//! One offline document. The data script contains all run labels.
//! The viewer reads it as JSON and escapes displayed labels, including tooltips.
use base64::{Engine as _, engine::general_purpose::STANDARD};

use flate2::{Compression, write::GzEncoder};
use std::{io::Write, sync::LazyLock};

// Offline reports use a classic script. Studio imports the same module directly.
static VIEWER: LazyLock<String> = LazyLock::new(|| {
    let tags = include_str!("../assets/tag-explorer.mjs");
    let (source, _) = tags
        .rsplit_once("\nexport {")
        .expect("tag viewer module exports");
    [source, "\n;\n", BUNDLE].concat()
});
const BUNDLE: &str = concat!(
    include_str!("../assets/vendor/echarts.common.min.js"),
    "\n;\n",
    include_str!("../assets/comparison.js"),
    "\n",
    include_str!("../assets/report.js")
);
const NOTICES: &str = concat!(
    include_str!("../assets/vendor/echarts-license.txt"),
    "\n",
    include_str!("../assets/vendor/Inter-OFL.txt")
);

/// How a report writes dates and times. Without one it uses this machine's time zone, a written
/// out date and a 24-hour clock.
#[derive(Debug, Default, serde::Deserialize)]
pub struct Clock {
    /// Seconds ahead of UTC at the start of each run of the report, the baseline first.
    offsets: Vec<i32>,
    /// The order of the date, such as `yyyy-MM-dd`.
    date: Option<String>,
    hour12: bool,
}

impl Clock {
    fn local(reports: &[&crate::Report]) -> Self {
        Self {
            offsets: reports.iter().map(|r| local_offset(r)).collect(),
            ..Self::default()
        }
    }

    /// Attributes of the page's body, which the viewer reads. The date is copied only when it
    /// has nothing but the letters and separators of a date, so it cannot leave its attribute.
    fn attributes(&self) -> String {
        let mut text = format!(
            r#"data-offset="{}""#,
            self.offsets.first().copied().unwrap_or_default()
        );
        if let Some(date) = &self.date
            && date.chars().all(|c| "yMd-/.".contains(c))
        {
            text += &format!(r#" data-date="{date}""#);
        }
        if self.hour12 {
            text += r#" data-hour12="true""#;
        }
        text
    }
}

/// Build a self-contained HTML report from the same aggregate data as the JSON export.
pub fn html(report: &crate::Report, clock: Option<Clock>) -> Result<String, String> {
    render(
        report,
        &clock.unwrap_or_else(|| Clock::local(&[report])),
        &[report],
    )
}

fn local_offset(report: &crate::Report) -> i32 {
    report
        .run
        .started_ms
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|t| t.with_timezone(&chrono::Local).offset().local_minus_utc())
        .unwrap_or_default()
}

/// The first run is the baseline. Both full reports share one offline viewer.
pub fn comparison_html(
    a: &crate::Report,
    b: &crate::Report,
    clock: Option<Clock>,
) -> Result<String, String> {
    let clock = clock
        .filter(|clock| clock.offsets.len() == 2)
        .unwrap_or_else(|| Clock::local(&[a, b]));
    render(&([a, b], &clock.offsets), &clock, &[a, b])
}

// Include the same comparison logic as Studio in the offline classic script.
const COMPATIBILITY: &str = include_str!("../assets/compatibility.mjs");

// Reuse the compressed library across exports in the same Studio session.
static PACKED_VIEWER: LazyLock<Result<String, String>> = LazyLock::new(|| {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
    encoder
        .write_all(COMPATIBILITY.trim_start_matches("export ").as_bytes())
        .map_err(|e| e.to_string())?;
    encoder
        .write_all(VIEWER.as_bytes())
        .map_err(|e| e.to_string())?;
    pack(encoder)
});

fn pack(encoder: GzEncoder<Vec<u8>>) -> Result<String, String> {
    Ok(STANDARD.encode(encoder.finish().map_err(|e| e.to_string())?))
}

// Imported Markdown is untrusted. Keep the text of links and images without
// emitting destinations, and show raw HTML literally, even inside tables.
fn summaries(reports: &[&crate::Report]) -> String {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};
    let mut out = String::new();
    for (side, report) in reports.iter().enumerate() {
        let markdown = &report.run.summary_markdown;
        if markdown.trim().is_empty() {
            continue;
        }
        let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
        let events = Parser::new_ext(markdown, options).filter_map(|event| match event {
            Event::Html(text) | Event::InlineHtml(text) => Some(Event::Text(text)),
            Event::Start(Tag::Link { .. } | Tag::Image { .. })
            | Event::End(TagEnd::Link | TagEnd::Image) => None,
            Event::SoftBreak => Some(Event::HardBreak),
            _ => Some(event),
        });
        out.push_str(&format!(
            r#"<section class="written-summary" data-side="{side}"><h2>Test summary</h2><article>"#
        ));
        html::push_html(&mut out, events);
        out.push_str("</article></section>");
    }
    out
}

fn render(
    payload: &impl serde::Serialize,
    clock: &Clock,
    reports: &[&crate::Report],
) -> Result<String, String> {
    // Stream directly into gzip. Base64 cannot terminate the inert script element.
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    serde_json::to_writer(&mut encoder, payload).map_err(|e| e.to_string())?;
    let data = pack(encoder)?;
    let viewer = PACKED_VIEWER.as_ref().map_err(Clone::clone)?;
    let loader = include_str!("../assets/loader.js");
    let body = format!(
        include_str!("../assets/body.html"),
        summaries = summaries(reports),
        logo = STANDARD.encode(include_bytes!("../assets/breaktest.ico"))
    );
    let font = STANDARD.encode(include_bytes!("../assets/vendor/inter-latin.woff2"));
    let css = concat!(
        include_str!("../assets/report.css"),
        include_str!("../assets/tag-explorer.css")
    );
    let clock = clock.attributes();
    Ok(format!(
        r#"<!doctype html>
<html lang="en" data-theme="dark"><head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:; base-uri 'none'; form-action 'none'">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>BreakTest performance report</title>
<style>@font-face{{font-family:Inter;src:url(data:font/woff2;base64,{font}) format('woff2');font-weight:100 900;font-display:swap}}
{css}</style></head>
<body {clock}>{body}
<script id="report-data" type="application/octet-stream">{data}</script>
<script id="report-viewer" type="application/octet-stream">{viewer}</script>
<script>{loader}</script>
<!-- {NOTICES} -->
</body></html>"#
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_of_a_report_is_written_as_inert_attributes() {
        let clock = |date: &str| Clock {
            offsets: vec![3600, 7200],
            date: Some(date.into()),
            hour12: true,
        };
        assert_eq!(
            clock("dd/MM/yyyy").attributes(),
            r#"data-offset="3600" data-date="dd/MM/yyyy" data-hour12="true""#
        );
        assert_eq!(
            clock("\"><script>").attributes(),
            r#"data-offset="3600" data-hour12="true""#
        );
        assert_eq!(Clock::default().attributes(), r#"data-offset="0""#);
    }

    #[test]
    fn inline_data_is_inert_and_round_trips() {
        let input = serde_json::json!({"name":"</ScRiPt><script>window.pwned=1</script><!--<&>😀"});
        let page = render(&input, &Clock::default(), &[]).unwrap();
        assert_eq!(page.to_ascii_lowercase().matches("</script").count(), 3);
        assert!(!NOTICES.contains("-->"));
        assert!(page.len() < VIEWER.len() * 3 / 4);
        let packed = STANDARD.decode(PACKED_VIEWER.as_ref().unwrap()).unwrap();
        let viewer =
            std::io::read_to_string(flate2::read::GzDecoder::new(packed.as_slice())).unwrap();
        assert!(viewer == format!("{}{}", COMPATIBILITY.trim_start_matches("export "), *VIEWER));
        let embedded = page
            .split_once("type=\"application/octet-stream\">")
            .unwrap()
            .1
            .split_once("</script>")
            .unwrap()
            .0;
        assert!(!embedded.contains('<'));
        assert_eq!(
            serde_json::from_reader::<_, serde_json::Value>(flate2::read::GzDecoder::new(
                STANDARD.decode(embedded).unwrap().as_slice()
            ))
            .unwrap(),
            input
        );
    }
}
