//! One offline document. The data script contains all run labels.
//! The viewer reads it as JSON and escapes displayed labels, including tooltips.
use base64::{Engine as _, engine::general_purpose::STANDARD};

use flate2::{Compression, write::GzEncoder};
use std::{io::Write, sync::LazyLock};

const VIEWER: &str = concat!(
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

/// Build a self-contained HTML report from the same aggregate data as the JSON export.
pub fn html(report: &crate::Report) -> Result<String, String> {
    render(report, local_offset(report))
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
pub fn comparison_html(a: &crate::Report, b: &crate::Report) -> Result<String, String> {
    let offsets = [local_offset(a), local_offset(b)];
    render(&([a, b], offsets), offsets[0])
}

// Reuse the compressed library across exports in the same Studio session.
static PACKED_VIEWER: LazyLock<Result<String, String>> = LazyLock::new(|| {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
    encoder
        .write_all(VIEWER.as_bytes())
        .map_err(|e| e.to_string())?;
    pack(encoder)
});

fn pack(encoder: GzEncoder<Vec<u8>>) -> Result<String, String> {
    Ok(STANDARD.encode(encoder.finish().map_err(|e| e.to_string())?))
}

fn render(payload: &impl serde::Serialize, offset: i32) -> Result<String, String> {
    // Stream directly into gzip. Base64 cannot terminate the inert script element.
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    serde_json::to_writer(&mut encoder, payload).map_err(|e| e.to_string())?;
    let data = pack(encoder)?;
    let viewer = PACKED_VIEWER.as_ref().map_err(Clone::clone)?;
    let loader = include_str!("../assets/loader.js");
    let body = format!(
        include_str!("../assets/body.html"),
        logo = STANDARD.encode(include_bytes!("../assets/breaktest.ico"))
    );
    let font = STANDARD.encode(include_bytes!("../assets/vendor/inter-latin.woff2"));
    let css = include_str!("../assets/report.css");
    Ok(format!(
        r#"<!doctype html>
<html lang="en" data-theme="dark"><head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:; base-uri 'none'; form-action 'none'">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>BreakTest performance report</title>
<style>@font-face{{font-family:Inter;src:url(data:font/woff2;base64,{font}) format('woff2');font-weight:100 900;font-display:swap}}
{css}</style></head>
<body data-offset="{offset}">{body}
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
    fn inline_data_is_inert_and_round_trips() {
        let input = serde_json::json!({"name":"</ScRiPt><script>window.pwned=1</script><!--<&>😀"});
        let page = render(&input, 3600).unwrap();
        assert_eq!(page.to_ascii_lowercase().matches("</script").count(), 3);
        assert!(!NOTICES.contains("-->"));
        assert!(page.len() < VIEWER.len() * 3 / 4);
        let packed = STANDARD.decode(PACKED_VIEWER.as_ref().unwrap()).unwrap();
        let viewer =
            std::io::read_to_string(flate2::read::GzDecoder::new(packed.as_slice())).unwrap();
        assert!(viewer == VIEWER);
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
