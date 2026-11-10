# HTTP comparison

`compare.sh` runs `bt` and the raw hyper + rustls load generator from BreakTest's
`extras/http-cpu-bench` against that bench's stub, with the same users, rate and duration,
and prints CPU per request and peak memory for each.

```bash
STUB_BIN=/path/to/http-cpu-bench/target/release benches/http/compare.sh
```

## First measurement (10 November 2026, Apple M4 Pro, macOS)

1000 kept-alive users, 5000 requests/s in total, 15 s, 1 KB responses. CPU and memory are
for the whole process, start-up included.

| Protocol | Tool          | CPU per request | Peak memory |
|----------|---------------|----------------:|------------:|
| HTTP     | bt            |           50 µs |       47 MB |
| HTTP     | bench-loadgen |           54 µs |       48 MB |
| HTTPS    | bt            |           34 µs |       56 MB |
| HTTPS    | bench-loadgen |           45 µs |       59 MB |
| HTTP/2   | bt            |           46 µs |       81 MB |
| HTTP/2   | bench-loadgen |           45 µs |       59 MB |

`bt` here uses hyper and rustls with their default buffers. That is 45 to 80 KB per user,
the baseline the lean-buffer work has to beat. On macOS most of the CPU at this rate is
thread wake-ups, so treat the CPU column as "no worse than the raw client", not as a
precise figure; repeat on Linux with pinned cores for numbers to quote.
