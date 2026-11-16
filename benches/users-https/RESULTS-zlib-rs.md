# 2,500 users: scripted, compressed HTTPS — updated 15 November 2026

Fresh comparison after the UTF-8 fast path and zlib-rs decoder backend change.
Three interleaved thirty-second runs per tool, including a five-second ramp.
Apple M4 Pro, 14 logical CPUs, 48 GiB RAM, macOS arm64, AC power.
65,536 bytes decoded / 28,057 gzip bytes per response. One GET per user per second.
Every iteration reads/writes per-user variables, formats UTC time, generates a
random value, base64-encodes combined values, asserts status and the final body
marker, and extracts/validates a token with a regex for reuse next iteration.

| Median of three runs | BreakTest (UTF-8 + zlib-rs) | k6 | Gatling |
|---|---:|---:|---:|
| Requests/s | 2330.4 | 2331.9 | 2330.5 |
| Average CPU during load | 50.7% | 171.0% | 72.8% |
| Steady CPU, approximately 15–25 s | 51.3% | 186.0% | 58.1% |
| Peak CPU, approximately 1-second window | 60.7% | 214.8% | 250.0% |
| CPU µs/request, whole process | 220 | 739 | 362 |
| Average memory during load | 161.4 MiB | 1484.3 MiB | 765.5 MiB |
| Peak memory, OS | 178.2 MiB | 1661.5 MiB | 804.5 MiB |

100% CPU means one full core. All nine runs had zero errors, exactly 2,500 client
TLS connections, and exact client/server request-count matches. k6 recorded exactly
three successful checks per response, with no failed checks.

Compared with k6, BreakTest used **70.4% less average load CPU**, **72.4% less steady CPU**, and **89.1% less average RSS** in this series.

Compared with gatling, BreakTest used **30.4% less average load CPU**, **11.8% less steady CPU**, and **78.9% less average RSS** in this series.

## Separately measured optimization effect

The [same-workload before/after comparison](ZLIB-RESULTS.md), with three runs per
binary, isolated the zlib-rs switch on top of the UTF-8 fast path:

| Metric | UTF-8 + miniz | UTF-8 + zlib-rs | Reduction |
|---|---:|---:|---:|
| Steady CPU | 49.45% | 47.38% | 4.18% |
| Average load CPU | 47.35% | 46.07% | 2.70% |
| CPU µs/request | 206.77 | 198.59 | 3.95% |

These A/B numbers come from a different series immediately before the three-tool
runs. The later BreakTest runs were more variable. Do not subtract this table from
the three-tool table or attribute all differences versus the historical table to
code changes. The controlled A/B result is the estimate of incremental saving.
The earlier UTF-8-only A/B result remains in [UTF8-RESULTS.md](UTF8-RESULTS.md).

## Individual fresh runs

| Run | Requests | Requests/s | Load CPU | Steady CPU | Average RSS MiB | Peak RSS MiB |
|---|---:|---:|---:|---:|---:|---:|
| run-1-bt | 69918 | 2330.6 | 45.3% | 45.9% | 161.8 | 179.3 |
| run-1-k6 | 69930 | 2331.0 | 162.5% | 176.9% | 1491.7 | 1661.5 |
| run-1-gatling | 69926 | 2330.9 | 71.0% | 54.4% | 765.5 | 804.5 |
| run-2-k6 | 69960 | 2332.0 | 175.0% | 196.7% | 1484.3 | 1655.2 |
| run-2-gatling | 69883 | 2329.4 | 74.3% | 58.1% | 611.3 | 796.2 |
| run-2-bt | 69910 | 2330.3 | 50.7% | 51.3% | 158.5 | 172.4 |
| run-3-gatling | 69914 | 2330.5 | 72.8% | 59.4% | 790.6 | 813.7 |
| run-3-bt | 69913 | 2330.4 | 51.0% | 52.2% | 161.4 | 178.2 |
| run-3-k6 | 69956 | 2331.9 | 171.0% | 186.0% | 1481.5 | 1667.6 |

## Evidence and limits

- [Reproduction and methodology](README.md), [fresh summary](results/2026-11-15-zlib-rs-three-tools/summary.json), [fresh run records](results/2026-11-15-zlib-rs-three-tools/runs.json), [metadata](results/2026-11-15-zlib-rs-three-tools/metadata.json).
- Each run's command, binary/input hashes, raw samples and output are saved beside
  the summary. Gatling dependency hashes are also recorded. Binary and mock payload
  inputs are identical across the before/after and fresh three-tool runs except for
  the explicitly recorded BreakTest before/after binary change.
- [Table before optimizations](RESULTS-before-optimizations.md) is retained as history;
  [Claude's original 5,000-user summary](original-5000/summary.json) is also preserved.
- Workload and implementations are unchanged from the prior scripted comparison:
  BreakTest/k6 JavaScript versus Gatling Java callbacks; two seconds k6 shutdown
  grace; Gatling checks its deadline after pacing; HTTP/1.1 keep-alive throughout.
- Sampled load-window boundaries are approximate. Whole-process CPU/request and
  peak CPU/RSS include startup/shutdown; steady CPU samples the later load phase.
- This is an interactive developer machine with active background applications,
  not an isolated host. Three repeats do not establish statistical confidence or
  long-term heap/GC behavior. The mock's CPU/memory are excluded.
