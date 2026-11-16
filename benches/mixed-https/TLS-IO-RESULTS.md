# TLS/read-buffer optimization and memory control

Follow-up: [Idle TLS buffer memory A/B](TLS-MEMORY-RESULTS.md) — 58% lower average RSS with all 40,000 connections, ten-way parallelism and 14 workers retained.

16 November 2026. Same 4,000-user parallel page workload as [the five-engine comparison](RESULTS.md), with 14 workers unchanged. No decoded-response cache.

## Changes

- Parse rustls authenticated plaintext through `BufRead::fill_buf` / `consume`, removing the intermediate plaintext-buffer copy. The network-to-rustls copy and rustls internal buffering remain.
- Increase the worker-shared network buffer from 32 to 64 KiB, allowing more available ciphertext per socket read. This is not a 64 KiB allocation per connection. The old TLS receive path borrowed two 32 KiB buffers; the new path borrows one 64 KiB buffer.
- Forward rustls vectored writes to Tokio's nonblocking vectored socket write. Existing partial-write and WouldBlock handling remains.

Gzip decoding, TLS verification, HTTP framing, response retention, retry policy and worker count are unchanged. No response contents are memoized. An additional regression test sends a large binary upload and fragmented TLS responses, checks gzip/plain/chunked/close-delimited bodies, keep/discard/keep-on-error policies, connection reuse and clean/unclean EOF. The targeted engine, HTTP/2, HTTP/3, retry, extraction/assertion and end-to-end tests passed (109 tests).

## Before/after method

Three runs per binary, interleaved before/after, after/before, before/after. Each run schedules 115 seconds with a 26-second ramp and measures a 52-second full-user window, approximately seconds 55–107 after the first request. Target 4,000 RPS; 26 requests per paced iteration; ten-way parallel assets and 40,000 client TLS connections. A 35-second cooldown separates runs. Timing runs are uninstrumented. 100% CPU means one core.

**Median steady CPU fell 3.1%, and steady CPU per request fell 3.3%.** Keep the optimization: all three pairs improved, although the gain is modest.

| Median of three runs | Before | After |
| --- | ---: | ---: |
| Steady requests/s | 3,994 | 4,001 |
| Steady CPU, 52 s | 25.03% | 24.26% |
| Average CPU during load | 28.47% | 27.63% |
| Peak CPU | 44.88% | 43.63% |
| CPU µs/request, full run | 74.87 | 72.49 |
| CPU µs/request, steady | 62.68 | 60.64 |
| Average RSS, MiB | 1,084.8 | 1,066.8 |
| Peak RSS, MiB | 1,244.1 | 1,248.8 |

| Pair (execution order) | Before steady CPU | After steady CPU | Reduction |
| --- | ---: | ---: | ---: |
| 1 (before → after) | 25.03% | 23.78% | 5.0% |
| 2 (after → before) | 24.94% | 24.26% | 2.7% |
| 3 (before → after) | 25.19% | 24.62% | 2.2% |

All six runs passed: **2,720,484 requests**, zero HTTP/audit errors, exact client/server counts, 4,000 audited users and 40,000 client connections per run. No throughput warnings. Workload/payload hashes match across all runs. No sleep overlapped them. System-wide swap-outs stayed unchanged; swap-ins ranged from 416–3,254 pages per run (16 KiB pages), with other desktop applications active. These are local desktop measurements, not confidence intervals or evidence of an exact universal gain. RSS is effectively unchanged; the small average difference and slight peak increase do not establish a memory optimization.

The changes were measured together, so the timing results do not isolate the contribution of each change. Other engines were not rerun for this A/B; their earlier comparison remains separately dated.

## Why memory increased

RPS and VU count did not capture the biggest workload change: the original sequential workload used about 4,000 TLS connections; the parallel page opens 40,000, ten per user. Each live connection owns TLS/session and connection-pool state, including rustls buffers. BreakTest's outer read buffers are shared per worker, but that does not make the entire TLS connection buffer-free.

A diagnostic run of the **before** binary retained the same 26 requests, bodies, scripts, 4,000 users and pacing, but set both asset parallelism and the per-host connection cap to one. It sustained **4,000 RPS**, used **4,000 connections**, and averaged **203.7 MiB** RSS with a **234.0 MiB** peak. All 451,620 requests matched the server, with zero HTTP/audit errors. The previous ten-way parallel comparison averaged **1,109 MiB**, peaking at **1,254 MiB**. The older six-request sequential workload averaged 161 MiB and peaked at 174 MiB.

This control strongly implicates connection fan-out and its associated concurrency/allocator state as the dominant increase. It is not a heap census and does not assign an exact byte cost to each TLS connection. Both concurrency and connection count changed in the control. The smaller remaining difference from the older six-request workload has not been individually attributed.

Unused asset bodies are still drained without gzip decoding. TLS must decrypt every HTTPS response, including discarded content. Less gzip work therefore does not remove the memory needed to keep ten connections per user alive. Reducing connection concurrency would reduce memory, but changes this benchmark's requested parallel workload and is not part of the production optimization.

## Follow-up profile

A separate 52-second Time Profiler capture collected 14,855 running samples. It completed 450,320 requests with zero HTTP/audit errors, exact client/server counts, 4,000 audited users and 40,000 client TLS connections. No system sleep overlapped the profile or the serial memory control.

The `ChunkVecBuffer::read` plaintext-copy stack present in the prior profile (247 ms of sampled weight) has no samples in the new copy stacks. Total `memmove` self-time fell from 7.7% to 6.1% of samples. Socket/event-loop work remains 26.5%, TLS/crypto 21.7%, gzip 19.5%, and other HTTP/runtime/system work 27.9%. The former `__sendto` send cost now appears under `writev`; this is not elimination of the send syscall cost. The analysis script now recognizes vectored-write leaf frames as I/O rather than attributing them to their TLS callers.

These profile shares corroborate the removed copy but are not an independent estimate of A/B savings. The profile runs were instrumented and taken at different times. The remaining network-to-rustls and internal plaintext copies, AES-GCM work and allocation costs are still visible. No further behavior-changing tuning was included.

- [Profile analysis](profiles/2026-11-16-tls-io/analysis.json)
- [Copy stacks](profiles/2026-11-16-tls-io/copy-stacks.json)
- [Profile validation](profiles/2026-11-16-tls-io/validation.json)
- [Profile and control power audit](profiles/2026-11-16-tls-io/sleep-audit.json)

## Evidence

- [A/B timing runs](results/2026-11-16-tls-io-ab/runs.json)
- [Validation, power and workload audit](results/2026-11-16-tls-io-ab/audit.json)
- [Paired analysis](results/2026-11-16-tls-io-ab/analysis.json)
- [A/B medians](results/2026-11-16-tls-io-ab/summary.json)
- [Serial control](results/2026-11-16-tls-serial-control/runs.json)
- [Serial control plan](results/2026-11-16-tls-serial-control/source-plan.yaml)
- [Change and test evidence](profiles/tls-io-development/change.patch)
- [Binary/source hashes](profiles/tls-io-development/hashes.json)
