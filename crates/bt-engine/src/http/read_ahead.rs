//! Read a burst of encrypted HTTP/2 input from TCP in one call. rustls may
//! consume it in smaller pieces. Return scratch storage as soon as it is drained.
use super::*;
use std::io::{IoSlice, Result};
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::ReadBuf;

thread_local! { static BUFFERS: Buffers = Buffers::default(); }

pub(super) struct ReadAhead {
    pub(super) tcp: TcpStream,
    pub(super) enabled: bool,
    data: Option<Vec<u8>>,
    start: usize,
    end: usize,
}

impl ReadAhead {
    pub(super) fn new(tcp: TcpStream) -> Self {
        Self {
            tcp,
            enabled: false,
            data: None,
            start: 0,
            end: 0,
        }
    }
}

impl AsyncRead for ReadAhead {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        out: &mut ReadBuf<'_>,
    ) -> Poll<Result<()>> {
        let this = &mut *self;
        if !this.enabled || out.remaining() == 0 {
            return Pin::new(&mut this.tcp).poll_read(cx, out);
        }
        let mut data = this
            .data
            .take()
            .unwrap_or_else(|| BUFFERS.with(Buffers::take));
        if this.start == this.end {
            let mut input = ReadBuf::new(&mut data);
            let result = Pin::new(&mut this.tcp).poll_read(cx, &mut input);
            match result {
                Poll::Ready(Ok(())) => {
                    this.start = 0;
                    this.end = input.filled().len();
                }
                other => {
                    BUFFERS.with(|b| b.put(data));
                    return other;
                }
            }
        }
        let n = out.remaining().min(this.end - this.start);
        out.put_slice(&data[this.start..this.start + n]);
        this.start += n;
        if this.start == this.end {
            BUFFERS.with(|b| b.put(data));
        } else {
            this.data = Some(data);
        }
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for ReadAhead {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<Result<usize>> {
        Pin::new(&mut self.tcp).poll_write(cx, data)
    }
    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[IoSlice<'_>],
    ) -> Poll<Result<usize>> {
        Pin::new(&mut self.tcp).poll_write_vectored(cx, data)
    }
    fn is_write_vectored(&self) -> bool {
        self.tcp.is_write_vectored()
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<()>> {
        Pin::new(&mut self.tcp).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<()>> {
        Pin::new(&mut self.tcp).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn small_reads_preserve_all_bytes_through_eof() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (mut peer, _) = listener.accept().await.unwrap();
        let mut reader = ReadAhead::new(client);
        // Handshake-sized reads pass directly through until ALPN selects HTTP/2.
        peer.write_all(b"hello").await.unwrap();
        let mut handshake = [0; 5];
        reader.read_exact(&mut handshake).await.unwrap();
        assert_eq!(&handshake, b"hello");
        assert!(reader.data.is_none());

        reader.enabled = true;
        let payload = (0..150_000).map(|i| (i % 251) as u8).collect::<Vec<_>>();
        let expected = payload.clone();
        let writer = tokio::spawn(async move {
            peer.write_all(&payload).await.unwrap();
            peer.shutdown().await.unwrap();
        });
        let mut received = Vec::new();
        let mut chunk = [0; 97];
        loop {
            let count = reader.read(&mut chunk).await.unwrap();
            if count == 0 {
                break;
            }
            received.extend_from_slice(&chunk[..count]);
        }
        writer.await.unwrap();
        assert_eq!(received, expected);
        assert!(reader.data.is_none());
    }
}
