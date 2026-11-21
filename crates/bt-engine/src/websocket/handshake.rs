//! The client HTTP upgrade, including response metadata and rejected response bodies.

use super::{HandshakeIo, MIB, timeout};
use crate::http::{Client, Wire, fields};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use bytes::{Bytes, BytesMut};
use http::{HeaderMap, HeaderName, StatusCode, header, request::Builder};
use http_body_util::{BodyExt, Empty};
use hyper::body::Incoming;
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use sha1::{Digest as _, Sha1};
use std::io;
use tokio::time::{Instant, timeout_at};
use url::Url;
use yawc::{Role, WebSocket, WebSocketError};

const REJECTION_BODY_LIMIT: usize = 64 * 1024;

pub(crate) struct Handshake {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Option<Bytes>,
    pub wire: Option<Wire>,
}

impl Handshake {
    pub fn new(capture: bool) -> Self {
        Self {
            status: 0,
            headers: HeaderMap::new(),
            body: None,
            wire: capture.then(|| Wire {
                protocol: "WebSocket",
                request: String::new(),
                response: String::new(),
            }),
        }
    }

    pub(super) async fn open(
        &mut self,
        client: &Client,
        url: &Url,
        stream: Box<dyn HandshakeIo>,
        builder: Builder,
        compression: bool,
        deadline: Instant,
    ) -> io::Result<WebSocket<TokioIo<Upgraded>>> {
        let mut nonce = [0; 16];
        ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut nonce)
            .map_err(|_| io::Error::other("could not generate WebSocket handshake key"))?;
        let key = STANDARD.encode(nonce);
        let target = &url[url::Position::BeforePath..];
        let host = &url[url::Position::BeforeHost..url::Position::AfterPort];
        let mut builder = builder
            .method("GET")
            .uri(target)
            .header(header::HOST, host)
            .header(header::UPGRADE, "websocket")
            .header(header::CONNECTION, "upgrade")
            .header(header::SEC_WEBSOCKET_KEY, &key)
            .header(header::SEC_WEBSOCKET_VERSION, "13");
        let mut options = yawc::Options::default()
            .with_utf8()
            .with_limits(MIB, 2 * MIB)
            .with_no_delay();
        if compression {
            options = options.with_low_latency_compression();
            builder = builder.header(header::SEC_WEBSOCKET_EXTENSIONS, "permessage-deflate");
        }
        let request = builder
            .body(Empty::<Bytes>::new())
            .map_err(io::Error::other)?;
        if let Some(wire) = &mut self.wire {
            wire.request = format!("GET {target} HTTP/1.1\n{}", fields(&[], request.headers()));
        }

        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(io::Error::other)?;
        let exchange = async {
            let mut response = timeout_at(deadline, sender.send_request(request))
                .await
                .map_err(timeout)?
                .map_err(io::Error::other)?;
            let status = response.status();
            self.status = status.as_u16();
            self.headers = std::mem::take(response.headers_mut());
            client.store_websocket_cookies(url, &self.headers);
            if let Some(wire) = &mut self.wire {
                wire.response = format!("HTTP/1.1 {status}\n{}", fields(&[], &self.headers));
            }
            if status != StatusCode::SWITCHING_PROTOCOLS {
                self.body = rejection_body(response.into_body(), deadline).await;
                let error = if status.is_redirection() {
                    WebSocketError::Redirected {
                        status_code: self.status,
                        location: self
                            .headers
                            .get(header::LOCATION)
                            .and_then(|value| value.to_str().ok())
                            .unwrap_or("")
                            .into(),
                    }
                } else {
                    WebSocketError::InvalidStatusCode(self.status)
                };
                return Err(io::Error::other(error));
            }
            validate_upgrade(&self.headers, &key)?;
            let stream = timeout_at(deadline, hyper::upgrade::on(&mut response))
                .await
                .map_err(timeout)?
                .map_err(io::Error::other)?;
            let extensions = self
                .headers
                .get(header::SEC_WEBSOCKET_EXTENSIONS)
                .and_then(|value| value.to_str().ok());
            WebSocket::from_stream_with_extensions(
                TokioIo::new(stream),
                Role::Client,
                extensions,
                options,
            )
            .map_err(io::Error::other)
        };
        // Drive HTTP only until the upgrade or the bounded read of a rejected body finishes.
        tokio::pin!(exchange);
        tokio::select! {
            result = &mut exchange => result,
            _ = conn.with_upgrades() => exchange.await,
        }
    }
}

fn validate_upgrade(headers: &HeaderMap, key: &str) -> io::Result<()> {
    if !has_token(headers, header::UPGRADE, "websocket") {
        return Err(io::Error::other(WebSocketError::InvalidUpgradeHeader));
    }
    if !has_token(headers, header::CONNECTION, "upgrade") {
        return Err(io::Error::other(WebSocketError::InvalidConnectionHeader));
    }
    let mut accept = Sha1::new();
    accept.update(key);
    accept.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    let expected = STANDARD.encode(accept.finalize());
    if !headers
        .get(header::SEC_WEBSOCKET_ACCEPT)
        .is_some_and(|value| value.as_bytes() == expected.as_bytes())
    {
        return Err(io::Error::other(WebSocketError::InvalidUpgradeHeader));
    }
    Ok(())
}

fn has_token(headers: &HeaderMap, name: HeaderName, token: &str) -> bool {
    headers
        .get_all(name)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|value| value.trim().eq_ignore_ascii_case(token))
}

async fn rejection_body(mut body: Incoming, deadline: Instant) -> Option<Bytes> {
    let mut kept = BytesMut::new();
    // Keep the HTTP rejection and whatever body arrived if the peer stalls or closes early.
    let _ = timeout_at(deadline, async {
        while kept.len() < REJECTION_BODY_LIMIT
            && let Some(Ok(frame)) = body.frame().await
        {
            if let Ok(data) = frame.into_data() {
                let count = data.len().min(REJECTION_BODY_LIMIT - kept.len());
                kept.extend_from_slice(&data[..count]);
            }
        }
    })
    .await;
    (!kept.is_empty()).then(|| kept.freeze())
}
