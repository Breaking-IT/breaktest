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

### With a script before every request

`PROJECT=benches/http/keepalive-script` runs the IBAN generator before every request and
sends the result as a header (the default project, `keepalive/`, sends the bare GET). The
measurements in this file were taken with the former YAML plans, the IBAN generator in a
`before` hook; rerun before comparing new numbers with them. 1000 users, 5000 requests/s:

| Protocol | CPU per request, no script | With script | Peak memory, no script | With script |
|----------|---------------------------:|------------:|-----------------------:|------------:|
| HTTP     |                      35 µs |       43 µs |                   9 MB |       73 MB |
| HTTPS    |                      32 µs |       47 µs |                  20 MB |       81 MB |

The extra memory is fixed, not per user: one V8 engine per worker thread, about 4.5 MB
each on this 14-core machine. With 5000 users the same plan peaks at 66 MB. `--workers`
lowers it for small runs.

### Start-up: launch to first byte on the wire

`bt run` prints this at the end of every run ("Start-up: first byte sent ... after launch").
It is measured from the first line of `main` to the first byte the process sends (the
request, or the TLS hello before it). One user, warm file cache, median of three:

| Plan                       | HTTP   | HTTPS  | HTTP/2 |
|----------------------------|-------:|-------:|-------:|
| No scripts                 | 1.7 ms | 2.0 ms | 1.8 ms |
| IBAN script before request | 5.1 ms | 4.7 ms | 4.0 ms |

Reading and checking the plan takes about 0.2 to 0.3 ms; starting V8 and compiling the
script about 2 ms, done twice at the moment (once to check the scripts, once on the worker).
Loading the 61 MB binary before `main` adds about 1.5 ms more, measured separately as the
difference between launching `bt --version` and `/usr/bin/true`. The very first run after
a build is slower (12 to 34 ms) because the binary is not in the file cache yet.

### Writing to BreakTest DB

1000 users, about 4800 requests/s over HTTPS for 15 s, with and without `--db-url` (a local
store):

|                 | CPU, whole run | Peak memory | Sent to the store            |
|-----------------|---------------:|------------:|------------------------------|
| No writer       |          2.6 s |       20 MB | –                            |
| BreakTest DB    |          2.3 s |       28 MB | 72,394 rows, 16 batches, 0.2 MB |

The CPU difference is within the run-to-run spread. Start-up with the writer is about 30 ms
instead of 4 ms: creating the run in the store and registering with it take two round trips.

### HTTP/3

Against `cargo run --release -p bt-engine --example h3_server` (single-threaded, 1 KB
responses), with HTTP version 3 (`--param VERSION=3`):

| Users | Rate         | CPU per request | Peak memory |
|------:|-------------:|----------------:|------------:|
|  1000 | 4800 /s      |           66 µs |      100 MB |
|  1000 |  250 /s      |          257 µs |       77 MB |
|  5000 | 1250 /s      |          294 µs |      352 MB |

Growth per extra, mostly idle user: about 69 KB. HTTP/3 goes through `quinn` and `h3` with
their defaults; nothing here is tuned yet. At low rates the CPU per request is dominated by
the handshakes and by QUIC's own timers and acknowledgements, not by the requests.
