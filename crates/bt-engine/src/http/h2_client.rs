//! A multiplexed HTTP/2 sender. Each request opens its own stream on the caller's task.
use super::*;
use std::cell::Cell;

#[derive(Clone)]
pub(super) struct H2Client {
    sender: h2::client::SendRequest<Bytes>,
    closed: Rc<Cell<bool>>,
}

impl H2Client {
    pub(super) async fn handshake(
        io: impl AsyncRead + AsyncWrite + Unpin + 'static,
    ) -> Result<Self, String> {
        // Keep Hyper's protocol settings while starting the growable local write buffer small.
        let (sender, connection) = h2::client::Builder::new()
            .initial_write_buffer_size(2048)
            .enable_push(false)
            .initial_max_send_streams(100)
            .initial_window_size(2 * 1024 * 1024)
            .initial_connection_window_size(5 * 1024 * 1024)
            .max_header_list_size(16 * 1024)
            .max_send_buffer_size(1024 * 1024)
            .max_local_error_reset_streams(Some(1024))
            .handshake(io)
            .await
            .map_err(|e| e.to_string())?;
        let closed = Rc::new(Cell::new(false));
        let finished = closed.clone();
        tokio::task::spawn_local(async move {
            let _ = connection.await;
            finished.set(true);
        });
        Ok(Self { sender, closed })
    }

    pub(super) fn is_closed(&self) -> bool {
        self.closed.get()
    }

    pub(super) async fn send(
        &mut self,
        request: Request<Bytes>,
    ) -> Result<http::Response<h2::RecvStream>, String> {
        let (parts, body) = request.into_parts();
        let request = Request::from_parts(parts, ());
        let connect = request.method() == Method::CONNECT;
        if connect && (!body.is_empty() || nonzero_length(request.headers())) {
            return Err("HTTP/2 CONNECT with a request body is unsupported".into());
        }
        std::future::poll_fn(|cx| self.sender.poll_ready(cx))
            .await
            .map_err(|e| {
                self.closed.set(true);
                e.to_string()
            })?;
        let (response, mut stream) = self
            .sender
            .send_request(request, body.is_empty() && !connect)
            .map_err(|e| e.to_string())?;
        if !body.is_empty() {
            // The complete upload already exists in Prepared. h2 queues a reference to
            // those bytes and applies the peer's flow control as it writes DATA frames.
            stream.send_data(body, true).map_err(|e| e.to_string())?;
        }
        let response = response.await.map_err(|e| e.to_string())?;
        if connect
            && response.status() == http::StatusCode::OK
            && nonzero_length(response.headers())
        {
            return Err("HTTP/2 CONNECT response with a non-zero length is unsupported".into());
        }
        Ok(response)
    }
}

fn nonzero_length(headers: &HeaderMap) -> bool {
    headers
        .get(http::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
        .is_some_and(|n| n != 0)
}
