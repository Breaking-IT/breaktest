# UTF-8 fast path: measured before/after

Implemented 15 November 2026 in `crates/bt-engine/src/exec/mod.rs`.
Response text for assertions/extractors now uses checked `std::str::from_utf8` and
borrows valid text directly. Invalid input uses the existing `String::from_utf8_lossy`
fallback, preserving replacement-character behavior. No dependencies, decoder,
script, or workload changes were introduced. Malformed input may be scanned twice;
this optimization targets valid textual bodies.

Three runs per binary, interleaved before/after, after/before, before/after.
Same 2,500 VUs, five-second ramp within thirty seconds, one HTTPS request per user
per second, 64 KiB decoded body / 28,057 gzip bytes, custom scripting, assertions,
and regex extraction. Both binaries are optimized release builds. Only BreakTest
was rerun here, to isolate this change; k6 and Gatling were not remeasured.

| Median of three runs | Before | After | Reduction |
|---|---:|---:|---:|
| Requests/s | 2330.7 | 2330.7 | 0.00% |
| Steady CPU, approximately 15–25 s | 50.87% | 48.26% | 5.14% |
| Average CPU during load | 49.91% | 46.82% | 6.19% |
| CPU µs/request, whole process | 215.80 | 204.30 | 5.33% |
| Peak CPU | 60.01% | 56.90% | 5.18% |
| Average RSS | 159.6 MiB | 158.4 MiB | 0.75% |
| Peak RSS | 178.2 MiB | 174.7 MiB | 2.01% |

Steady CPU fell by **2.62 percentage points of one core (5.14% relative)**.
CPU/request fell by **11.50 µs (5.33%)**. This is a practical end-to-end saving,
smaller than the isolated UTF-8 microbenchmark estimate. Throughput stayed at about
2,331 requests/s. Memory differences are small and are not evidence of a meaningful
memory optimization.

All six runs had zero errors, exactly 2,500 client TLS connections, and exact
client/server request-count matches. Peak CPU is the busiest approximately
one-second sampled window; 100% CPU means one fully occupied core.

## Individual runs

| Pair | Binary | Requests | Steady CPU | Load CPU | CPU µs/request |
|---|---|---:|---:|---:|---:|
| 1 | before | 69920 | 50.87% | 49.33% | 215.80 |
| 1 | after | 69920 | 48.26% | 46.82% | 204.30 |
| 2 | after | 69917 | 48.01% | 46.66% | 200.88 |
| 2 | before | 69921 | 50.67% | 49.91% | 214.51 |
| 3 | before | 69923 | 51.56% | 52.13% | 223.60 |
| 3 | after | 69923 | 50.32% | 48.43% | 208.03 |

Every paired comparison improved steady CPU, though the reduction ranged from
1.24 to 2.65 percentage points. The headline compares the medians across binaries,
not a statistical confidence interval. Background applications remained active on
this AC-powered developer Mac. These runs do not establish a new Gatling ranking;
that would require a fresh interleaved cross-tool comparison.

## Validation and evidence

- Two new unit tests passed: valid text stays borrowed (empty, ASCII, multibyte,
  embedded NUL and large bodies); malformed text preserves the lossy output
  (invalid continuation bytes, overlong sequences, surrogate/out-of-range encodings,
  truncated sequences and a large valid prefix).
- All 13 existing `extract_assert` integration tests passed.
- Optimized release build, Python syntax checks and `git diff --check` passed.
- [Summary](results/2026-11-15-utf8-fast-path/summary.json), [all runs](results/2026-11-15-utf8-fast-path/runs.json), [binary hashes](results/2026-11-15-utf8-fast-path/binaries.json), [engine patch](results/2026-11-15-utf8-fast-path/engine.patch), [test log](results/2026-11-15-utf8-fast-path/tests.log).
- Each run directory contains the plan, payload, source snapshots, stdout/stderr,
  CPU/RSS samples, metadata and executable hash used for that run. The original
  pre-change binary is retained at `/tmp/bt-utf8-comparison/bt-before`; the new
  binary is built at `target/release/bt` and was copied to
  `/tmp/bt-utf8-comparison/bt-after` for these measurements.

```bash
python3 benches/users-https/compare_binaries.py \
  --before /tmp/bt-utf8-comparison/bt-before \
  --after /tmp/bt-utf8-comparison/bt-after \
  --out /tmp/utf8-comparison-new
```
