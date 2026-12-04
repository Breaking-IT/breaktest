# HTTP request path follow-up

Local macOS arm64 measurements, 4 December 2026. The PR numbers refer to Breaking-IT/breaktest-rs.

## Outcome

The proposed integration is `codex/http-path-integration` at `f73daad0`. It includes #80, the request-path work from #89, dynamic URL reuse, the buffered-upload retry fix and its tests. The #82 read-ahead is omitted. Before adding the follow-ups, the restacked tree was verified byte-for-byte identical in Git to the measured control. The original PR branches remain available for review.

In a direct comparison with `main` at `ca63a402`, the selected engine completed **1,147,796 measured requests across both builds** in two alternating pairs with 4,000 users, zero errors and zero audit mismatches. The engine binary was built at `51990822`. The final commit changes only the FIN-delivery unit test.

| Mixed HTTP/2 metric | main | Selected stack | Paired median change (range) |
|---|---:|---:|---:|
| Instructions per request | 436,931 | 412,042 | −5.69% (−6.11 to −5.28%) |
| CPU time per request | 94.56 µs | 92.55 µs | −2.12% (−2.87 to −1.37%) |
| Average plateau RSS | 395.1 MiB | 359.1 MiB | −9.07% (−10.68 to −7.47%) |
| Peak RSS | 415.8 MiB | 387.9 MiB | −6.70% (−7.94 to −5.46%) |

The instruction-count result is clear. Two pairs and the host's historical 2–4% CPU-time noise limit the CPU-time claim. The RSS result is encouraging, with two pairs and historical RSS variation of roughly 4–12%. Per-request-name p99 medians differed by at most 0.5 ms. The raw comparison is in [final integration results](results/2026-12-04-final-integration/comparison.json).

The selected macOS release suites passed 312 tests with one ignored. Engine formatting and targeted Clippy with warnings denied passed. The new buffered-upload regression failed on the unmodified #89 engine on macOS and passed on the fix. The final FIN probe also passed 50 consecutive macOS runs. The exact final engine and test sources passed 33 targeted Windows tests with one ignored. The validation branch differs from the integration tree only in its workflow file. [Final Windows run](https://github.com/Breaking-IT/breaktest-rs/actions/runs/47409891130)

**Next experiment:** measure whether idle connections can release part of the HTTP/2 frame reader's burst capacity. Start with the live frame-read allocations identified below, preserve frame and flow-control behavior, and compare the memory change alongside copy cost, CPU and p99 latency. For the next CPU-only experiment, isolate the remaining HTTP/2 and HTTP/3 URL-to-URI conversion from URL rebinding.

## Revisions

| Build | Revision | Purpose |
|---|---|---|
| main | `ca63a402` | Direct cumulative baseline. The executable matches the SHA-256 recorded for the original M2 main baseline. |
| control | `e923a7ab` | #89 head with the single #82 read-ahead commit reverted. Includes #80 and all four #89 changes. |
| pr89 | `5ead49cd` | Exact head of #89, including its final lint fix. |
| url | `7587cefc` | #89 plus reuse of the URL resolved when a changing path or query is rebound. |

The three new performance binaries were built with `cargo build --release --locked -p bt-cli`. The control and PR builds have identical source apart from #82. No remote branch was rewritten.

## Live memory at steady load

At 65 seconds into the mixed HTTPS/2 fixture, captured `ps` RSS, `vmmap -summary`, `malloc_history -allBySize` and `heap` on a symbol-retaining build of #89 with malloc stack logging enabled. Each column is a separate run and snapshot. Tools sampled consecutively. The malloc-site classifier assigns each live allocation to the nearest recognizable frame and excludes virtual reservations and thread stacks. An allocation attributed to connection setup can remain alive for the life of a connection.

| MiB | 2,000 users, 4 workers | 4,000 users, 4 workers | 4,000 users, 2 workers |
|---|---:|---:|---:|
| Process RSS at snapshot | 180.5 | 413.3 | 414.5 |
| Live malloc from allocation stacks | 134.5 | 251.9 | 244.0 |
| Engine connection setup | 23.4 | 46.8 | 46.8 |
| HTTP/2 length-delimited frame reads | 24.1 | 46.7 | 43.3 |
| HTTP/2 stream store | 12.6 | 25.2 | 25.2 |
| TLS deframer | 10.1 | 19.8 | 19.7 |
| HTTP/2 send-frame queue | 9.8 | 19.5 | 19.5 |
| Recording histograms | 4.9 | 4.9 | 2.7 |
| V8 malloc subset | 4.3 | 6.0 | 4.0 |

The extra 2,000 users at four workers added about **60 KiB of live malloc per user**. At the single-stack level the largest allocation was the frame decoder's `BytesMut::reserve_inner` (32.3 MiB), followed by stream-store slab growth (23.4 MiB). Connection setup, the connection task and send-queue slab growth tied at 19.5 MiB each. Grouping all stacks for a site gives the larger values in the table. Histograms rose by about 1.1 MiB per additional worker at fixed user count. Two versus four workers is a scaling check only.

A first memory experiment should target retained HTTP/2 frame-read capacity after a burst. Measure the same fixture and check CPU, latency, throughput and large fragmented responses. The roughly 47 MiB attributed to that path is the entire live allocation there. Only some fraction could be recovered. The vendored h2 write-buffer and receive-event changes are already present.

## HTTP/2 CPU profile

Reanalyzed the M3 Time Profiler export on `d5c7bdd6` (16,090 running samples). Grouping by the nearest named h2 frame, excluding stacks with recognized TLS transport work below it, gives 721 samples in connection poll, 395 in stream management, 327 in frame encoding/decoding, 179 in HPACK, 25 in flow control and 195 in other h2 code. These inclusive groups use a different classification from the original 8.5% h2 figure.

The two hottest direct copy instructions under `Connection::poll` accounted for 268 and 29 samples, **1.85%** of all running samples combined. In the exact captured executable, instructions `0x10047d05c` and `0x10047d0d8` copy bytes obtained from `TlsStream::poll_fill_buf` into the frame reader's writable buffer, then call `rustls::Reader::consume`. This identifies the plaintext handoff as the dominant direct copy at this site. It also explains why optimizing the size of the Rust future alone cannot remove that copy.

## Mixed HTTP/2 comparison

Four 4,000-user runs per build after warmup. Four workers, a 15-second ramp and a 65-second workload deadline. Each build ran once in each position and followed each other build once. All **4,590,079 measured requests** passed the fixture's HTTP/2 and result-count audits. Numbers below are medians of within-block changes, with minimum and maximum in parentheses.

| Change | Instructions/request | CPU time/request | Average plateau RSS |
|---|---:|---:|---:|
| Add #82 to the #80 + #89 control | −0.35% (−0.84 to −0.26%) | −0.13% (−2.24 to +16.21%) | −2.42% (−4.55 to +0.86%) |
| main to #80 + #89 control | −5.38% (−5.52 to −5.11%) | −3.49% (−4.20 to −2.20%) | −4.31% (−5.55 to −0.12%) |
| main to published #89 head, including #82 | −5.76% (−6.11 to −5.48%) | −3.51% (−5.21 to +12.05%) | −5.37% (−7.27 to −4.66%) |
| Reuse resolved dynamic URLs on #89 | −1.07% (−1.26 to −0.50%) | −0.69% (−4.78 to +1.11%) | −0.15% (−3.43 to +1.89%) |

The repeatable instruction saving from #82 is small. Its CPU and RSS changes cross zero, and this host's CPU time varied substantially over the session. Omit #82 from the proposed integration. The full mixed CPU reduction target of 15% remains open.

## Protocol coverage and changing URLs

Three alternating pairs per comparison. Each measured process completed 150,016 checked requests with 128 users on a local fixture serving 256-byte replies, using two workers. Exact server request-count deltas matched all CLI summaries. These cases measure repeated use of connections. `engine-revisions.json` next to each run's metadata identifies the engine binaries by SHA-256.

| Workload and comparison | Instructions/request | CPU time/request |
|---|---:|---:|
| HTTPS/1.1, #82 to #89 | −21.11% (−21.38 to −20.96%) | −13.10% (−21.77 to −10.67%) |
| HTTP/3, #82 to #89 | −10.20% (−10.23 to −10.17%) | −4.68% (−6.26 to −4.67%) |
| HTTP/1.1 with a different address per user and iteration, #89 to URL candidate | −5.42% (−5.60 to −5.41%) | −0.23% (−1.92 to +0.39%) |

The HTTP/3 result measures the net effect of #89, including the additional allocation for its boxed exchange. HTTPS/1.1 peak RSS was higher in all three pairs (median +6.48%, range +4.33 to +15.23%). HTTP/3 peak RSS moved +4.56% (−0.40 to +7.75%). These short saturation runs do not establish a steady-state memory improvement.

## Windows and upload correctness

The repository-wide Windows workflow on the #89 head stopped compiling CLI tests at three Unix-only symlink calls in `typescript_cli.rs`. A separate Windows validation branch exercised the engine directly. [Original workflow](https://github.com/Breaking-IT/breaktest-rs/actions/runs/47401950694) · [Isolated #89 tests](https://github.com/Breaking-IT/breaktest-rs/actions/runs/47405174821)

Three new socket tests had assumed a short read clears Tokio readiness on Windows. The portable tests check a live connection on either selector, explicitly clear preexisting readiness before testing an unseen FIN, and retain the immediate short-read assertion on macOS and Linux. A TLS test that binds its server to IPv4 loopback now uses the same address for its client. The idle-close fixture starts its idle timer after its first response.

The Windows server separately recorded two `POST /two` requests across two connections. A body can fit into the kernel send buffer even if the server closes while processing it. The client then saw EOF before the reply and treated the connection as stale, replaying the POST. This retry path predates #89. The fix classifies loss of the reply to a buffered upload as an upload failure so the existing idempotency rule applies. A controlled fixture reads the entire body before closing. It asserts an error and one delivery for POST, and success and two deliveries for PUT. Both the fully read and interrupted upload tests passed on Windows. [Server-side reproduction](https://github.com/Breaking-IT/breaktest-rs/actions/runs/47406894279) · [Verified fix on the #89 stack](https://github.com/Breaking-IT/breaktest-rs/actions/runs/47407463900)

## Why read-ahead increases event-loop traffic

Two instrumented mixed HTTP/2 pairs compared the control and published #89. The same probe counted each actual connection future poll on its worker. A process-local interposer counted kqueue operations. The timing comparisons above use the uninstrumented executables.

| Count per audited request | Control, two runs | With #82, two runs |
|---|---:|---:|
| HTTP/2 connection task polls | 1.71, 1.74 | 2.19, 2.21 |
| All kevent calls | 1.49, 1.51 | 1.84, 1.85 |
| Blocking kevent calls | 1.40, 1.43 | 1.76, 1.77 |
| Readable events returned | 0.94, 0.96 | 1.30, 1.32 |
| Writable events returned | 0.40, 0.40 | 0.40, 0.40 |
| Blocking polls returning no events | 0.23, 0.23 | 0.23, 0.23 |

Extra readable events account for the rise. Registration calls, nonblocking polls and empty waits barely moved. The likely mechanism on macOS is that the larger socket read drains currently available bytes, Tokio clears read readiness on a short read, and a later arrival wakes the connection again. The counts establish the event type and extra task polls. They do not trace an individual arriving packet through that sequence.

## Reproducing the comparisons

From the benchmarks worktree, supply paths to binaries built from the revisions in the table. Use the same fixture executable for every variant. Each output directory must be new.

```sh
python3 benches/typescript/run.py --out "$OUT/four-builds" \
  --variant main ca63a402 "$MAIN_BT" --variant control e923a7ab "$CONTROL_BT" \
  --variant pr89 5ead49cd "$PR89_BT" --variant url 7587cefc "$URL_BT" \
  --binary "$URL_BT" --server "$MOCK_HTTPS" \
  --users 4000 --workers 4 --ramp 15 --seconds 65 --warmup-seconds 35 --pairs 4 --cooldown 1

python3 benches/typescript/cheap.py --out "$OUT/http3" \
  --baseline "$PR82_BT" --baseline-revision d5c7bdd6 --binary "$PR89_BT" --binary-revision 5ead49cd \
  --server "$BENCH_TARGET" --protocol http3 --cases saturation --saturation-users 128 \
  --saturation-requests 150000 --seconds 10 --pairs 3 --cooldown 1 --startup-runs 0
```

For TLS HTTP/1.1 select `--protocol https1`. For the changing-address workload select `--protocol http1 --changing-url` and compare the URL candidate against #89. `followup-tools/paired-results.py` summarizes the per-block changes. `census.py` takes the mixed fixture inputs directory and a symbol-retaining engine. `followup-tools/census-summary.py` groups its live allocation stacks. Raw measurements are under `results/2026-12-04-*`. The original harness, results and profiles are preserved in local benchmarks commit `6a111b38`.

