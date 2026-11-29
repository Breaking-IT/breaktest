use crate::settings::Credentials;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use http::{HeaderMap, HeaderValue, header::WWW_AUTHENTICATE};

fn challenges(headers: &HeaderMap) -> impl Iterator<Item = &str> {
    headers
        .get_all(WWW_AUTHENTICATE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .filter_map(|entry| {
            let (scheme, token) = entry
                .trim()
                .split_once(char::is_whitespace)
                .unwrap_or((entry.trim(), ""));
            scheme.eq_ignore_ascii_case("NTLM").then_some(token.trim())
        })
}

pub(super) fn offered(headers: &HeaderMap) -> bool {
    challenges(headers).next().is_some()
}

pub(super) fn header(token: &[u8]) -> HeaderValue {
    let mut value = HeaderValue::from_str(&format!("NTLM {}", STANDARD.encode(token)))
        .expect("base64 is a header value");
    value.set_sensitive(true);
    value
}

pub(super) fn answer(
    handshake: &ntlmssp::Ntlm,
    headers: &HeaderMap,
    credentials: &Credentials,
) -> Result<Vec<u8>, String> {
    let token = challenges(headers)
        .find(|token| !token.is_empty())
        .ok_or("server omitted the NTLM challenge")?;
    let challenge = STANDARD
        .decode(token)
        .map_err(|_| "invalid base64 in NTLM challenge")?;
    let (domain, user) = credentials
        .username
        .split_once('\\')
        .unwrap_or(("", &credentials.username));
    let (message, _) = handshake
        .authenticate(
            &challenge,
            credentials.domain.as_deref().unwrap_or(domain),
            user,
            &credentials.password,
            "BREAKTEST",
        )
        .map_err(|_| "invalid NTLM server challenge")?;
    Ok(message)
}

use super::{BodyMode, Client, Origin, Prepared};
use crate::lean::{Failure, LeanConn, Reply};
use crate::settings::HttpSettings;

impl Client {
    pub(super) async fn ntlm_handshake(
        &self,
        request: &Prepared,
        origin: &Origin,
        settings: &HttpSettings,
        socket: &mut LeanConn,
        mode: BodyMode,
        credentials: &Credentials,
        mut reply: Reply,
    ) -> Result<(Reply, Vec<u8>), String> {
        let handshake = ntlmssp::Ntlm::new();
        let mut sent = reply.sent;
        let mut received = reply.received;
        let mut head = Vec::new();
        for negotiate in [true, false] {
            if socket.closed {
                return Err("server closed the connection after the NTLM negotiate message".into());
            }
            if self.use_cookies {
                self.store_cookies(origin, request.url.path(), &reply.headers);
            }
            let token = if negotiate {
                handshake.negotiate().to_vec()
            } else {
                answer(&handshake, &reply.headers, credentials)?
            };
            let mut headers = self.headers(request, origin, true, true)?;
            headers.insert(http::header::AUTHORIZATION, header(&token));
            let body = if negotiate {
                headers.remove(http::header::CONNECTION);
                headers.remove(http::header::CONTENT_LENGTH);
                headers.remove(http::header::TRANSFER_ENCODING);
                &[][..]
            } else {
                request.body.as_ref()
            };
            head = Self::http11_head(request, origin, settings, &headers, body.len());
            reply = socket
                .exchange(
                    &self.net.buffers,
                    &head,
                    body,
                    request.method == http::Method::HEAD,
                    mode,
                    self.capture.get(),
                )
                .await
                .map_err(|error| match error {
                    Failure::Stale => "NTLM connection closed during handshake".into(),
                    Failure::Error(message) | Failure::Upload(message) => message,
                })?;
            sent += reply.sent;
            received += reply.received;
            if negotiate && reply.status != 401 {
                return Err(format!(
                    "expected NTLM challenge after negotiation, received HTTP {}",
                    reply.status
                ));
            }
        }
        reply.sent = sent;
        reply.received = received;
        Ok((reply, head))
    }
}
