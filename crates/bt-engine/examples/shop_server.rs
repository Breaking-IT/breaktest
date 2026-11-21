//! A tiny shop API to try plans against.
//!
//!     cargo run -p bt-engine --example shop_server            (listens on 127.0.0.1:8080)
//!
//! The end-to-end tests start the same server on a free port.

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use std::convert::Infallible;
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};

static ORDERS: AtomicU64 = AtomicU64::new(1000);

fn md5_hex(text: &str) -> String {
    use md5::Digest;
    md5::Md5::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A value from a `Digest` Authorization header, for example `nonce`.
fn digest_field<'a>(header: &'a str, name: &str) -> &'a str {
    header
        .split(',')
        .map(str::trim)
        .find_map(|part| {
            part.strip_prefix("Digest ")
                .unwrap_or(part)
                .trim()
                .strip_prefix(name)
                .and_then(|rest| rest.strip_prefix('='))
        })
        .map(|v| v.trim_matches('"'))
        .unwrap_or("")
}

fn json(status: StatusCode, body: String) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(body)))
        .unwrap()
}

async fn handle(request: Request<Incoming>) -> Result<Response<Full<Bytes>>, Infallible> {
    let path = request.uri().path().to_owned();
    let query = request.uri().query().unwrap_or("").to_owned();
    let cookie = request
        .headers()
        .get("cookie")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let content_type = request
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let authorization = request
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let if_none_match = request
        .headers()
        .get("if-none-match")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let all_headers: serde_json::Map<String, serde_json::Value> = request
        .headers()
        .iter()
        .map(|(k, v)| {
            (
                k.to_string(),
                serde_json::Value::String(v.to_str().unwrap_or("").to_owned()),
            )
        })
        .collect();
    let method = request.method().clone();
    let body = request
        .into_body()
        .collect()
        .await
        .map(|b| b.to_bytes())
        .unwrap_or_default();
    Ok(match (method.as_str(), path.as_str()) {
        ("GET", "/api/home") => json(StatusCode::OK, r#"{"title":"Shop","ok":true}"#.into()),
        ("GET", "/api/categories") => json(StatusCode::OK, r#"{"categories":[{"slug": "shoes"},{"slug": "hats"},{"slug": "coats"}]}"#.into()),
        ("GET", "/api/products") => json(StatusCode::OK, format!(r#"{{"query":"{query}","products":[{{"id":1,"name":"Boot"}},{{"id":2,"name":"Cap"}}]}}"#)),
        // Says back what arrived, for upload and encoding tests: the content type, the body as
        // hex, and for a multipart body its parts.
        ("POST", "/echo") => {
            let boundary = content_type.split("boundary=").nth(1).unwrap_or("").to_owned();
            let mut parts = Vec::new();
            if !boundary.is_empty() {
                let marker = format!("--{boundary}");
                let text = String::from_utf8_lossy(&body);
                for part in text.split(&marker).skip(1) {
                    let Some((head, content)) = part.split_once("\r\n\r\n") else { continue };
                    let name = head.split("name=\"").nth(1).and_then(|n| n.split('"').next()).unwrap_or("");
                    let filename = head.split("filename=\"").nth(1).and_then(|n| n.split('"').next());
                    let part_type = head.lines().find_map(|l| l.strip_prefix("Content-Type: ")).unwrap_or("");
                    parts.push(serde_json::json!({ "name": name, "filename": filename, "contentType": part_type, "size": content.trim_end_matches("\r\n").len(), "headers": head.trim().lines().count() }));
                }
            }
            let hex: String = body.iter().take(64).map(|b| format!("{b:02x}")).collect();
            json(StatusCode::OK, serde_json::json!({ "contentType": content_type, "hex": hex, "length": body.len(), "parts": parts }).to_string())
        }
        // What the client sent, for tests of connection settings.
        ("GET", "/headers") => json(StatusCode::OK, serde_json::Value::Object(all_headers).to_string()),
        ("GET", "/auth/basic") => {
            // anna / secret
            if authorization == "Basic YW5uYTpzZWNyZXQ=" {
                json(StatusCode::OK, r#"{"user":"anna"}"#.into())
            } else {
                Response::builder().status(StatusCode::UNAUTHORIZED).header("www-authenticate", "Basic realm=\"shop\"").body(Full::new(Bytes::new())).unwrap()
            }
        }
        ("GET", "/auth/digest") => {
            let expected = {
                let ha1 = md5_hex("anna:shop:secret");
                let ha2 = md5_hex(&format!("GET:{}", digest_field(&authorization, "uri")));
                md5_hex(&format!("{ha1}:{}:{}:{}:auth:{ha2}", digest_field(&authorization, "nonce"), digest_field(&authorization, "nc"), digest_field(&authorization, "cnonce")))
            };
            if authorization.starts_with("Digest ") && digest_field(&authorization, "nonce") == "f00dbabe" && digest_field(&authorization, "response") == expected {
                json(StatusCode::OK, r#"{"user":"anna"}"#.into())
            } else {
                Response::builder().status(StatusCode::UNAUTHORIZED).header("www-authenticate", "Digest realm=\"shop\", qop=\"auth\", nonce=\"f00dbabe\", opaque=\"0p\"").body(Full::new(Bytes::new())).unwrap()
            }
        }
        // Changes never: a request that sends the tag back gets 304.
        ("GET", "/conditional/tag") => {
            if if_none_match == "\"v1\"" {
                Response::builder().status(StatusCode::NOT_MODIFIED).header("etag", "\"v1\"").body(Full::new(Bytes::new())).unwrap()
            } else {
                Response::builder().header("etag", "\"v1\"").header("content-type", "application/json").body(Full::new(Bytes::from_static(b"{\"logo\":true}"))).unwrap()
            }
        }
        // Says it may be reused for a minute; every request still reaches the server.
        ("GET", "/conditional/fresh") => {
            Response::builder().header("cache-control", "max-age=60").header("content-type", "application/json").body(Full::new(Bytes::from_static(b"{\"style\":true}"))).unwrap()
        }
        ("POST", "/api/checkout") => {
            let valid = serde_json::from_slice::<serde_json::Value>(&body).is_ok_and(|v| v.get("email").is_some());
            if !valid {
                json(StatusCode::BAD_REQUEST, r#"{"error":"email is required"}"#.into())
            } else {
                let id = ORDERS.fetch_add(1, Ordering::Relaxed);
                let mut response = json(StatusCode::CREATED, format!(r#"{{"id":{id}}}"#));
                response.headers_mut().insert("set-cookie", format!("session=s{id}; Path=/").parse().unwrap());
                response
            }
        }
        ("GET", p) if p.starts_with("/api/orders/") => {
            // Only the buyer, recognised by the session cookie, may see the order.
            if cookie.contains(&format!("session=s{}", &p["/api/orders/".len()..])) {
                json(StatusCode::OK, r#"{"status":"paid"}"#.into())
            } else {
                json(StatusCode::UNAUTHORIZED, r#"{"error":"not your order"}"#.into())
            }
        }
        ("GET", "/redirect") => Response::builder().status(StatusCode::FOUND).header("location", "/api/home").body(Full::new(Bytes::new())).unwrap(),
        ("GET", "/native-extract") => Response::builder().header("location", "/callback?state=abc123&next=done").header("content-type", "text/html").body(Full::new(Bytes::from_static(br#"<input type="hidden" name="state" value="html&amp;value"><ul><li class="ticket">AB00123</li><li class="ticket">CD00999</li></ul>"#))).unwrap(),
        ("GET", "/brotli") => {
            let mut compressed=Vec::new();{let mut writer=brotli::CompressorWriter::new(&mut compressed,4096,3,22);writer.write_all(br#"{"token":"brotli-decoded"}"#).unwrap();}
            Response::builder().header("content-encoding","br").header("content-type","application/json").body(Full::new(Bytes::from(compressed))).unwrap()
        }
        ("GET", "/gzip") => {
            let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            encoder.write_all(br#"{"compressed":true,"token":"abc123"}"#).unwrap();
            Response::builder().header("content-encoding", "gzip").header("content-type", "application/json").body(Full::new(Bytes::from(encoder.finish().unwrap()))).unwrap()
        }
        ("GET", "/slow") => {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            json(StatusCode::OK, r#"{"slow":true}"#.into())
        }
        _ => json(StatusCode::NOT_FOUND, r#"{"error":"not found"}"#.into()),
    })
}

pub async fn serve(listener: tokio::net::TcpListener) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            continue;
        };
        tokio::spawn(async move {
            let _ = hyper::server::conn::http1::Builder::new()
                .serve_connection(TokioIo::new(stream), service_fn(handle))
                .await;
        });
    }
}

#[allow(dead_code)]
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:8080")
        .await
        .expect("port 8080 is in use");
    println!("shop server on http://127.0.0.1:8080");
    serve(listener).await;
}
