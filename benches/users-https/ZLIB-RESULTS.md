# zlib-rs decoder: measured before/after

15 November 2026. Switched bt-engine's flate2 backend from miniz_oxide to zlib-rs
0.6.8, retaining runtime detection. The baseline already includes the UTF-8 fast
path. `MultiGzDecoder`, output allocation, the 16 MiB decoded-body limit, gzip
member handling and deflate fallback logic are unchanged. This isolates the backend
switch; no preallocation optimization was included. Cargo feature unification also
selects the backend for flate2 users in the executable, including archive support.

Three runs per binary, interleaved before/after, after/before, before/after. Same
2,500 VUs, five-second ramp within thirty seconds, 64 KiB decoded / 28,057 gzip bytes,
one HTTPS GET per second per user, scripting, assertions and regex extraction.

| Median of three runs | UTF-8 + miniz baseline | UTF-8 + zlib-rs | Reduction |
|---|---:|---:|---:|
| Requests/s | 2330.7 | 2330.7 | -0.00% |
| Steady CPU | 49.45% | 47.38% | 4.18% |
| Average load CPU | 47.35% | 46.07% | 2.70% |
| CPU µs/request | 206.77 | 198.59 | 3.95% |
| Peak CPU | 54.03% | 52.18% | 3.42% |
| Average RSS | 158.7 MiB | 160.8 MiB | -1.33% |
| Peak RSS | 172.0 MiB | 179.0 MiB | -4.08% |

Steady CPU fell **2.07 percentage points of one core (4.18% relative)**, and
whole-process CPU/request fell **8.18 µs (3.95%)**. Every paired run improved both
metrics. Median average RSS increased by 2.1 MiB and peak RSS by 7.0 MiB in this
series; this is a CPU optimization, not a demonstrated memory saving.

All six runs had zero errors, exactly 2,500 client TLS connections, and exact
client/server request-count matches. These are measurements on an interactive
AC-powered developer Mac, with background applications active, not confidence
intervals or isolated-host performance guarantees.

## Individual runs

| Pair | Binary | Requests | Steady CPU | Load CPU | CPU µs/request |
|---|---|---:|---:|---:|---:|
| 1 | before | 69919 | 49.45% | 47.35% | 206.95 |
| 1 | after | 69920 | 47.47% | 45.48% | 197.82 |
| 2 | after | 69922 | 47.38% | 46.48% | 200.69 |
| 2 | before | 69920 | 48.83% | 47.15% | 203.35 |
| 3 | before | 69921 | 49.63% | 48.18% | 206.77 |
| 3 | after | 69921 | 47.38% | 46.07% | 198.59 |

## Compatibility and validation

Four decoder tests passed with both old and new backends:
- Existing supported encodings and stacked encodings, including zlib/raw deflate fallback.
- Concatenated gzip members, empty members, Unicode text, and the x-gzip alias.
- Rejection of corrupted CRC/ISIZE, truncated header/data/trailer, a damaged second
  member, and trailing junk.
- Acceptance exactly at the decoded-body limit and rejection above it, within one
  member and across concatenated members.

The new build also passed 14 HTTP end-to-end tests, 13 extraction/assertion tests,
and 7 archive/pack tests. Total: **38 targeted tests passed**. The release build,
Cargo feature inspection, and `git diff --check` passed. Existing benchmark scripts
and the mock binary were unchanged; precompressed fixture bytes are identical.

## Evidence

[Summary](results/2026-11-15-zlib-rs/summary.json),
[all runs](results/2026-11-15-zlib-rs/runs.json),
[binary hashes](results/2026-11-15-zlib-rs/binaries.json),
[patch](results/2026-11-15-zlib-rs/engine.patch),
[test log](results/2026-11-15-zlib-rs/tests.log),
[archive test log](results/2026-11-15-zlib-rs/pack-tests.log),
[baseline compatibility log](results/2026-11-15-zlib-rs/baseline-tests.log).
Each run directory retains input snapshots, payload, metadata and CPU/RSS samples.

```bash
python3 benches/users-https/compare_binaries.py \
  --before /tmp/bt-zlib-comparison/bt-before \
  --after /tmp/bt-zlib-comparison/bt-after \
  --out /tmp/zlib-comparison-new
```

The refreshed three-tool comparison is in [RESULTS.md](RESULTS.md).
