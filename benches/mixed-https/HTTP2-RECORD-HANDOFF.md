# Removing a plaintext copy on multiplexed HTTP/2 connections

17 November 2026. An experimental rustls record handoff removed 6.24 GiB of plaintext copying during a 52-second plateau. Total observed memory copying fell 23.3%. At 4,000 VUs and approximately 4,000 RPS, median steady client CPU was effectively identical across five alternating A/B pairs. The implementation is preserved as reproducible patches. The production build continues to use registry rustls.

## Verified copy reduction

After ALPN negotiates HTTP/2 on the multiplexed client, BreakTest opts into transferring the decrypted TLS record allocation to rustls's plaintext queue. The existing rustls state machine authenticates and accepts the record before the queue exposes its payload range. Unconsumed ciphertext moves to the next input buffer. A bounded thread-local spare recycles allocations. Tokio-rustls delivers plaintext to the existing Hyper/h2 decoder as before. The experiment does not include the [earlier socket read-ahead candidate](HTTP2-RECEIVE-RESULTS.md).

| In 52 seconds, separately instrumented | Baseline | Handoff |
|---|---:|---:|
| GiB received over the socket | 6.254 | 6.254 |
| GiB copied into the rustls plaintext queue | 6.237 | 0 |
| GiB copied by tokio-rustls to its consumer | 6.237 | 6.237 |
| GiB copied at all observed executable call sites | 25.034 | 19.210 |
| Socket read calls | 762,904 | 815,679 |

The net reduction was 5.824 GiB, or 114.7 MiB/s. The candidate also made 6.9% more socket read calls in these two captures. These measurements establish byte movement. They do not isolate the CPU costs of allocation recycling, handling the unread ciphertext suffix, or the change in socket calls. The counter covers executable calls to memcpy and memmove. Inlined copies, memory initialization, and library-internal moves are outside its scope. Timing runs had no counter loaded.

## End-to-end CPU

| Median of five uninstrumented runs per binary | Baseline | Handoff |
|---|---:|---:|
| Steady RPS | 3,999.78 | 3,999.83 |
| Steady CPU, µs/request | 85.122 | 85.115 |
| Steady process CPU, % of one core | 34.049 | 34.045 |
| Full-run CPU, µs/request | 90.762 | 90.853 |
| Average RSS after ramp, MiB | 545.55 | 545.13 |
| Peak RSS, MiB | 607.77 | 598.58 |

| Pair | Order | Baseline steady µs/request | Handoff steady µs/request | Change |
|---|---|---:|---:|---:|
| 1 | Baseline first | 85.122 | 85.115 | −0.01% |
| 2 | Handoff first | 94.219 | 89.257 | −5.27% |
| 3 | Baseline first | 92.144 | 91.980 | −0.18% |
| 4 | Handoff first | 68.525 | 70.330 | +2.63% |
| 5 | Baseline first | 69.395 | 78.256 | +12.77% |

The difference between steady medians was −0.008%, and the full-run difference was +0.10%. An effect this small is unresolved on this interactive M4 Pro. Comparing median p99 by route, the largest increase was 0.188 ms on T1-large.

## Method and checks

Both release binaries used BreakTest revision `2d38e92343c9d9f548ad9e1189ef74ac002cebed` and the same HTTP/2 fixture. The candidate uses a locally patched rustls 0.23.46. The active mixed TypeScript flow, HTTP/2 transport, per-user connections, ten parallel assets per page, checks and response policy were the same in both runs of each pair.

The harness used four workers, a 26-second ramp and pacing cycle, a 115-second schedule, and three seconds between runs. One warmup per binary was excluded. Steady RPS uses the client ticks nearest seconds 55 and 107. CPU time was interpolated between adjacent process samples at those ticks. Full-run CPU uses wait4 user plus system time and includes teardown. Client CPU excludes the fixture.

All ten measured runs had 4,000 active VUs at every steady tick. All 4,537,325 requests used HTTP/2, matched server counts and produced zero HTTP, script and server-audit errors. Each run hit all 26 routes on 4,000 TLS data connections. A separate one-user run with 100 ms of asset latency completed 52 requests on one connection with ten overlapping assets.

All 57 bt-engine library tests passed. The handoff test exercises TLS 1.2 and 1.3, fragmented input, partial reads, record ordering, clean EOF, corrupted ciphertext, and a TLS 1.3 key update. These are focused engine tests for the experiment. A patched cryptographic dependency would require its own upstream review before production use.

## Reproducing the experiment

1. Build a baseline release CLI at the recorded revision and save the binary. Build the fixture from `fixture/mock_https.rs` in the samples archive using the bt-engine example target.
2. In a separate checkout of that revision, copy the published rustls 0.23.46 crate into `vendor/rustls`. The summary records its registry checksum. Apply the rustls patch from that crate directory, and the BreakTest patch from the workspace root. Run `cargo test --release -p bt-engine --lib` and build the candidate with `cargo build --release -p bt-cli`.
3. For copy counts, use the [macOS probe](results/2026-11-17-h2-read-ahead/count.c) with the [client-only instrumentation procedure](HTTP2-RECEIVE-RESULTS.md). Measure each binary separately using one 109-second run, an eight-second warmup and the same 55–107 s window.
4. For CPU, run the following with absolute paths to the ordinary release binaries.

```sh
python3 benches/typescript/run.py --out /tmp/h2-record-handoff-ab \
  --baseline "$BASELINE_BT" --baseline-revision 2d38e92 \
  --binary "$HANDOFF_BT" --server "$H2_FIXTURE" \
  --users 4000 --workers 4 --seconds 115 --ramp 26 --pairs 5 --cooldown 3
```

[Per-run results, copy counters and hashes](results/2026-11-17-h2-record-handoff/summary.json) · [Raw samples, caller counts, fixture and tests](results/2026-11-17-h2-record-handoff/samples.tar.gz) · [rustls patch](results/2026-11-17-h2-record-handoff/rustls-0.23.46.patch) · [BreakTest opt-in and test patch](results/2026-11-17-h2-record-handoff/breaktest.patch)
