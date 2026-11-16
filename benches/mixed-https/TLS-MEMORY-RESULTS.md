# Idle TLS buffer memory optimization

16 November 2026. Follow-up to [the TLS/read-buffer CPU optimization](TLS-IO-RESULTS.md). The before binary includes that optimization. Both binaries use **14 workers, 4,000 users, 40,000 HTTP/1.1 TLS connections, and ten-way parallel assets**. No response cache or reduction in parallelism.

## Allocation finding

A separate run with macOS `MallocStackLogging=1` captured `heap --showSizes`, `malloc_history -allBySize`, and `vmmap -summary` around 65 seconds. It retained 40,000 allocations attributed to rustls's `DeframerVecBuffer`, totaling **1,401,614,336 bytes (1,336.7 MiB)**. These encrypted-input buffers dominated the live allocation stacks. The trace included many 48 KiB allocator-sized blocks from buffer growth.

These are instrumented live-allocation figures, not normal-process RSS. Stack logging changes allocation overhead and behavior; snapshot tools also perturb execution. The allocation run is excluded from performance medians. Its 449,579 requests completed with zero HTTP/audit errors, exact client/server counts and 40,000 client connections.

rustls 0.23.46 normally shrinks an empty deframer buffer when preparing its **next** read. The engine previously put a completed HTTP/1.1 connection back into its pool before that next read. This left its last large allocation resident throughout think time, multiplied by 40,000 connections.

## Change and behavior

Before pooling a reusable HTTP/1.1 TLS connection, call the existing `read_tls` API with a reader that returns `WouldBlock` without reading any bytes. This triggers rustls's normal read preparation and buffer shrinking. It does not touch the socket, mark EOF, close the session, alter TLS verification, or discard a partial TLS record. Plaintext remains owned by rustls until consumed. Non-reusable connections and the HTTP/2 and HTTP/3 paths are unchanged.

This is a best-effort memory hint based on the installed rustls version's buffer management. It uses no private layout access, unsafe code, dependency fork, changed TLS record limit or gzip cache. A future rustls version could stop shrinking here without changing I/O correctness, so the memory effect should be rechecked on upgrades. The 4 KiB target empty-buffer size (which may occupy a larger allocator block) and the rest of the session state remain.

**110 targeted tests passed**, including new TLS 1.2/1.3 cases with split record headers/bodies, pending plaintext, repeated idle preparation, subsequent reads and TLS 1.3 key updates. Existing fragmented-response, upload, gzip, clean/unclean EOF, keep/discard/keep-on-error, HTTP/2/HTTP/3, retry and end-to-end tests passed.

## Uninstrumented comparison

Three runs per binary, alternating before/after, after/before, before/after. Same page plan and payloads, 115 seconds scheduled, 26-second ramp, 52-second measured full-user window, about 4,000 RPS, and a 35-second cooldown between runs. 100% CPU is one core. CPU and RSS refer to the client process; the mock is separate. Peak RSS is the operating-system high-water mark. Allocation logging is disabled in these timing runs.

**Keep the change: average RSS fell 58.1%, steady-window RSS fell 59.9%, and peak RSS fell 58.0%.** Connection count, parallelism, worker count and achieved throughput were preserved.

| Median of three runs | Before | After |
| --- | ---: | ---: |
| Average RSS during load, MiB | 966.0 | **404.9** |
| Average RSS in steady window, MiB | 1,105.5 | **443.6** |
| Peak RSS, MiB | 1,150.2 | **483.4** |
| Steady requests/s | 4,002 | 4,009 |
| Steady CPU | 24.88% | 24.39% |
| Average CPU during load | 28.48% | 28.19% |
| Peak CPU | 48.32% | 46.75% |
| CPU µs/request, full run | 75.07 | 74.45 |
| CPU µs/request, steady | 62.12 | 60.85 |
| Client TLS connections | 40,000 | 40,000 |
| Client workers | 14 | 14 |

| Pair (execution order) | Before average RSS | After average RSS | Reduction |
| --- | ---: | ---: | ---: |
| 1 (before → after) | 1,003.8 MiB | 397.2 MiB | 60.4% |
| 2 (after → before) | 937.1 MiB | 404.9 MiB | 56.8% |
| 3 (before → after) | 966.0 MiB | 406.5 MiB | 57.9% |

All **2,720,458 requests** across the six timing runs passed, with zero HTTP/audit errors, exact client/server counts, 4,000 audited users and 40,000 client connections per run. No throughput warnings. Plan and payload hashes match across all six runs. No system sleep overlapped them and system-wide swap-outs did not increase. Swap-ins ranged from 76–6,020 pages per run (16 KiB pages); other desktop applications were active.

Steady CPU was lower in all pairs, with a 2.0% reduction in the three-run median. The last pair showed a larger CPU difference than the others; do not interpret these desktop measurements as an exact universal CPU improvement. The strong, consistent result is the memory reduction without a measured throughput or CPU penalty. Only BreakTest was rerun; the other-engine results remain in the earlier five-engine comparison.

The steady-window RSS difference is about 662 MiB, or roughly 17 KiB per connection in aggregate. This is an RSS comparison, not an exact TLS object size: it includes allocator and other process effects. Allocation profiles separately identify the affected buffers.

## Allocation confirmation after the change

The matching instrumented capture still found **40,000 live deframer buffers**, but their total allocation size fell from **1,336.7 MiB to 214.8 MiB**, an **83.9% reduction**. Most of the large retained allocations were replaced by 5–10 KiB allocator-sized blocks. The separate heap snapshots fell from approximately 1,619 MiB to 498 MiB of live malloc blocks; these figures include logging/allocator effects and are not the normal RSS values in the timing table.

The after capture completed 453,778 requests with zero HTTP/audit errors, exact client/server counts and all 40,000 client connections. Neither allocation capture overlapped system sleep. This verifies the intended allocation reduction rather than attributing the RSS difference solely to compression or paging. The remaining memory includes TLS session/key state, the smaller input buffers, socket/runtime registrations, connection pools, metrics and scripts; this change does not attempt to remove those.

- [After allocation summary](profiles/2026-11-16-tls-memory-after/allocation-summary.json)
- [After allocation stacks](profiles/2026-11-16-tls-memory-after/allocations.txt)
- [After heap sizes](profiles/2026-11-16-tls-memory-after/heap.txt)
- [After profile validation](profiles/2026-11-16-tls-memory-after/validation.json)
- [Both allocation captures: validation and sleep audit](profiles/tls-memory-development/profile-audit.json)

## Evidence

- [Isolated change](profiles/tls-memory-development/change.patch)
- [Binary/source hashes](profiles/tls-memory-development/hashes.json)
- [Test log](profiles/tls-memory-development/tests.log)
- [Before allocation summary](profiles/2026-11-16-tls-memory-before/allocation-summary.json)
- [Before allocation stacks](profiles/2026-11-16-tls-memory-before/allocations.txt)
- [Before heap sizes](profiles/2026-11-16-tls-memory-before/heap.txt)
- [Before allocation run validation](profiles/2026-11-16-tls-memory-before/validation.json)
- [Paired analysis](results/2026-11-16-tls-memory-ab/analysis.json)
- [Validation and power audit](results/2026-11-16-tls-memory-ab/audit.json)
- [Timing runs](results/2026-11-16-tls-memory-ab/runs.json)
