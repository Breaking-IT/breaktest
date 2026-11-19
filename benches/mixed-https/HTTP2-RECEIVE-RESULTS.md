# HTTP/2 receive read-ahead at 4,000 VUs

17 November 2026, Apple M4 Pro, macOS arm64. The candidate reduced socket calls by 55% and added 8.32 GiB of observed memory copies per 52-second window. Five alternating release-build pairs showed no consistent CPU saving. The candidate is preserved as an experimental patch.

## CPU and throughput

| Median across five runs per binary | Baseline | Read-ahead |
|---|---:|---:|
| Steady requests/s | 3,999.86 | 3,999.87 |
| Steady client CPU, % of one core | 30.11 | 32.04 |
| Steady client CPU, µs/request | 75.27 | 80.10 |
| Full-run client CPU, µs/request | 77.17 | 81.75 |
| Average RSS after ramp, MiB | 556.45 | 557.82 |
| Peak RSS, MiB | 602.22 | 611.05 |

| Pair | Order | Baseline steady µs/request | Read-ahead steady µs/request | Change |
|---|---|---:|---:|---:|
| 1 | Baseline first | 85.88 | 67.40 | −21.5% |
| 2 | Read-ahead first | 75.27 | 80.10 | +6.4% |
| 3 | Baseline first | 84.82 | 85.20 | +0.4% |
| 4 | Read-ahead first | 71.86 | 71.00 | −1.2% |
| 5 | Baseline first | 72.72 | 80.86 | +11.2% |

The ratio of the two steady medians gives a 6.4% increase. The median of the five individual paired changes is +0.45%. Run order, background work and macOS scheduling on this interactive desktop limit the precision of a small effect. The largest increase in median route p99 was 1.94 ms for T1-asset05.

## Socket reads and memory copies

One separately instrumented run per binary counted 52 seconds of steady activity. TLS reads normally go directly into rustls's requested buffer. After HTTP/2 negotiation, the candidate used a vectored socket read to fill that buffer and place any immediate surplus in a 64 KiB worker-pooled buffer. Subsequent rustls reads consumed the surplus. The implementation retained the original handshake, HTTP/1.1 fallback, TLS validation and HTTP/2 multiplexing.

| Counter, seconds 55–107 | Baseline | Read-ahead |
|---|---:|---:|
| Socket calls observed | 752,881 | 341,573 |
| Reads returning data | 752,881 | 256,178 |
| KiB per successful read | 8.71 | 25.60 |
| GiB received | 6.254 | 6.255 |
| GiB copied at observed executable call sites | 24.94 | 33.26 |
| rustls plaintext queue, GiB | 6.24 | 6.24 |
| tokio-rustls plaintext delivery, GiB | 6.24 | 6.24 |
| Copies attributed directly to rustls packet processing, GiB | 5.39 | 8.49 |
| Read-ahead spill delivery, GiB | — | 5.22 |

The baseline received at most 4 KiB in 388,562 calls. The candidate returned data in 66% fewer calls and recorded 85,395 would-block results. The extra copying explains a concrete cost of batching and helps account for the absence of a reliable end-to-end win. Its precise CPU contribution was not isolated. The two full-volume plaintext copies remain the next targets for a lower-copy design.

The macOS probe intercepts recv, readv, recvmsg, memcpy and memmove and records return addresses in the client executable. Copy counts exclude inlined copies, allocator-internal moves and calls from shared libraries. They measure bytes passed to these functions. The CPU A/B used ordinary release binaries without the probe.

## Reproduction and validation

Both binaries used source revision `ff7dd37dc2a323ef15f5f516e8961bfeb981c5e8` and the same HTTP/2-capable working-tree fixture. The candidate differed by the attached transport patch. The counter candidate was built before a formatting and equivalent empty-range-check cleanup. The evidence includes separate binary hashes.

The TypeScript mixed-page harness used four workers, 4,000 users, a 26-second ramp and pacing cycle, a 115-second scheduled run, and ten parallel assets per page. One warmup per binary was excluded. Five measured pairs alternated order, with three seconds between runs against a freshly started fixture. Steady rates use differences between the client ticks nearest seconds 55 and 107. Process CPU time was linearly interpolated between adjacent resource samples at those ticks. Full-run CPU comes from wait4 and includes shutdown.

All ten measured runs held 4,000 active users throughout the steady window and matched client and server counts. Across 4,537,117 HTTP/2 requests there were zero HTTP, script or server-audit errors. Every run used exactly 4,000 data connections and hit all 26 routes. Sixteen focused HTTP tests passed. A separate single-user run with 100 ms of asset latency verified two full iterations, 52 requests, one TLS data connection and ten overlapping assets.

Use the baseline revision and apply the candidate patch to a separate checkout. Build each CLI with `cargo build --release -p bt-cli`. The samples archive contains the measured fixture source under `fixture/mock_https.rs`. Build it as the bt-engine release example `mock_https`. Run the following from the repository root with paths to the three built binaries.

```sh
python3 benches/typescript/run.py --out /tmp/h2-receive-ab \
  --baseline "$BASELINE_BT" --baseline-revision ff7dd37 \
  --binary "$CANDIDATE_BT" --server "$H2_FIXTURE" \
  --users 4000 --workers 4 --seconds 115 --ramp 26 --pairs 5 --cooldown 3
```

For counters, build the probe with `clang -O2 -fno-builtin -dynamiclib count.c -o count.dylib`. Wrap each client with a script that sets `DYLD_INSERT_LIBRARIES` to the absolute dylib path and `BT_RX_DIR` to an existing output directory, then execs the release client with its original arguments. Use one 109-second measured run per binary, an eight-second excluded warmup and the same workload. Resolve the TSV addresses against that exact binary. The probe measures seconds 55–107 from process startup.

[Candidate patch](results/2026-11-17-h2-read-ahead/read-ahead.patch) · [Raw CPU samples, ticks, audit records, counters and tests](results/2026-11-17-h2-read-ahead/samples.tar.gz) · [Per-run metrics, copy call sites and hashes](results/2026-11-17-h2-read-ahead/summary.json) · [macOS counter source](results/2026-11-17-h2-read-ahead/count.c)
