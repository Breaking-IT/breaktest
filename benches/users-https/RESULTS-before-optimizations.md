# 2,500 users: scripted, compressed HTTPS — 15 November 2026

Three interleaved thirty-second runs per tool, including a five-second ramp.
Apple M4 Pro, 14 logical CPUs, 48 GiB RAM, macOS arm64, AC power.
65,536 bytes decoded / 28,057 gzip bytes per response. One GET per user per second.
Each iteration reads and updates per-user variables, formats UTC time, generates a
random value, base64-encodes the combined values, asserts status and the final body
marker, and extracts and validates a token with a regex for reuse next iteration.

| Median of three runs | BreakTest | k6 | Gatling |
|---|---:|---:|---:|
| Requests/s | 2330.4 | 2331.8 | 2330.7 |
| Average CPU during load | 58.4% | 168.6% | 72.4% |
| Steady CPU, approximately 15–25 s | 60.2% | 185.6% | 57.0% |
| Peak CPU, approximately 1-second window | 67.0% | 214.7% | 231.5% |
| CPU µs/request, whole process | 251 | 747 | 360 |
| Average memory during load | 161.1 MiB | 1490.0 MiB | 794.1 MiB |
| Peak memory, OS | 179.0 MiB | 1662.1 MiB | 825.2 MiB |

100% CPU means one fully occupied core. All nine runs had zero errors, exactly
2,500 client TLS connections, and exact client/server request-count matches.
k6 also recorded exactly three successful checks per response, with no failed checks.

BreakTest used 65.4% less average load CPU than k6 and 19.4% less than Gatling.
Its average RSS was 9.3× smaller than k6 and 4.9× smaller than Gatling.
Gatling's steady CPU was slightly lower: 57.0% versus BreakTest's 60.2%.
This heavier workload does not support repeating the original “one third of Gatling's
CPU” claim. The similar full-run throughput makes this a closer rate comparison
than the original benchmark, where Gatling sent extra requests at shutdown.

## Individual runs

| Run | Requests | Requests/s | Load CPU | Steady CPU | Average RSS MiB | Peak RSS MiB |
|---|---:|---:|---:|---:|---:|---:|
| run-1-bt | 69911 | 2330.4 | 58.4% | 60.2% | 161.5 | 179.0 |
| run-1-k6 | 69954 | 2331.8 | 168.6% | 183.5% | 1492.1 | 1662.1 |
| run-1-gatling | 69913 | 2330.4 | 71.0% | 58.6% | 765.4 | 804.1 |
| run-2-k6 | 69953 | 2331.8 | 173.0% | 190.5% | 1490.0 | 1654.9 |
| run-2-gatling | 69920 | 2330.7 | 73.1% | 55.4% | 794.1 | 825.2 |
| run-2-bt | 69912 | 2330.4 | 59.8% | 62.9% | 161.1 | 179.3 |
| run-3-gatling | 69926 | 2330.9 | 72.4% | 57.0% | 805.8 | 828.2 |
| run-3-bt | 69908 | 2330.3 | 55.7% | 56.9% | 161.0 | 178.8 |
| run-3-k6 | 69967 | 2332.2 | 167.6% | 185.6% | 1487.3 | 1664.3 |

## Evidence and limits

- [Reproduction and methodology](README.md), [summary](results/2026-11-15-scripted-2500-drained/summary.json), [run records](results/2026-11-15-scripted-2500-drained/runs.json), [metadata](results/2026-11-15-scripted-2500-drained/metadata.json).
- [Original 5,000-user summary](original-5000/summary.json) preserves Claude's matching numbers.
- The first extended attempt was rejected: k6's zero-second shutdown grace left
  two server-completed requests uncounted by the client. That attempt remains in
  `results/2026-11-15-scripted-2500/` and is excluded from these medians. The accepted
  series uses two seconds of k6 drain time, with no new iterations during draining.
- Load CPU/RSS are sampled over the observed request-producing interval; polling
  is once per second, so interval boundaries are approximate. CPU/request and peak
  CPU/RSS include process startup/shutdown, while steady CPU isolates later load.
- Java callback versus JavaScript execution is an intentional tool-level comparison.
  JVM startup/JIT and per-tool body handling remain part of the measured workload.
- Background applications were active on this developer Mac. These three repeats
  characterize this run, not statistical confidence or isolated-host performance.
- The mock is a separate local process and is excluded from client resource use.
  Thirty seconds is too short to establish long-term heap/GC or memory stability.
