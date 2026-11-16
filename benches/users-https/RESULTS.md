# 2,500 users: scripted, compressed HTTPS — native zlib comparison

> New workload: [4,000-user mixed HTTPS comparison with Locust and the BreakTest JMeter fork](../mixed-https/RESULTS.md). The results below retain the earlier workload.


Fresh three-tool measurements on 15 November 2026. BreakTest includes the UTF-8
fast path, early-stop regex extraction, and native zlib through the unchanged
`MultiGzDecoder` API. **Worker count is unchanged: default 14 workers.**

Apple M4 Pro, 14 logical CPUs, 48 GiB RAM, macOS arm64, AC power. Three interleaved
thirty-second runs per tool, including a five-second ramp. 2,500 VUs, each doing
one HTTPS GET per second on its own HTTP/1.1 keep-alive connection. Each response
is 65,536 bytes decoded / 28,057 gzip bytes. Every iteration reads/writes variables,
formats UTC time, generates a random value, base64-encodes combined values,
asserts status and the body-end marker, and extracts/validates a token with a regex.

| Median of three runs | BreakTest (native zlib) | k6 | Gatling |
|---|---:|---:|---:|
| Requests/s | 2330.8 | 2332.7 | 2332.1 |
| Average CPU during load | 39.2% | 156.6% | 69.1% |
| Steady CPU, approximately 15–25 s | 38.7% | 163.5% | 51.7% |
| Peak CPU, approximately 1-second window | 54.1% | 201.7% | 236.0% |
| CPU µs/request, whole process | 169 | 692 | 355 |
| Average memory during load | 152.8 MiB | 1462.2 MiB | 691.5 MiB |
| Peak memory, OS | 169.2 MiB | 1659.2 MiB | 797.9 MiB |

100% CPU means one fully occupied core. All nine fresh runs had zero errors,
exactly 2,500 client TLS connections, and exact client/server count matches. k6
recorded three successful checks per response, with no failed checks.

Compared with k6, BreakTest used **75.0% less average load CPU**, **76.3% less steady CPU**, and **89.6% less average RSS** in this series.

Compared with Gatling, BreakTest used **43.3% less average load CPU**, **25.2% less steady CPU**, and **77.9% less average RSS** in this series.

## Isolated native-backend saving

A separate six-run interleaved A/B test immediately before this series kept all
other optimizations and workers identical, and switched only the backend:

| Median of three runs | zlib-rs | Native zlib | Reduction |
|---|---:|---:|---:|
| Steady CPU | 46.17% | 41.06% | 11.07% |
| Average load CPU | 45.36% | 40.05% | 11.70% |
| CPU µs/request | 194.58 | 172.90 | 11.14% |

All six A/B runs passed the same validation. Every pair improved steady CPU and
CPU/request. The native backend retains gzip members, checksums, error behavior,
limits and the existing buffering API; 39 targeted tests passed.
See [native compatibility and A/B evidence](NATIVE-ZLIB-RESULTS.md).

Do not subtract measurements from different series to estimate a code-change gain.
The three-tool series and A/B series have separate samples and medians, and the
Mac has active background applications. The A/B comparison measures the incremental
backend saving; the table above compares the tools in fresh interleaved runs.

## Individual fresh runs

| Run | Requests | Requests/s | Load CPU | Steady CPU | Average RSS MiB | Peak RSS MiB |
|---|---:|---:|---:|---:|---:|---:|
| run-1-bt | 69923 | 2330.8 | 40.3% | 43.0% | 152.8 | 169.2 |
| run-1-k6 | 69975 | 2332.5 | 156.6% | 163.5% | 1462.2 | 1659.2 |
| run-1-gatling | 69962 | 2332.1 | 69.1% | 50.0% | 691.5 | 797.9 |
| run-2-k6 | 69980 | 2332.7 | 152.1% | 157.3% | 1460.6 | 1667.5 |
| run-2-gatling | 69952 | 2331.7 | 72.3% | 51.7% | 703.7 | 815.8 |
| run-2-bt | 69920 | 2330.7 | 39.2% | 38.6% | 156.1 | 171.6 |
| run-3-gatling | 69962 | 2332.1 | 68.4% | 53.6% | 616.9 | 778.5 |
| run-3-bt | 69923 | 2330.8 | 38.7% | 38.7% | 151.0 | 166.6 |
| run-3-k6 | 69986 | 2332.9 | 158.2% | 167.6% | 1470.2 | 1657.8 |

## Evidence and scope

- [Fresh summary](results/2026-11-15-native-zlib-three-tools/summary.json), [raw runs](results/2026-11-15-native-zlib-three-tools/runs.json), [metadata](results/2026-11-15-native-zlib-three-tools/metadata.json), [native library](results/2026-11-15-native-zlib-three-tools/native-zlib.json), [reproduction](README.md).
- Exact binary/input hashes, source snapshots, payload, CPU/RSS samples, stdout,
  stderr and Gatling dependency hashes accompany the results. Native linkage is
  macOS system libz 1.2.12, via libz-sys 1.1.29; other platforms were not benchmarked.
- [Previous zlib-rs comparison](RESULTS-zlib-rs.md), [pre-optimization table](RESULTS-before-optimizations.md), and [Claude's original 5,000-user results](original-5000/summary.json) are preserved.
- k6 and Gatling scripts and JVM settings are unchanged. BreakTest/k6 execute
  JavaScript; Gatling executes Java callbacks. k6 retains two seconds to drain
  in-flight iterations, and Gatling checks the deadline after pacing.
- CPU/RSS are sampled every 0.5 seconds. Load-window boundaries and the steady
  window are approximate. CPU/request and peak measurements include startup and
  shutdown. The separate mock server's resource use is excluded.
- This remains an interactive developer-machine benchmark, not a maximum-throughput
  test, confidence interval, long-term memory study, or isolated-host guarantee.
