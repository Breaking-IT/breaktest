# Releasing the HTTP/2 frame reader's idle buffer

This experiment compares the selected HTTP integration (`f73daad0`) with the same source plus one change to the vendored h2 reader (`84ea7b92`). The branch `codex/h2-idle-read-buffer` also contains the fragmented PING regression test (`dbb26ac9`). The executable revisions are recorded in the paired harness metadata.

The client checks its frame buffer when the connection task is about to park after flushing. With zero active streams and zero unread bytes it drops the buffer. The decoder, partial frame bytes, continuation state, transport and flow-control settings stay intact. The next read grows a buffer on demand.

## Live memory

One symbol-retaining build of each revision ran the mixed TLS HTTP/2 fixture for 140 seconds on the same macOS arm64 host. Both runs used four workers, reached all 4,000 users, and passed the protocol, request-count and error audits. Memory tools sampled from second 65. Separate uninstrumented release runs provide the CPU and p99 comparisons below.

| Snapshot metric | Baseline | Candidate | Difference |
|---|---:|---:|---:|
| Live malloc from allocation stacks | 246.6 MiB | 206.5 MiB | −40.1 MiB |
| Live allocations with BytesMut::reserve_inner under the h2 connection driver | 44.36 MiB | 1.22 MiB | −43.14 MiB |
| Instrumented process RSS at the snapshot | 402.2 MiB | 371.2 MiB | −30.9 MiB |

On the baseline, 43.14 MiB of the 44.36 MiB also had a named length-delimited decoder on the stack. The candidate had no such separately named site. The broader, same-rule comparison across both binaries avoids treating an absent symbol as evidence of zero live bytes. Net live malloc fell about 10.3 KiB per configured user. These are point-in-time measurements, and the allocator can keep freed pages resident.

The raw allocation and heap captures are in [baseline](results/2026-12-04-h2-idle-buffer-base/live-sites.json) and [candidate](results/2026-12-04-h2-idle-buffer-candidate/live-sites.json).

## Correctness

The engine library and HTTP connection release suites passed 141 tests with one ignored. Coverage includes multiplexed 3 MiB transfers, connection reuse, continuation frames, and queued headers, DATA and trailers. The new test splits an idle PING across its header and payload, polls the connection after each fragment, then verifies that its ACK echoes all eight payload bytes.

## Release-build comparison

Three alternating baseline/candidate pairs ran the mixed HTTP/2 fixture after warmup. Each run used 4,000 users, four workers, a 15-second ramp and a 65-second workload deadline. The six measured runs completed 1,721,629 requests with zero request, script or fixture-audit errors. The last column gives the median of the three within-pair changes.

| Metric | Baseline median | Candidate median | Paired median (range) |
|---|---:|---:|---:|
| Average plateau RSS | 357.2 MiB | 319.1 MiB | −10.43% (−13.29 to −9.60%) |
| Peak RSS | 374.1 MiB | 344.5 MiB | −7.86% (−14.48 to −7.51%) |
| Instructions per request | 412,693 | 413,808 | +0.25% (+0.23 to +0.60%) |
| CPU time per request | 93.07 µs | 93.39 µs | +0.47% (−0.72 to +3.55%) |

The patched build used less resident memory in every pair. Instructions per request rose slightly in every pair. CPU time varied within the host's historical 2–4% noise range. Median request p99 was unchanged for 25 of the 26 request names; T2-asset04 moved from 2 ms to 3 ms. The harness produces whole-millisecond p99 values. [Paired results](results/2026-12-04-h2-idle-buffer-pairs/comparison.json)

## Copy counts

In one instrumented pair, executable-issued libc memcpy and memmove calls averaged 151.35 per request at baseline and 153.48 with the patch (+1.41%). Bytes copied averaged 138,502 and 136,278 per request respectively (-1.61%). Both runs passed the fixture audit. The counters omit compiler-inlined and library-internal copies. [Copy counts](results/2026-12-04-h2-idle-buffer-copies/copy-summary.json)

Keep the change for its consistent memory savings on this 4,000-user macOS arm64 workload. The timing runs show a small instruction cost and no clear CPU-time gain.
