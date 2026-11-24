# BreakTest HTTP/2 buffer patch

This directory contains the h2 0.4.20 library from crates.io under its original MIT license. Its upstream crate checksum is `7d29020232d6aa3fb1daca64c1127cf662cf97f254ae16c18c05b8ab635fc118`.

BreakTest adds `client::Builder::initial_write_buffer_size` in `src/client.rs` and passes the initial allocation through `src/codec/mod.rs` to `src/codec/framed_write.rs`. The HTTP load generator opts into a 2 KiB starting allocation for each connection. The buffer can grow on demand. Existing callers use the upstream 16 KiB starting allocation. Frame sizes and flow-control windows follow the usual protocol negotiation.

When updating h2, compare those three files against the new upstream version and run the engine's HTTP/2 coalescing, large-upload, download and continuation-frame tests. A compatible upstream builder option would allow removal of the workspace Cargo patch.
