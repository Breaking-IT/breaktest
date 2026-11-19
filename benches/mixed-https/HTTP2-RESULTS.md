# HTTP/2 parallel-page comparison — 4,000 users

Completed 16 November 2026. Three measured runs per engine. The previous [HTTP/1.1 comparison](RESULTS.md) remains separate.

The workload retains 4,000 users, two page transactions, 26 requests per iteration,
26-second pacing, ten parallel static assets per transaction, the same gzip/plain body mix,
scripts, assertions, extraction and think times. Measured runs schedule 115 seconds with
26 seconds of ramp and a 52-second steady measurement window. BreakTest keeps 14 workers;
Gatling keeps its 1 GiB heap and the BreakTest JMeter fork its 8 GiB maximum heap.

The workload is unchanged; protocol settings are: BreakTest requests version `2`, k6
negotiates HTTP/2 through ALPN, Gatling enables HTTP/2, and the JMeter plan uses `HTTP/2`.
The mock advertises h2 and serves multiplexed streams using its existing four response
workers and dedicated accept thread. HTTP/1.1 remains available for the harness's statistics
requests, but workload requests that fall back to HTTP/1.1 fail the protocol audit.

Locust is omitted at the user's request because the existing FastHttpUser client supports
HTTP/1.1; substituting another HTTP client would introduce a separate implementation change.

The server counts actual HTTP/2 and HTTP/1.1 workload requests and unique connections carrying
workload traffic. The expected result is one connection per VU, with ten overlapping asset
streams. One-user validation runs execute two complete iterations with 100 ms of fixture
latency on assets to verify overlap and connection reuse. Measured runs use zero added latency.
A connection-count or protocol mismatch is a validation failure, not silently accepted as HTTP/2.

## Multiplexing validation

All four engines completed two iterations with exactly **52 workload requests over HTTP/2**,
**one TLS connection**, **ten simultaneously active assets**, and zero HTTP/script-audit errors.
The asset delay was 100 ms for this validation only. These one-user runs are not timing results.

[Initial validation records](results/2026-11-16-h2-validation/runs.json) · [Rebuilt JMeter validation](results/2026-11-16-h2-jmeter-rebuilt-validation/runs.json)

## BreakTest transport detail

The parallel HTTP/2 workload uses Hyper's multiplexing client over tokio-rustls
(`Client::connect` in `crates/bt-engine/src/http.rs`). HTTP/1.1 uses the lean transport with
the recently measured idle TLS buffer hint. This protocol comparison therefore also exercises
the engines' existing protocol-specific transports. One tenth as many connections does not
imply one tenth of the client memory. No engine transport implementation is changed for this rerun.

## JMeter rebuild and excluded older-build measurements

The initial batch used the installed JMeter fork JARs from the HTTP/1.1 reference. Inspection
found that those classes lacked the shared-reactor implementation in the current source
checkout. At the user's request, the current fork was rebuilt and **only three fresh
rebuilt-JMeter runs enter the final HTTP/2 table**. The older-build HTTP/2 runs remain
as reference evidence and are explicitly excluded from the final medians.

The [installed-build audit](profiles/http2-runtime/jmeter-build-audit.json) records the original
JAR hash and class-member listing. A source checkout hash alone is not proof of a JAR's build
revision. The HTTP/1.1 JMeter reference used the older installed build, so its difference from
the rebuilt HTTP/2 result must not be attributed solely to the protocol. The rebuild succeeded with 20 selected HTTP/2 tests passed, one optional benchmark test
skipped, and zero failures. The rebuilt JAR contains `SHARED_REACTOR_THREADS` and
`USER_CONNECTION_ROUTER`, verified from its class listing; see the [rebuilt runtime audit](profiles/http2-runtime/jmeter-rebuilt-audit.json). No worker/reactor
count override is added to tune the new build; the 8 GiB maximum heap remains unchanged.

## Measured comparison

| Median of 3 measured runs | BreakTest Rust | k6 | Gatling | BreakTest JMeter fork |
| --- | ---: | ---: | ---: | ---: |
| Full-run requests/s | 3,946 | 3,947 | 3,948 | 3,859 |
| Steady requests/s | 4,000 | 3,999 | 4,000 | 4,001 |
| Average CPU during load | 22.6% | 75.4% | 60.4% | 80.9% |
| Steady CPU (52 s window) | 22.2% | 73.2% | 57.2% | 61.7% |
| Peak CPU | 27.7% | 139.7% | 260.2% | 450.6% |
| CPU µs/request, full run | 58 | 194 | 174 | 217 |
| CPU µs/request, steady | 55 | 183 | 143 | 154 |
| Average memory, MiB | 414 | 2,802 | 619 | 2,858 |
| Peak memory, MiB | 505 | 3,448 | 762 | 3,425 |
| Client TLS connections | 4,000 | 4,000 | 4,000 | 4,000 |


## HTTP/1.1 reference

These are the earlier HTTP/1.1 measurements on the same workload, not a new interleaved protocol A/B.
The Rust reference includes the TLS copy and idle-buffer optimizations. The JMeter HTTP/1.1 reference uses the older installed JARs, while its HTTP/2 column uses the fresh source rebuild; that row is not a protocol-only A/B.

| Engine | HTTP/1.1 steady CPU | HTTP/2 steady CPU | HTTP/1.1 avg RSS | HTTP/2 avg RSS |
| --- | ---: | ---: | ---: | ---: |
| BreakTest Rust | 24.4% | 22.2% | 405 MiB | 414 MiB |
| k6 | 65.8% | 73.2% | 5,075 MiB | 2,802 MiB |
| Gatling | 55.9% | 57.2% | 1,071 MiB | 619 MiB |
| BreakTest JMeter fork | 70.5% | 61.7% | 4,859 MiB | 2,858 MiB |

## Repeatability and validation

| Engine | Steady CPU, three runs | Steady RPS, three runs | Average RSS, three runs |
| --- | --- | --- | --- |
| BreakTest Rust | 22.2%, 21.9%, 22.6% | 3,999, 4,000, 4,006 | 412 MiB, 414 MiB, 435 MiB |
| k6 | 73.5%, 73.2%, 71.2% | 3,999, 3,999, 4,002 | 2,802 MiB, 2,794 MiB, 2,982 MiB |
| Gatling | 57.2%, 44.6%, 57.2% | 4,000, 3,986, 4,000 | 507 MiB, 732 MiB, 619 MiB |
| BreakTest JMeter fork | 64.8%, 61.0%, 61.7% | 4,001, 4,000, 4,008 | 2,878 MiB, 2,858 MiB, 2,835 MiB |

All 12 runs reached 4,000 users and used exactly 4,000 workload connections. All **5,420,202 workload requests** used HTTP/2, matched the server counts and had zero HTTP/script-audit errors. Every route was exercised. The 52-second measurement window spans two full pacing cycles after ramp-up; instantaneous RPS can fluctuate within those cycles. Rate warnings, if any, remain in the raw records.

100% CPU is one core. CPU/RSS cover the client process; the mock and harness are separate. Peak RSS comes from the operating system, while peak CPU is the busiest approximately one-second sampled window. Memory is average RSS during load. CPU per request is the median of per-run ratios. Locust is intentionally absent from this table.

No system sleep overlapped the measured runs. This is a working desktop, not an isolated host; per-run VM counters and power audits are retained. System-wide swap-ins occurred, but no swap-outs were recorded during these runs. Absolute CPU differences include desktop scheduling and protocol-specific transport effects.

Gatling logged framework cleanup exceptions after forced shutdown in two of its three measured runs.
The audit verifies that these occurred after the steady measurement window; workload
HTTP counts still matched with zero request errors. These are not completely clean
framework shutdowns.

The initial batch was stopped during cooldown after its third Gatling run. The remaining
BreakTest and k6 repeats were interleaved with three rebuilt-JMeter runs. Two older-JAR
JMeter runs are excluded explicitly, rather than mixed into the new build's medians.

## Evidence and reproduction

- [All measured runs](results/2026-11-16-h2-comparison/runs.json)
- [Median summary](results/2026-11-16-h2-comparison/summary.json)
- [Protocol, connection, sleep and memory-pressure audit](results/2026-11-16-h2-comparison/audit.json)
- [Cross-run artifact and rebuilt-JMeter hash audit](results/2026-11-16-h2-comparison/hash-audit.json)
- [Workload and binary hashes](results/2026-11-16-h2-4000/sha256.json)
- [One-user multiplexing checks](results/2026-11-16-h2-validation/runs.json)

Use the README build commands and run the existing harness with `--http-version 2 --tools bt,k6,gatling,jmeter --users 4000 --seconds 115 --ramp 26 --steady-start 55 --steady-duration 52 --repeats 3 --report-rate-misses`, retaining the same Gatling classpath and classes arguments. BreakTest workers are left at their unchanged default of 14.
