# k6 vs BreakTest: local HTTPS at 1,000 RPS

Measured on 11 November 2026, Apple M4 Pro (14 logical CPUs, 48 GiB RAM), macOS arm64.

**Result:** BreakTest used 64.7% less client CPU per request (2.83× fewer CPU-seconds per request) in this workload.

| Median of three 30-second runs | BreakTest Rust | k6 |
|---|---:|---:|
| Achieved requests/s | 998.52 | 995.97 |
| Client CPU (% of one core) | 4.23 | 11.94 |
| Client CPU µs/request | 42.55 | 120.48 |
| Process CPU seconds | 1.277 | 3.600 |
| Peak RSS MiB | 8.84 | 43.52 |
| HTTP errors | 0 | 0 |

## Workload and controls

- Exactly 1 VU, 4 named groups/transactions, 10 sequential GETs per group (40 per iteration). The measurements in this file ran the former YAML plan; the runner now runs the equivalent TypeScript project, so rerun before comparing new numbers with them.
- Local Rust mock server bound only to `127.0.0.1:18443`, TLS and HTTP/1.1 only, keep-alive, fixed 256-byte response. One persistent client TLS connection per run was verified by server counters.
- Both clients drain/discard response bodies, retain normal response timing/transaction metrics, and have no DB/CSV/external metrics sink. k6 usage reporting is disabled.
- Runtime budget: BreakTest `--workers 1`; k6 `GOMAXPROCS=1`. This is not CPU affinity. The mock is a separate, single-thread async process.
- Self-signed localhost TLS certificates are accepted by both clients for this benchmark only.
- Closed-loop pacing targets 25 iterations/s × 40 requests = 1,000 RPS. Two 5-second calibration runs per tool compensate for timer wake-up granularity; calibrated pacing is then fixed across all measurements.
- Calibrated cycles: BreakTest 37.7378 ms; k6 38.7029 ms. Different settings are intentional to compare CPU at the same achieved rate, rather than at different rates caused by timer quantization.
- Measured order: BreakTest, k6, k6, BreakTest, BreakTest, k6. Calibration runs are excluded from the medians.
- Client CPU = OS `wait4` process user + system CPU time, including all threads, startup and shutdown. CPU % = CPU seconds / whole-process wall seconds × 100; **100% means one fully occupied core**, not the whole 14-core machine.
- RPS comes from each engine’s active-run summary. All 40 route counters on the mock server independently match client request totals, with no route missing.
- CPU/request is the more robust comparison because it normalizes the small RPS and startup-duration differences.

## Individual measured runs

| Run | Client | RPS | CPU % one core | CPU µs/request | Requests | Errors |
|---|---|---:|---:|---:|---:|---:|
| measured-1-bt | bt | 998.50 | 4.14 | 41.77 | 29960 | 0 |
| measured-1-k6 | k6 | 995.98 | 11.94 | 120.48 | 29880 | 0 |
| measured-2-k6 | k6 | 995.97 | 11.87 | 119.40 | 29880 | 0 |
| measured-2-bt | bt | 998.52 | 4.24 | 42.69 | 29960 | 0 |
| measured-3-bt | bt | 999.90 | 4.23 | 42.55 | 30000 | 0 |
| measured-3-k6 | k6 | 995.95 | 12.22 | 123.23 | 29880 | 0 |

## Reproduce

```bash
cargo build --release -p bt-cli
cargo build --release -p bt-engine --example mock_https
python3 benches/k6-https/run.py --out /tmp/bt-k6-comparison --seconds 30 --repeats 3
```

The output directory must not already exist. k6 must be on PATH. The runner starts and stops its mock server and makes no requests to external test targets.
Versions: `k6 v2.3.0 (commit/devel, go1.27.1, darwin/arm64)`; `rustc 1.98.1 (48a229cea 2026-09-01) (Homebrew)`.

## Evidence and limits

- [Raw run records](results/2026-11-11/runs.json), [summary](results/2026-11-11/summary.json), [metadata](results/2026-11-11/metadata.json), and [binary/input SHA-256 hashes](results/2026-11-11/sha256.json). Per-run plans, stdout, stderr and k6 summaries are beside them.
- [k6 script](k6.js), [BreakTest TypeScript project](project/breaktest.config.ts), [runner](run.py), [mock source](../../crates/bt-engine/examples/mock_https.rs).
- This is a point-in-time test on an interactive developer machine, not an isolated lab or a maximum-throughput benchmark. It does not establish scalability or performance with complex JavaScript, large bodies, remote networks or other VU counts.
- Both use HTTP/1.1 intentionally; this is not a comparison of different negotiated HTTP versions.
- The BreakTest binary is a release build from the current dirty worktree; recorded hashes identify the exact measured artifacts.
- k6 setup follows its [constant-VU executor](https://grafana.com/docs/k6/latest/using-k6/scenarios/executors/constant-vus/) and [response-body discard options](https://grafana.com/docs/k6/latest/using-k6/k6-options/reference/#discard-response-bodies).
