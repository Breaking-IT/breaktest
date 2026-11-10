# HTTP comparison

`compare.sh` runs `bt` and the raw hyper + rustls load generator from BreakTest's
`extras/http-cpu-bench` against that bench's stub, with the same users, rate and duration,
and prints CPU per request and peak memory for each.

```bash
STUB_BIN=/path/to/http-cpu-bench/target/release benches/http/compare.sh
```

## Measurements (10 November 2026, Apple M4 Pro, macOS)

1000 kept-alive users, 5000 requests/s in total, 15 s, 1 KB responses. CPU and memory are
for the whole process, start-up included.

| Protocol | Tool                     | CPU per request | Peak memory |
|----------|--------------------------|----------------:|------------:|
| HTTP     | bt, lean connection      |           36 µs |        8 MB |
| HTTP     | bt, hyper (first slice)  |           50 µs |       47 MB |
| HTTP     | bench-loadgen            |           42 µs |       48 MB |
| HTTPS    | bt, lean connection      |           42 µs |       18 MB |
| HTTPS    | bt, hyper (first slice)  |           34 µs |       56 MB |
| HTTPS    | bench-loadgen            |           48 µs |       59 MB |
| HTTP/2   | bt (hyper)               |           50 µs |       79 MB |
| HTTP/2   | bench-loadgen            |           46 µs |       59 MB |

With 20 KB gzip responses over HTTPS (`BENCH_PATH=/gz BODY_BYTES=20000`): bt 45 µs and
18 MB, bench-loadgen 49 µs and 59 MB.

### Memory per user

From runs with 1000 and 5000 mostly idle users (one request per 5 s each), the growth per
extra user:

| Protocol | hyper + tokio-rustls | Lean connection |
|----------|---------------------:|----------------:|
| HTTP     |                30 KB |          1.5 KB |
| HTTPS    |                38 KB |           10 KB |
| HTTP/2   |                58 KB |   not built yet |

The lean HTTP/1.1 connection (`crates/bt-engine/src/lean.rs`) keeps no buffers while idle
and reads through buffers borrowed from its worker thread. What remains over HTTPS is
rustls's own per-connection state and buffers; its unbuffered API is the next step there.
HTTP/2 still goes through hyper.

On macOS most of the CPU at this rate is thread wake-ups, and runs differ by 10 to 20
percent, so read the CPU column as "no worse than the raw client". Repeat on Linux with
pinned cores for numbers to quote.
