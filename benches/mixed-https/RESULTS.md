# Parallel page HTTPS comparison — 4,000 users

Updated 16 November 2026. **BreakTest Rust uses the latest three optimized runs** from the
[idle TLS buffer A/B](TLS-MEMORY-RESULTS.md), including the earlier [TLS/read-buffer changes](TLS-IO-RESULTS.md).
**k6, Gatling, Locust and the BreakTest JMeter fork retain their earlier three runs on the same
workload; they were not rerun for this table update.** This combines two measurement batches,
not a newly interleaved five-engine run.

All measurements used the same Apple M4 Pro (14 logical cores, 48 GiB RAM), macOS, and page
workload. The gzip decoded-body cache is removed. BreakTest retains native zlib, the UTF-8
fast path and regex early-stop changes, plus the TLS copy/I/O and idle-buffer optimizations.
Its default worker count remains 14, with all 40,000 TLS connections and ten-way parallelism.

Each user executes two transactions. Each transaction has one checked/extracted 64 KiB gzip
response, two smaller gzip responses, and ten parallel static assets from 4–128 KiB (five gzip,
five uncompressed), with no explicit asset assertions/extractions. Two custom script blocks per
iteration perform the requested variable/time/random/base64 work. All engines use HTTPS
HTTP/1.1, keep-alive and a ten-way parallel asset group. See [the scripts and method](README.md).

Runs last **115 seconds**, including a **26-second ramp**. The measured plateau is **seconds
55–107 after the first observed request poll: 52 seconds at all 4,000 users**, exceeding the
requested 30 seconds and spanning two complete 26-second pacing cycles. This is a stable
user-count plateau, **not flat instantaneous RPS**: page starts produce short-term waves,
especially with JMeter's native ramp. Five-second and complete-cycle rates are retained.

| Median of 3 measured runs | BreakTest Rust | k6 | Gatling | Locust | BreakTest JMeter fork |
| --- | ---: | ---: | ---: | ---: | ---: |
| Full-run requests/s | 3,946 | 3,947 | 3,948 | 3,511 | 3,866 |
| Steady requests/s | 4,009 | 4,001 | 4,000 | 3,821 | 4,002 |
| Average CPU during load | 28.2% | 80.1% | 64.9% | 66.5% | 122.3% |
| Steady CPU (52 s window) | 24.4% | 65.8% | 55.9% | 63.8% | 70.5% |
| Peak CPU | 46.7% | 204.1% | 261.9% | 87.5% | 582.1% |
| CPU µs/request, full run | 74 | 206 | 181 | 197 | 325 |
| CPU µs/request, steady | 61 | 165 | 140 | 169 | 175 |
| Average memory, MiB | 405 | 5,075 | 1,071 | 2,204 | 4,859 |
| Peak memory, MiB | 483 | 6,537 | 1,128 | 3,541 | 5,813 |

100% CPU is one full core. CPU/RSS are client-process measurements; the mock and harness are
excluded. Peak CPU is the busiest sampled approximately one-second window; peak RSS comes
from the operating system. Full-run RPS uses the scheduled 115 seconds, not shutdown/grace
wall time. CPU µs/request for the full run includes process startup and teardown; the steady
row uses CPU time and server request count from the 52-second window. Values are medians of
per-run metrics, including per-run ratios.

**Locust did not sustain the target in all runs.** Its measured rates were 3,821, 3,830 and
3,424 RPS. The latter two runs contain recorded complete-cycle/target-rate warnings. They are
retained as performance findings, not rerun until they pass. Compare achieved RPS and CPU
per request, not CPU percentage alone. Locust's long response tails remain in its raw summaries;
this task did not profile Locust or establish their cause.

**Gatling logged internal cleanup exceptions at approximately 123.3 seconds in all three runs**,
after the measured window and at its forced shutdown boundary. HTTP failures were zero and
client/server counts matched. The steady measurements are retained with this qualification;
these were not completely clean shutdowns. Full-run CPU includes teardown. See the
[shutdown audit](results/gatling-page-shutdown-audit.json).

## Repeatability and validation

| Engine | Steady CPU across the three runs | Steady RPS across the three runs |
| --- | --- | --- |
| BreakTest Rust | 24.4%, 24.6%, 21.9% | 4,009, 4,009, 3,998 |
| k6 | 65.8%, 72.5%, 64.5% | 4,000, 4,001, 4,006 |
| Gatling | 56.0%, 55.9%, 52.8% | 3,996, 4,000, 4,001 |
| Locust | 64.4%, 63.8%, 60.9% | 3,821, 3,830, 3,424 |
| BreakTest JMeter fork | 70.5%, 70.6%, 69.2% | 4,000, 4,025, 4,002 |

The 15 runs represented in this updated table account for **6,603,941 HTTP requests**. Every run
reached 4,000 users, exercised all 26 routes, had zero HTTP failures and zero server script
validation failures, and matched client/server request counts exactly. Connections ranged from
39,924 to 40,000; parallel HTTP/1.1 requests require multiple
connections per user. Earlier single-user checks independently proved ten overlapping asset
requests and reuse across iterations. Every BreakTest tick in its measured windows reports
4,000 active users.

The mock used a dedicated accept thread and four TLS/response workers. Its steady CPU ranged
from 8.4% to 14.4% of one core across these runs, providing no indication of CPU saturation.
The workload/payloads are unchanged between the original comparison and the latest BreakTest
A/B. Each engine uses one binary across its three selected runs; BreakTest now uses the
optimized binary. The raw metadata records versions and executable hashes. The earlier CPU
profile is historical; the latest allocation evidence is linked in the TLS memory report. Gatling used its existing
1 GiB maximum heap; the JMeter fork used `-Xms256m -Xmx8g`. k6 and Locust used their existing
installations (k6 v2.3.0 development build, Locust 2.32.6); Gatling was 3.14.3. No client CPU
limit was imposed. Heap settings matter when interpreting the memory/CPU tradeoff.

This is a working desktop, not an isolated benchmark host. No retained run or profile overlaps
a logged system sleep event. Host-wide `vm_stat` counters show zero new swap-outs during each
retained run, though some swap-ins and background activity occurred. Apple efficiency and
performance cores have different capacities; CPU time percentages are not equal-work or
energy measurements across core types.

## Setup corrections and excluded attempts

- The original 49152–65535 ephemeral-port range was exhausted. The user temporarily expanded
  it to 10000–65535. Multiple destination ports did not solve this host's automatic allocation
  limit, so the final workload keeps its original single origin. A 35-second drain separates
  engines to allow the 30-second TIME_WAIT interval to expire.
- An earlier fixture/ramp pilot exposed connection resets and startup bursts. The fixture's
  accept loop was separated from response/TLS work, and Locust's one-second spawn batches
  were replaced by a version-specific, continuously scheduled ramp. All final measurements
  use this same fixture and workload.
- The earlier 30-second and longer-ramp pilots were superseded by the complete-cycle window;
  they are not mixed into this table. Final-set rate misses are retained, not filtered out.
- The first attempt at the third JMeter run overlapped a confirmed lid-close sleep event at
  10:27:42 local time and subsequent wake events. It had 291 HTTP failures and incomplete
  resource evidence, and was replaced. Its JTL/logs remain in `2026-11-16-page-4000-round3`.
  [Relevant power events](results/page-sleep-events.txt) document the exclusion. The runner now
  writes resource samples before result validation so a future failure preserves telemetry.

In the original five-engine batch, the intended rotating order was JMeter/Locust/BreakTest/k6/Gatling, then
Locust/BreakTest/k6/Gatling/JMeter, then BreakTest/k6/Gatling/JMeter/Locust. A rate-check stop
was resumed without discarding the Locust result. The sleep-interrupted JMeter attempt was
repeated before the final Locust run. Both deviations are retained in the source directories. The latest BreakTest results instead
come from the three after runs of the subsequent before/after, after/before, before/after A/B.

## Evidence and reproduction

- [Updated 15-run selection and provenance](results/2026-11-16-page-comparison-latest/runs.json)
- [Updated median summary](results/2026-11-16-page-comparison-latest/summary.json)
- [Latest BreakTest A/B validation and power audit](results/2026-11-16-tls-memory-ab/audit.json)
- [Latest BreakTest CPU and memory results](TLS-MEMORY-RESULTS.md)
- [Original five-engine comparison](RESULTS-PAGE-BEFORE-TLS.md)
- [Binary/workload hash audit](results/2026-11-16-page-comparison/workload-hash-audit.json)
- [Sleep-overlap audit](results/2026-11-16-page-comparison/sleep-audit.json)
- [Memory-pressure snapshots](results/2026-11-16-page-comparison/memory-pressure.json)
- [Earlier BreakTest CPU profile](PROFILE.md)
- [Historical six-request comparison](RESULTS-2026-11-15.md)

Use the [README commands](README.md) with `--users 4000 --seconds 115 --ramp 26
--steady-start 55 --steady-duration 52 --repeats 3 --report-rate-misses`. Keep the Mac awake
with its lid open. Idle-sleep prevention cannot prevent manual lid-close sleep.

After benchmarking, restore the original host port range:

```sh
sudo sysctl -w net.inet.ip.portrange.first=49152
```

The separate [HTTP/2 comparison](HTTP2-RESULTS.md) reruns this workload with one multiplexed connection per VU and a rebuilt current JMeter fork.
