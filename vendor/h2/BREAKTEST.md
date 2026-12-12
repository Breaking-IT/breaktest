# BreakTest HTTP/2 buffer patch

This directory contains the h2 0.4.20 library from crates.io under its original MIT license. Its upstream crate checksum is `7d29020232d6aa3fb1daca64c1127cf662cf97f254ae16c18c05b8ab635fc118`.

BreakTest adds `client::Builder::initial_write_buffer_size` in `src/client.rs` and passes the initial allocation through `src/codec/mod.rs` to `src/codec/framed_write.rs`. The HTTP load generator opts into a 2 KiB starting allocation for each connection. The buffer can grow on demand. Existing callers use the upstream 16 KiB starting allocation. Frame sizes and flow-control windows follow the usual protocol negotiation.

The receive queue stores request headers, response headers, and trailers in boxes in `src/proto/peer.rs` and `src/proto/streams/recv.rs`. DATA events stay inline. This keeps the large HTTP message types out of each connection’s reusable queue slots.

When a client parks with no active streams, it drops an empty frame-reader buffer. Buffered partial frames and the decoder's continuation state survive until more input arrives. This avoids holding burst-sized allocations across idle periods.

When updating h2, compare the patched files against the new upstream version. Run the engine’s HTTP/2 coalescing, large-transfer, continuation-frame, and receive-queue tests. Check whether upstream handles both buffer optimizations before removing the workspace patch.

The client creates the response and body references under the stream locks already held by request insertion and successful response polling. Each handle must increment both the stream and connection reference counts. The response future retains its own handle after completion so callers can still read the stream ID and take push promises. The pending-open check uses the insertion lock too.

The connection reuses its pre-shutdown reference check and skips frame reclamation when the codec has no DATA frame. The pre-flush stream count is only a hint for releasing an idle read buffer. Shutdown still checks the current count. Waker updates use Waker::clone_from to reuse equivalent registrations.

Only incoming headers need decoded size accounting. HPACK advances past consumed bytes without creating a temporary split and shifts long encoded strings with a slice copy. Keep the continuation, fragmented PING, large upload, push and late response-handle tests when refreshing the patch.
