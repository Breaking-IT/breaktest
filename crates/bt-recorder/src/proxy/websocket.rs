//! Forward the original upgrade and wire bytes. Passive decoders assemble the two
//! directions independently; their automatic control replies go to a sink.
use super::*;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use yawc::{Role, WebSocket, frame::OpCode};

pub(super) async fn upgrade(
    shared: Arc<Shared>,
    mut req: Request<Incoming>,
    secure: bool,
    host: &str,
    port: u16,
    pending: Option<&activity::Pending<'_>>,
    transaction: Option<(u32, String)>,
) -> Result<Response<ProxyBody>, String> {
    if let Some(pending) = pending {
        pending.request_body(&Bytes::new());
    }
    let started = Instant::now();
    let wall = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let path = req.uri().path_and_query().map_or("/", |p| p.as_str());
    let authority = req
        .uri()
        .authority()
        .map(|a| a.as_str())
        .or_else(|| req.headers().get("host")?.to_str().ok())
        .ok_or("missing WebSocket authority")?;
    let url = format!("{}://{authority}{path}", if secure { "wss" } else { "ws" });
    let mut out = Request::get(path)
        .body(Full::new(Bytes::new()))
        .map_err(|e| e.to_string())?;
    *out.headers_mut() = req.headers().clone();
    out.headers_mut().remove("proxy-authorization");
    out.headers_mut().remove("proxy-connection");
    let tcp = TcpStream::connect((host.trim_matches(['[', ']']), port))
        .await
        .map_err(|e| e.to_string())?;
    let mut upstream = if secure {
        let mut config = (*shared.client).clone();
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        let name =
            rustls::pki_types::ServerName::try_from(host.trim_matches(['[', ']']).to_owned())
                .map_err(|e| e.to_string())?;
        let tls = tokio_rustls::TlsConnector::from(Arc::new(config))
            .connect(name, tcp)
            .await
            .map_err(|e| e.to_string())?;
        handshake(tls, out).await?
    } else {
        handshake(tcp, out).await?
    };
    if let Some(pending) = pending {
        pending.response_headers(upstream.headers());
    }
    let status = upstream.status();
    let mut response = Response::builder().status(status);
    *response.headers_mut().unwrap() = upstream.headers().clone();
    if status != StatusCode::SWITCHING_PROTOCOLS {
        let body = upstream
            .into_body()
            .collect()
            .await
            .map_err(|e| e.to_string())?
            .to_bytes();
        if let Some(pending) = pending {
            pending.response_body(&body);
        }
        return response.body(full(body)).map_err(|e| e.to_string());
    }
    if let Some(pending) = pending {
        pending.response_body(&Bytes::new());
    }
    let ext = upstream
        .headers()
        .get("sec-websocket-extensions")
        .and_then(|s| s.to_str().ok())
        .map(str::to_owned);
    let index = if recorded(&shared.options, host) {
        let mut entry = json!({
            "startedDateTime":iso_time(wall),"time":started.elapsed().as_secs_f64()*1000.0,"_resourceType":"websocket","_webSocketMessages":[],
            "request":{"url":url,"method":"GET","httpVersion":"HTTP/1.1","headers":header_list(req.headers()),"bodySize":0},
            "response":{"status":101,"statusText":"Switching Protocols","httpVersion":"HTTP/1.1","headers":header_list(upstream.headers()),"content":{"size":0}},
        });
        if let Some((id, name)) = transaction {
            entry["_breaktest"] = json!({"transactionId":id.to_string(),"transactionName":name});
        }
        let mut entries = shared.entries.lock().unwrap();
        let i = entries.len();
        entries.push(RecordedEntry { started, entry });
        Some(i)
    } else {
        None
    };
    let client = hyper::upgrade::on(&mut req);
    let server = hyper::upgrade::on(&mut upstream);
    tokio::spawn(async move {
        let Ok((client, server)) = tokio::try_join!(client, server) else {
            return;
        };
        let (mut client, mut server) = (TokioIo::new(client), TokioIo::new(server));
        let Some(index) = index else {
            let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
            return;
        };
        let trail = Trail {
            shared,
            index,
            remaining: std::sync::atomic::AtomicUsize::new(8 * 1024 * 1024),
            started,
            wall,
        };
        let (cr, cw) = tokio::io::split(client);
        let (sr, sw) = tokio::io::split(server);
        let _ = tokio::try_join!(
            direction(cr, sw, &trail, true, ext.as_deref()),
            direction(sr, cw, &trail, false, ext.as_deref())
        );
    });
    response.body(full(Bytes::new())).map_err(|e| e.to_string())
}
async fn handshake<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    io: S,
    req: Request<Body>,
) -> Result<Response<Incoming>, String> {
    let (mut tx, conn) = hyper::client::conn::http1::handshake(TokioIo::new(io))
        .await
        .map_err(|e| e.to_string())?;
    tokio::spawn(conn.with_upgrades());
    tx.send_request(req).await.map_err(|e| e.to_string())
}
struct Trail {
    shared: Arc<Shared>,
    index: usize,
    remaining: std::sync::atomic::AtomicUsize,
    started: Instant,
    wall: u128,
}
impl Trail {
    fn mark_incomplete(&self) {
        self.shared.entries.lock().unwrap()[self.index].entry["_webSocketMessagesTruncated"] =
            json!(true);
    }
    fn append(&self, sent: bool, frame: yawc::Frame) {
        let data = frame.payload();
        let mut entries = self.shared.entries.lock().unwrap();
        let entry = &mut entries[self.index].entry;
        if entry["_webSocketMessagesTruncated"] == true {
            return;
        }
        let messages = entry["_webSocketMessages"].as_array_mut().unwrap();
        if messages.len() >= 4096
            || self
                .remaining
                .fetch_update(
                    std::sync::atomic::Ordering::Relaxed,
                    std::sync::atomic::Ordering::Relaxed,
                    |n| n.checked_sub(data.len()),
                )
                .is_err()
        {
            entry["_webSocketMessagesTruncated"] = json!(true);
            return;
        }
        let text = frame.opcode() == OpCode::Text;
        let mut message = json!({"type":if sent{"send"}else{"receive"},"opcode":u8::from(frame.opcode()),
            "time":self.wall as f64/1000.0+self.started.elapsed().as_secs_f64(),
            "data":if text{String::from_utf8_lossy(data).into_owned()}else{base64(data)}});
        if !text {
            message["_encoding"] = json!("base64");
        }
        if let Some((id, name)) = self.shared.transaction.lock().unwrap().as_ref() {
            message["_breaktest"] = json!({"transactionId":id.to_string(),"transactionName":name});
        }
        messages.push(message);
    }
}
async fn direction<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    mut src: R,
    mut dst: W,
    trail: &Trail,
    sent: bool,
    ext: Option<&str>,
) -> std::io::Result<()> {
    let (tap, input) = tokio::io::duplex(32 * 1024);
    let decode = async {
        let options = yawc::Options::default()
            .with_limits(8 * 1024 * 1024, 9 * 1024 * 1024)
            .with_low_latency_compression();
        let io = tokio::io::join(input, tokio::io::sink());
        let role = if sent { Role::Server } else { Role::Client };
        let Ok(mut ws) = WebSocket::from_stream_with_extensions(io, role, ext, options) else {
            trail.mark_incomplete();
            return;
        };
        while let Ok(frame) = ws.next_frame().await {
            let close = frame.opcode() == OpCode::Close;
            trail.append(sent, frame);
            if close {
                return;
            }
        }
        // A clean close returned above. A decoder error can leave a partial message.
        trail.mark_incomplete();
    };
    let forward = async {
        let mut tap = tap;
        let mut observe = true;
        let mut buf = vec![0; 16 * 1024];
        loop {
            let n = src.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            dst.write_all(&buf[..n]).await?;
            if observe && tap.write_all(&buf[..n]).await.is_err() {
                observe = false;
                trail.mark_incomplete();
            }
        }
        Ok::<(), std::io::Error>(())
    };
    let (result, ()) = tokio::join!(forward, decode);
    result?;
    // EOF lets the peer stop the recording. Publish it only after the decoder
    // has appended the final frames from this direction to the HAR.
    dst.shutdown().await
}
