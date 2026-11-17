# Quick decoder CPU results

17 November 2026. Apple M4 Pro, macOS 27.0.1 arm64, rustc 1.98.1, optimized release build. Three separate single-threaded runs took 11.21, 10.82 and 10.97 seconds. Values below are medians of the three run medians. Percentages compare those values within each codec and fixture.

## Implemented decoder measurements

Three release runs compared the previous decoder with the engine implementation on the same M4 Pro. Each value is the median of the three run medians on the archived 64 KiB page.

| Codec | Previous CPU µs/body | Updated CPU µs/body | CPU reduction |
|---|---:|---:|---:|
| gzip | 67.79 | 60.82 | 10.3% |
| br | 202.48 | 95.47 | 52.8% |
| zstd | 28.49 | 24.10 | 15.4% |

All twelve codec and fixture combinations used less median CPU. The zstd implementation releases unused output capacity before returning the response. These measurements cover response decoding and allocation. Whole-client CPU also depends on the fraction of responses decoded and their content encoding. [Per-run measurements](results/2026-11-17/production.csv)

## Original candidate measurements on the 64 KiB mixed-page response

| Codec | Engine CPU µs/body | Candidate | Candidate CPU µs/body | CPU reduction |
|---|---:|---|---:|---:|
| gzip | 67.33 | Native zlib on a slice, bounded output reservation | 60.09 | 10.8% |
| gzip | 67.33 | Reused libdeflate with guarded fallback | 59.57 | 11.5% |
| br | 203.12 | Brotli 9.1.1, same 4 KiB input buffer | 96.11 | 52.7% |
| zstd | 28.29 | Reused bulk decoder with bounded fallback | 23.94 | 15.4% |

**Gzip.** On the archived 28,057-byte gzip body, removing the intermediate input buffer alone saved 2.1%. The slice plus a capped ISIZE reservation captured nearly the whole benefit of switching libraries. The two candidates saved 8.9–10.8% and 6.1–12.9%, respectively, in same-run comparisons. The native-zlib candidate is the smaller change to evaluate on the mixed workload. The earlier [whole-engine gzip reservation experiment](../PROFILE-2026-11-15.md) already showed why decoder gains need a fresh workload A/B.

**Brotli.** The version upgrade saved 52.4–54.1% on the page in each individual run. Increasing the v8 input buffer to 32 KiB saved only 0.9% across medians. Brotli 9 is the strongest candidate for workloads receiving br responses. The current mixed HTTPS workload uses gzip for its checked large responses.

**Zstandard.** Reusing a streaming decoder on the slice saved 2.2% on this page. Reused bulk decoding saved 15.0–15.4% in each run. It reserves 128 KiB for this frame with unknown decoded size and can retain a decoder workspace. A load test should measure RSS as well as CPU.

## Sensitivity to body type

CPU reductions against each codec's engine baseline:

| Candidate | 1 KiB page prefix | 64 KiB page | 64 KiB repetitive | 256 KiB high-entropy |
|---|---:|---:|---:|---:|
| gzip slice + reserve | 39.1% | 10.8% | 16.7% | 34.2% |
| gzip libdeflate reuse | 47.8% | 11.5% | 13.4% | 47.3% |
| Brotli 9 | 58.3% | 52.7% | 84.8% | 43.4% |
| zstd bulk reuse | 30.7% | 15.4% | 35.5% | 77.6% |

The timed region covers decoder CPU and per-response output allocation. These percentages do not measure total client CPU at 4,000 RPS. The experimental decoders live in the standalone probe. Five probe compatibility tests and four existing engine decoder tests passed.

[Reproduction and method descriptions](README.md) · [All run medians and encoded sizes](results/2026-11-17/summary.csv) · [Individual batch CPU samples](results/2026-11-17/rounds.csv)
