# Quick HTTP decompression CPU benchmark

Run from the repository root. The last argument selects `gzip`, `br`, `zstd`, or `all`. After the first release build, the full suite takes about 11 seconds on an M4 Pro.

```sh
cargo run --release --locked --manifest-path benches/mixed-https/decode-probe/Cargo.toml --bin codecs -- all
```

Run the compatibility checks separately:

```sh
cargo test --release --locked --manifest-path benches/mixed-https/decode-probe/Cargo.toml --bin codecs
```

The CSV on stdout reports encoded size, decoded size, median process CPU microseconds per body, and percentage change from the previous engine. A negative change means less CPU. For individual batch samples, build once and run the binary with `all --raw`; it writes those samples to stderr.

## What it measures

The `previous-engine` row preserves the original decoders. The `engine` row calls the [production decoder](../../../crates/bt-engine/src/http/content_encoding.rs) directly. Each method starts with a complete wire body and returns a fresh owned output. Checks compare every candidate's output byte-for-byte against the original before timing. A calibrated batch targets 30 ms of process CPU. Each method runs in every position in forward and reverse order (two batches per position). Compression, fixture construction, equality checks, HTTP headers, sockets and TLS are outside the timed region.

| Codec | Experiments |
|---|---|
| gzip | Decode directly from the compressed slice with native zlib. Add a decoded-size reservation using the gzip trailer, capped at 64 KiB. Separately, try a reusable libdeflate decoder for a single member up to 256 KiB. It checks consumed and written lengths and falls back to the engine on other inputs. |
| br | Increase the v8 decoder input buffer from 4 to 32 KiB. Separately, compare Brotli 9.1.1 and 8.0.4 with the same 4 KiB buffer. |
| zstd | Use the compressed slice directly, then reuse the streaming context. The engine uses a reusable bulk decoder for eligible single frames. Its fresh output allocation is capped at 256 KiB. If a frame omits its decoded size, the probe tries the larger of 128 KiB and the wire length, within that cap. Larger output, multiple frames, large windows and errors use streaming decoding. |

The four fixtures are a 1 KiB prefix of the benchmark page, the complete 64 KiB mixed HTTPS benchmark page, 64 KiB of repetitive text, and 256 KiB of deterministic high-entropy bytes. All codecs see identical decoded bytes. The 64 KiB gzip case uses the archived 28,057-byte wire body verbatim. Other inputs are prepared before timing using gzip's default compression, Brotli quality 5, or streaming zstd level 3. The latter omits frame content size. The repeated runs use warm inputs; output allocation and destruction are timed. Speculative output reservations and retained decoder contexts can trade memory for CPU.

The compatibility tests cover empty bodies, truncated data, successful reuse after errors, concatenated gzip members and zstd frames, gzip trailer damage, zstd checksums and declared sizes, and the engine's 16 MiB decoded limit. The larger BreakTest engine suite separately exercises header dispatch, stacked encodings, aliases and deflate.

[Measured CPU results](RESULTS.md)
