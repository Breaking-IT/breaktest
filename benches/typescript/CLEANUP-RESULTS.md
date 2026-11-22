# Pre-release cleanup: paired comparison against main — 2026-11-21/22

The cleanup on branch `claude/remove-browser-studio` removed the browser Studio, the YAML-era
code, the unreachable HTTP/2 and HTTP/1.1 paths and the old spellings, split the plan model,
gave the engine a result sink and typed errors, and moved saved runs to `bt-results`. These
runs check whether it costs CPU or memory.

Both binaries are release builds measured with `run.py` and `cheap.py` in alternating pairs,
against the same `mock_https` / `bench_target` servers (built from the baseline). Baseline is
main before the cleanup, **275cb27d**. Machine: Apple M4 Pro, macOS ARM64. Every measured run
completed the same work with zero request and script errors.

## Final: 9f14d17c, five pairs (quiet host)

| Case | CPU/request | Average RSS | Peak RSS |
|---|---:|---:|---:|
| Mixed HTTPS/HTTP2, 4,000 users | 102.77 → 103.79 µs (+1.0%) | 571.97 → 580.60 MiB (+1.5%) | 612.02 → 624.61 MiB (+2.1%) |
| Native only | 31.31 → 32.54 µs (+3.9%) | 92.77 → 96.41 MiB (+3.9%) | 109.38 → 111.67 MiB (+2.1%) |
| Status-only after hook | 33.34 → 33.98 µs (+1.9%) | 98.92 → 101.85 MiB (+3.0%) | 110.31 → 114.94 MiB (+4.2%) |
| Retained text read | 34.29 → 35.74 µs (+4.2%) | 111.53 → 114.62 MiB (+2.8%) | 126.22 → 129.45 MiB (+2.6%) |
| Unpaced, 64 users | 18.04 → 19.43 µs (+7.7%) | 104.33 → 116.22 MiB (+11.4%) | 195.30 → 187.70 MiB (−3.9%) |
| Startup (20 runs each) | +2.3% | | |

Medians; relative change is `100 * (current / baseline - 1)`.

- **Mixed** shows a small real regression: all five pairs are +0.8% to +1.9% CPU, and the CPU
  ranges do not overlap (101.8–102.9 vs 103.4–104.7 µs).
- **Cheap cases** lean +2–4% CPU and +3–4% memory but are noisier: two "retained text read"
  pairs were disturbed (one current run at 83 µs), and the unpaced case varies widely.
- The release profile and binary size did not change. The cause is not identified; the
  owner accepted the cost for now. A bisect would start between c19905d2 (removing the dead
  HTTP paths) and 0a828c6f (the engine sink).

[Mixed](results/2026-11-22-cleanup-final-mixed/comparison.json) ·
[cheap](results/2026-11-22-cleanup-final-cheap/comparison.json)

## Interim: 6b46c389, three pairs (busy host)

Measured after the HTTP-path cleanup and the bt-codegen split, with Time Machine and media
analysis using about four cores. Mixed CPU −4.0% (one pair moved by background load for both
binaries), average RSS +2.8%; cheap cases +2.3% to +4.7% CPU. Superseded by the final run.

[Mixed](results/2026-11-21-cleanup-step5-mixed/comparison.json) ·
[cheap](results/2026-11-21-cleanup-step5-cheap/comparison.json)

The per-run local result stores (`results/` in each run folder) are not kept, as in earlier
result sets; source archives and payloads are ignored by `.gitignore`.
