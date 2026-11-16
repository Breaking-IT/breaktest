# Native zlib through MultiGzDecoder: before/after

15 November 2026. Switched flate2 from `zlib-rs` to `zlib` (native C backend).
`runtime_detection` remains enabled. Cargo.lock adds libz-sys 1.1.29 and vcpkg 0.2.15.
The measured binary links `/usr/lib/libz.1.dylib`, runtime version **1.2.12**.

The baseline includes the UTF-8 fast path and early-stop regex extraction. The
only runtime implementation change for this comparison is the decoder backend.
The existing `flate2::read::MultiGzDecoder` API, body buffering/allocation, 16 MiB
limit, encoding dispatch and deflate fallback remain unchanged. The **default 14
workers** were used for every before/after and cross-tool run; no worker override.

Three thirty-second runs per binary, alternating before/after, after/before,
before/after. Same 2,500 VUs, five-second ramp, one HTTPS GET per second per user,
65,536-byte body compressed to 28,057 bytes, scripting, assertions and extraction.
All payloads match the original fixture's SHA-256 hash.

| Median of three runs | zlib-rs | Native zlib | Reduction |
|---|---:|---:|---:|
| Requests/s | 2330.5 | 2330.7 | -0.01% |
| Steady CPU | 46.17% | 41.06% | 11.07% |
| Average load CPU | 45.36% | 40.05% | 11.70% |
| CPU µs/request | 194.58 | 172.90 | 11.14% |
| Peak CPU | 57.67% | 48.23% | 16.37% |
| Average RSS | 156.3 MiB | 158.3 MiB | -1.27% |
| Peak RSS | 170.8 MiB | 175.9 MiB | -2.94% |

Native zlib saved **5.11 percentage points of one core (11.07% relative)** in steady
load and **21.68 µs per request (11.14%)** across the whole process. Every pair
improved both measures. The end-to-end improvement is smaller than the direct
single-member C microbenchmark predicted, as expected with the full multi-member
wrapper and all other workload costs retained.

All six runs had zero errors, exactly 2,500 client TLS connections, and exact
client/server request-count matches. Throughput is unchanged within run variation.
Average RSS increased by about 2.0 MiB and peak RSS by 5.0 MiB in these medians;
this is a CPU improvement, not a demonstrated memory saving.

| Pair | Binary | Requests | Steady CPU | CPU µs/request |
|---|---|---:|---:|---:|
| 1 | before | 69922 | 45.89% | 194.09 |
| 1 | after | 69921 | 41.06% | 174.98 |
| 2 | after | 69921 | 39.67% | 167.79 |
| 2 | before | 69916 | 46.17% | 194.58 |
| 3 | before | 69890 | 48.63% | 202.67 |
| 3 | after | 69918 | 41.51% | 172.90 |

| Client-observed latency (median per-run statistic) | zlib-rs | Native zlib |
|---|---:|---:|
| avgMs | 0.178 ms | 0.161 ms |
| p95Ms | 0.652 ms | 0.578 ms |
| p99Ms | 0.978 ms | 0.856 ms |

These are medians of run-level statistics, not a pooled histogram. Worker count and
pacing were unchanged; the one-worker experiment's scheduling tradeoff is not part
of this change. Background applications were active on the developer Mac; the
results are not confidence intervals or an isolated-host guarantee.

## Compatibility

All **39 targeted tests passed** with native zlib:

- Four decoder tests: supported and stacked encodings; raw/zlib deflate fallback;
  concatenated/empty gzip members and x-gzip; CRC/ISIZE corruption, truncated data,
  damaged later members and trailing-junk rejection; decoded-body limit acceptance
  and rejection within/across members.
- Fourteen HTTP end-to-end tests.
- Fourteen extraction/assertion tests, including early-stop and JMeter semantics.
- Seven archive/pack tests, since Cargo feature unification also changes flate2's
  backend for other users in the executable.

Release build and dependency/linkage inspection passed. No new gzip parser or
single-member shortcut was introduced. The baseline binary's SHA-256 matches the
previous regex-optimized binary.

## Build/runtime scope

libz-sys selects the installed system zlib here. Its build script can compile
bundled zlib when system linking is unavailable. The new backend involves native
linking/C compilation, and the library version/implementation can differ across
platforms. Only this macOS arm64 configuration was benchmarked; Linux/Windows
performance and distribution builds have not been validated by this experiment.
Native library version and linkage are saved alongside executable hashes.

## Evidence

[Summary](results/2026-11-15-native-zlib/summary.json),
[raw runs](results/2026-11-15-native-zlib/runs.json),
[binary hashes](results/2026-11-15-native-zlib/binaries.json),
[exact backend change](results/2026-11-15-native-zlib/backend-change.patch),
[lockfile change](results/2026-11-15-native-zlib/lockfile.patch),
[tests](results/2026-11-15-native-zlib/tests.log),
[linked libraries](results/2026-11-15-native-zlib/linked-libraries.txt),
[native library version](results/2026-11-15-native-zlib/native-zlib.json).

The refreshed k6/Gatling comparison is in [RESULTS.md](RESULTS.md). It is a separate
fresh interleaved series; use this A/B table to estimate the backend's incremental
saving, rather than subtracting measurements from different series.

```bash
cargo test -p bt-engine --lib decoding_tests
cargo test -p bt-engine --test end_to_end --test extract_assert --test pack
cargo build --release -p bt-cli
python3 benches/users-https/compare_binaries.py \
  --before /tmp/bt-native-zlib-comparison/bt-before \
  --after /tmp/bt-native-zlib-comparison/bt-after \
  --out /tmp/native-zlib-comparison-new
```
