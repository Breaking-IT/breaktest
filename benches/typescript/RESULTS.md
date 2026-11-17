# TypeScript implementation benchmark — 2026-11-16

The local paired suites and retention soak are complete. This preserves the original
YAML-relative results and failed targets; it is not migration acceptance. The user later
changed CPU acceptance to at least 20% below Gatling. See the
[fresh Gatling comparison](GATLING-RESULTS.md) and [historical YAML check](HISTORICAL-YAML.md).

The comparison uses the former YAML/native-step execution path and the new TypeScript flow
path in the same release binary. It isolates the frontend/runtime change from other native
HTTP changes; it is not a comparison against an unidentified historical executable.

Machine: Apple M4 Pro (14 cores), 48 GiB RAM, macOS ARM64. Both frontends use local fixtures,
identical worker/user counts, release optimization and JSON aggregate reporting. Warmup pairs
are excluded; measured pairs alternate order. Builds and other benchmark suites are serialized.
Raw commands, resource samples, summaries, fixture audits, binary hashes and source snapshots
are stored under [results](results). See [methodology and reproduction](README.md).

## Mixed HTTPS/HTTP2

The final five-pair run uses 4,000 users, four workers, 115-second load duration, a 26-second
ramp/pacing schedule and 26 requests per iteration. It covers gzip, checks, extraction,
transactions and ten-way bounded parallel assets. Server audits verify every user, extracted
tokens, request counts and HTTP/2. YAML creates a random user label once while TypeScript uses
its VU ID; that small CPU-work difference is not hidden.

Completed: five alternating measured pairs after one warmup pair, **4,539,223 measured
requests, zero request/script errors and zero audit mismatches**.

| Metric (median of five runs) | YAML | TypeScript | Change | Gate |
|---|---:|---:|---:|---|
| CPU/request | 59.55 µs | 75.58 µs | +26.9% | Fail: +15% budget |
| Steady average RSS | 448.88 MiB | 620.25 MiB | +38.2%, +171.37 MiB | Fail: +67.33 MiB budget |
| Peak RSS | 474.41 MiB | 675.72 MiB | +42.4%, +201.31 MiB | Fail: +71.16 MiB budget |
| Requests/run | 453,921 | 453,921 | 0% | Matching median work |

Across individual runs, YAML CPU/request ranged 58.10–60.66 µs and TypeScript 72.96–77.12 µs;
steady average RSS ranged 446.54–450.18 versus 612.98–624.24 MiB; peak RSS 471.98–478.34
versus 663.97–685.58 MiB. The regression is larger than the observed run-to-run variation.
Per-request-name median p99 latency increased by at most **0.161 ms**, within the local
latency budget. This measures HTTP duration, not independent scheduler lateness.

[Raw evidence](results/2026-11-16-macos-arm64-mixed-v2),
[paired medians and request p99](results/2026-11-16-macos-arm64-mixed-v2/comparison.json),
[individual runs](results/2026-11-16-macos-arm64-mixed-v2/runs.json).

This run froze the weak-response-handle implementation before the subsequent module-startup
watchdog/rejection hardening, native shaped-sleep support and cached-text JSON reuse. Those
changes are tested and built separately for the cheap-request suite. Each suite compares
both frontends in its own identical binary; results from different revisions are not pooled.
The mixed run is valid evidence of the measured implementation, not exact-final-revision
retirement acceptance.

## Cheap HTTP, hooks and bodies

Final-build measurement completed: five alternating pairs per case, after separate warmups.
Paced cases use 1,000 users, two workers, a matching two-second ramp and 300,000 requests per
run. The local HTTP/1.1 fixture returns 256 bytes; checks require status 200. Each measured
run passed exact server/client request-count and zero-error audits. Across the four cases,
**29,000,000 measured requests** succeeded (warmups and startup excluded).

| Case | YAML CPU/request | TS CPU/request | CPU change | YAML avg / peak RSS | TS avg / peak RSS |
|---|---:|---:|---:|---:|---:|
| Native only | 15.94 µs | 28.08 µs | +76.2% | 19.48 / 20.11 MiB | 149.01 / 195.88 MiB |
| Status-only after hook | 16.80 µs | 28.86 µs | +71.8% | 38.13 / 39.30 MiB | 183.77 / 249.81 MiB |
| Retained text read | 16.22 µs | 29.97 µs | +84.8% | 41.87 / 42.67 MiB | 172.11 / 206.98 MiB |
| Unpaced, 64 users | 11.61 µs | 21.84 µs | +88.1% | 13.03 / 13.12 MiB | 186.00 / 187.20 MiB |

CPU/request range across the five measured runs (warmups excluded):

| Case | YAML range | TypeScript range |
|---|---:|---:|
| native | 14.83–16.54 µs | 26.95–28.19 µs |
| hook | 14.94–17.16 µs | 27.92–29.60 µs |
| body | 15.85–16.64 µs | 27.34–30.43 µs |
| saturation | 11.30–11.61 µs | 21.76–21.96 µs |

All three paced CPU comparisons fail the +25% cheap-request budget. Hook/body memory increases
also exceed the script-bearing budget (64 MiB here). Native-only 1,000-user RSS is reported
separately; it does not stand in for the one-idle-user fixed-startup memory gate.

| Paced request p99 | YAML | TypeScript | Added latency |
|---|---:|---:|---:|
| native | 2.729 ms | 3.421 ms | 0.692 ms |
| hook | 3.673 ms | 3.815 ms | 0.142 ms |
| body | 3.119 ms | 4.093 ms | 0.974 ms |

These local latency differences are within the 2 ms allowance. They are not scheduler-delay
or after-hook-duration measurements. Whole-run paced throughput includes ramp/drain time;
it must not be compared directly with the independent steady arrival-rate gate.

### Unpaced throughput and startup

Each unpaced run completes 2,000,000 requests with 64 users and two workers. Median throughput
is **170,723 requests/s for YAML and 92,751 requests/s for TypeScript**: TS achieves 54.3% of
YAML, failing the 90% target. Both processes average approximately two CPU cores during their
load intervals, supporting CPU saturation at this worker/user count. This is one measured
operating point, not a claim of maximum throughput across all worker counts/configurations.
The same fixture sustains the higher YAML rate. Individual throughput ranges were
170,249–174,605 requests/s for YAML and 92,217–93,148 for TypeScript.

Twenty alternating one-request process starts per frontend give instrumented CLI-start-to-first-byte
p95 of **0.742 ms YAML and 6.063 ms TypeScript**, an increase of 5.321 ms, within the local
+250 ms allowance. The timer starts at the first call in `main()`, so OS process creation and
pre-main loading are outside this measurement. Warm filesystem; excludes fixture startup/builds.
Short-run sampled RSS is not a
reliable idle-memory measurement, so it is not used to pass that separate gate.

[Raw evidence](results/2026-11-16-macos-arm64-cheap-v2),
[medians/startup p95](results/2026-11-16-macos-arm64-cheap-v2/comparison.json),
[individual runs and dispersion](results/2026-11-16-macos-arm64-cheap-v2/runs.json).

An initial zero-ramp cheap run was rejected after ten YAML connection resets during a
1,000-connection burst. Its [failure evidence](results/2026-11-16-macos-arm64-cheap/RUN-STATUS.md)
is preserved and excluded. The replacement changes ramp-up equally for both frontends;
request count, pacing, response size and CPU/RSS measurement remain matched.

## Sustained retention

Completed a TypeScript-only dynamic-URL, retained-body soak: **18,000,000 requests**
over **1,836.485 seconds monotonic / 1,836.500 seconds wall time**. The 15 ms difference
is below the five-second discontinuity rejection limit. The temporary `caffeinate -i`
guard prevented idle sleep; no permanent power settings changed.

| RSS-growth metric | Value |
|---|---:|
| Early steady median, seconds 60–660 | 191.828125 MiB |
| Actual final-ten-minute median | 190.093750 MiB |
| Change | −1.734375 MiB |
| Allowed growth, max(5%, 16 MiB) | 16 MiB |
| Local sustained-growth result | Pass |

[Raw evidence](results/2026-11-16-macos-arm64-soak-v3) records the exact binary/source
identity. Responses are released at iteration boundaries. Separate 66,001-request tests
exercise garbage collection within one invocation; the soak alone does not prove that
property. Passing this local growth limit does not establish low absolute RSS, paired
30-minute YAML parity, Linux acceptance or resolution of the CPU/throughput regressions.

An early soak was restarted to increase finite-iteration deadline headroom. A subsequent
attempt was interrupted by macOS sleep and is excluded from acceptance. Archived power
logs confirm no sleep within either accepted paired suite (mixed 17:55–18:21, cheap
18:34–18:58 local time). The accepted soak is TypeScript-only.

## Preliminary optimization evidence

The first measurement was deliberately stopped after one full measured pair to address
unreachable response retention. It is preserved separately in
[the pre-optimization run](results/2026-11-16-macos-arm64-mixed), with its own source/binary
identity and interruption note. It is not pooled with the five-pair run.

That pair measured YAML at 60.00 microseconds CPU/request, 448.59 MiB average RSS and
471.89 MiB peak RSS; TypeScript at 77.91 microseconds, 855.32 MiB and 924.03 MiB. Weak native
response handles and lazy JS caches reduced memory in the subsequent run; the final paired
medians determine the actual budget decision.

## Acceptance limits

The fixed [Gate 0 budgets](../../docs/typescript/GATE-0-REVIEW.md) remain binding. Local macOS
results do not establish native Linux x86-64 or ARM acceptance. Scheduler lateness, independent
arrival-rate measurements, separate transaction and after-hook duration comparisons,
allocation/boundary-byte instrumentation and a demonstrated saturation plateau require
separate evidence. Full process-spawn-to-first-request startup timing is also not measured. YAML retirement remains blocked while any
required correctness, Studio or performance gate is unmet.
