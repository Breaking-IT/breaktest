# WebSocket round-trip benchmark

A release BreakTest client sends a message, waits for a matching echo, and checks the reply size. An independent Python process serves the echo on loopback and verifies the negotiated compression setting. Each VU keeps its own connection for the run.

## Reproduce

From the repository root on macOS or Linux, run the following commands.

```sh
cargo build --release -p bt-cli
python3 -m venv /tmp/bt-ws-bench
/tmp/bt-ws-bench/bin/pip install websockets==17.4
/tmp/bt-ws-bench/bin/python benches/websocket/run.py target/release/bt
```

## Results

Apple M4 Pro, 14 cores, 48 GiB RAM, macOS, Python 3.14, four BreakTest worker threads. Each row is the median of three fresh client processes. All 174,000 matched exchanges completed successfully.

| VUs | Payload | Deflate | Exchanges/s | p95 round trip | Client CPU per exchange | Peak client RSS |
|---:|---|:---:|---:|---:|---:|---:|
| 1 | 64 B text | Off | 22,256 | 0.05 ms | 16.56 µs | 33.14 MiB |
| 1 | 64 B text | On | 20,740 | 0.05 ms | 16.80 µs | 32.97 MiB |
| 32 | 64 B text | Off | 74,355 | 0.46 ms | 15.00 µs | 52.42 MiB |
| 32 | 64 B text | On | 63,421 | 0.58 ms | 15.06 µs | 61.84 MiB |
| 32 | 32 KiB binary | Off | 41,147 | 0.78 ms | 37.01 µs | 50.12 MiB |
| 32 | 32 KiB binary | On | 12,795 | 2.61 ms | 64.26 µs | 59.17 MiB |

The single-user text case runs 5,000 exchanges. The 32-user cases run 600 text or 150 binary exchanges per VU. Text contains 64 repeated ASCII characters. Binary repeats the byte values 0 through 255 and uses a three-byte substring matcher. Both payloads compress readily. The script reads response metadata and exercises the compiler’s unused-body optimization.

Throughput divides matched exchanges by the engine’s elapsed run time, including connect and close. The p95 covers the send-and-wait sampler alone. CPU includes user and system time for the whole client process, amortized across its exchanges. RSS is the client process high-water mark. Throughput and latency include scheduling and work by the Python peer. This benchmark uses plain WS on loopback. The separate recorder tests exercise TLS.
