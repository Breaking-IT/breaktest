# SSE event delivery benchmark

A release BreakTest client connects to a local HTTP/1.1 feed, consumes 64 events per connection and checks the size and ID of each one. Both incoming-event metrics and explicit receive samplers are enabled. A separate Python process runs the peer on loopback. It sends a finite burst as fast as the connection permits.

## Reproduce

On macOS or Linux with Python 3.9 or newer, run these commands from the repository root.

```sh
cargo build --release -p bt-cli
python3 benches/sse/run.py target/release/bt
```

## Results

Apple M4 Pro, 14 cores, 48 GiB RAM, macOS, Python 3.14.7, four BreakTest worker threads. Each row gives the median of three fresh client processes. All 3,244,032 matched events passed validation.

| VUs | Event data | Encoding | Events/s | p95 receive | Client CPU/event | Peak client RSS |
| ---: | ---: | --- | ---: | ---: | ---: | ---: |
| 1 | 64 B | Identity | 216,479 | <1 µs | 3.19 µs | 36.0 MiB |
| 1 | 64 B | Gzip | 212,767 | <1 µs | 3.21 µs | 36.0 MiB |
| 32 | 64 B | Identity | 715,031 | <1 µs | 5.43 µs | 53.1 MiB |
| 32 | 64 B | Gzip | 703,958 | <1 µs | 5.61 µs | 53.8 MiB |
| 32 | 32 KiB | Identity | 133,948 | 718 µs | 28.46 µs | 149.3 MiB |
| 32 | 32 KiB | Gzip | 34,993 | <1 µs | 24.39 µs | 68.3 MiB |

Each VU opens 1,536 connections in the single-user case, 192 in the 32-user small-event case, and 24 in the large-event case. Each event contains repeated ASCII text. The peer creates and optionally gzip-compresses each burst for each connection. That work affects overall throughput, particularly for large gzip payloads.

Throughput includes connecting, receiving and closing. The p95 is the time spent inside the receive sampler. Most small events were already queued and completed below the one-microsecond reporting resolution. CPU is total client process user and system time divided by verified events. RSS is the client process high-water mark. Network latency, server pacing, TLS and the recording proxy are outside this measurement.
