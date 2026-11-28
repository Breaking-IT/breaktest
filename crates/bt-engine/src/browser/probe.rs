//! The check of an endpoint before a run: the WebSocket upgrade a user would make, with bt's
//! version, so an unreachable server or another Playwright version fails before any user
//! starts, with what the server said.

use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const TIMEOUT: Duration = Duration::from_secs(10);

/// Upgrades one connection to `endpoint` and closes it.
pub async fn probe(endpoint: &url::Url) -> Result<(), String> {
    let fail = |what: String| format!("browser server {endpoint}: {what}");
    if endpoint.scheme() == "wss" {
        // A TLS endpoint is checked with the client a user connects with; a refusal then
        // shows only its status.
        let ws = tokio::time::timeout(
            TIMEOUT,
            yawc::WebSocket::connect(endpoint.clone()).with_request(
                yawc::HttpRequestBuilder::new().header("User-Agent", super::version::user_agent()),
            ),
        )
        .await
        .map_err(|_| fail(format!("no answer within {}s", TIMEOUT.as_secs())))?
        .map_err(|e| fail(e.to_string()))?;
        drop(ws);
        return Ok(());
    }
    let host = endpoint.host_str().unwrap_or_default();
    let port = endpoint.port_or_known_default().unwrap_or(80);
    let exchange = async {
        let mut stream = tokio::net::TcpStream::connect((host.trim_matches(['[', ']']), port))
            .await
            .map_err(|e| fail(format!("cannot connect: {e}")))?;
        let path = match endpoint.query() {
            Some(query) => format!("{}?{query}", endpoint.path()),
            None => endpoint.path().to_owned(),
        };
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: YnQgYnJvd3NlciBwcm9iZQ==\r\nSec-WebSocket-Version: 13\r\nUser-Agent: {}\r\n\r\n",
            &endpoint[url::Position::BeforeHost..url::Position::AfterPort],
            super::version::user_agent()
        );
        stream
            .write_all(request.as_bytes())
            .await
            .map_err(|e| fail(format!("cannot send the handshake: {e}")))?;
        // A refusal is a status line, maybe headers, and a message until the server closes.
        let mut response = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            let read = stream
                .read(&mut buffer)
                .await
                .map_err(|e| fail(format!("handshake failed: {e}")))?;
            response.extend_from_slice(&buffer[..read]);
            let text = String::from_utf8_lossy(&response);
            if read == 0 || text.starts_with("HTTP/1.1 101") && text.contains("\r\n\r\n") {
                break;
            }
            if response.len() > 64 * 1024 {
                break;
            }
        }
        Ok::<_, String>(String::from_utf8_lossy(&response).into_owned())
    };
    let response = tokio::time::timeout(TIMEOUT, exchange)
        .await
        .map_err(|_| fail(format!("no answer within {}s", TIMEOUT.as_secs())))??;
    let status = response.lines().next().unwrap_or_default();
    if status.split_whitespace().nth(1) == Some("101") {
        return Ok(());
    }
    if status.is_empty() {
        return Err(fail(
            "the server closed the connection without an answer".into(),
        ));
    }
    let message = response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.trim())
        .filter(|body| !body.is_empty());
    Err(fail(match message {
        Some(message) => format!("refused the connection ({status}):\n{message}"),
        None => format!("refused the connection ({status})"),
    }))
}
