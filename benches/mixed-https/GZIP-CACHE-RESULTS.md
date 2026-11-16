# Bounded gzip reuse — measured CPU reduction

> 16 November 2026: gzip decoded-body caching has been removed. These are historical
> results for the earlier workload. See [the current page workload](README.md).

15 November 2026. Implemented decoded-body reuse for byte-identical gzip responses.
On the existing repeated-response workload, median steady CPU fell **37.8%**, from
58.3% to 36.3%, with the default 14 workers unchanged. **This benefit depends on repeated
identical compressed bytes. It is not a general improvement to decoding changing bodies.**

## Final measurements

Same 4,000 users, 45 seconds including five-second ramp, two three-request transactions,
keep-alive HTTPS/gzip, scripts, assertions, extraction and pacing as [the benchmark](README.md).
Three paired before/after runs per workload, ordered AB / BA / AB. CPU 100% is one core.
Steady metrics cover approximately seconds 15–40. No profiler ran during these measurements.

| Median of three runs | Repeated before | Repeated after | Varying before | Varying after |
| --- | ---: | ---: | ---: | ---: |
| Steady CPU | 58.3% | **36.3%** | 60.0% | 60.7% |
| Average CPU during load | 58.1% | 37.7% | 58.6% | 59.6% |
| Peak CPU | 75.0% | 52.1% | 75.3% | 75.0% |
| CPU µs/request, full run | 151.7 | 99.2 | 152.3 | 154.9 |
| Steady requests/s | 3,991 | 3,980 | 3,999 | 3,997 |
| Average RSS, MiB | 161.2 | 161.2 | 161.8 | 160.6 |
| Peak RSS, MiB | 174.0 | 174.5 | 175.1 | 174.4 |

Repeated-response steady CPU pairs: 58.29→36.26%, 57.36→35.10%, 59.34→37.38%.
Every pair improved. Full-run CPU/request fell 34.6%.

The changing-body control cycles through 256 distinct, precompressed 64 KiB large bodies;
small responses remain unchanged. All 256 decoded bodies and admission fingerprints were
verified distinct. This is a mostly-miss control, not a guarantee of zero hits. Median steady
CPU increased 1.2% (0.71 percentage points), and full-run CPU/request increased 1.7%.
Pairs were 60.41→60.69%, 59.98→57.58%, 59.85→62.14%; the variation is larger than the median
difference. There is no demonstrated saving on this control, and a small overhead remains possible.

All 12 runs passed: 4,000 VUs, 4,000 client TLS connections, zero request and server audit errors,
all six routes exercised, exact client/server counts, and steady throughput within 5% of 4,000 RPS.
Total: **2,092,900 requests**. No final runs were excluded.

## Comparison with other engines

The optimized BreakTest column is from this new three-run experiment. Other engines are
**historical reference measurements** from the earlier [five-engine comparison](RESULTS-2026-11-15.md),
not rerun alongside this change. The fixture uses repeated bodies, which favor this optimization.
Apple performance/efficiency core placement also differs between engines; CPU time is not
an equal-compute-capacity measure across those core types.

| Median | BreakTest optimized | k6 (earlier) | Gatling (earlier) | Locust (earlier) | BT JMeter (earlier) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Steady CPU | **36.3%** | 133.1% | 69.5% | 62.2% | 101.4% |
| Average CPU during load | **37.7%** | 135.9% | 79.7% | 63.9% | 172.8% |
| CPU µs/request | **99** | 359 | 240 | 168 | 482 |
| Average RSS, MiB | **161** | 2,128 | 826 | 777 | 2,411 |
| Steady requests/s | 3,980 | 4,001 | 4,008 | 4,000 | 4,007 |

## Implementation and behavior

[The archived cache implementation](profiles/gzip-cache-development/gzip_cache.rs) retains one successful gzip decode
per worker thread, without a shared lock. A hit requires equality of **all compressed bytes**.
A small head/tail/length fingerprint only controls admission; collisions can never return the
wrong body. Admission waits for a likely repeat, avoiding body copies on ordinary unique misses.
The retained entry is bounded to 64 KiB compressed plus 256 KiB decoded (320 KiB per worker,
about 4.4 MiB with 14 workers). Tight copies enforce that bound; in-flight response references
are separate from retained cache storage. Entries live with their worker thread.

Every HTTP request still goes to the server, and status handling, scripts, assertions and
extractions still run for every response. Misses use the existing native-zlib `MultiGzDecoder`.
The gzip/x-gzip path preserves concatenated members, CRC/truncation errors and existing
fallback/decoded-size behavior. Errors are never cached. `Cache-Control: no-store` or `private`
bypass reuse and invalidate matching content; `no-cache` remains eligible because requests
are always fetched. Other content encodings are unchanged. No production dependency, worker
count, thread priority or CPU affinity change was made.

An initial eager-admission prototype also improved repeated bodies but showed a 3.4% median
steady-CPU penalty on the changing-body control. It was replaced by repeat admission before
these final runs. Both prototype result directories are retained (`gzip-cache-repeated` and
`gzip-cache-varying`); they are not the final results above. A separate libdeflate probe showed
only a modest decoder-only gain and was not adopted in production.

## Final CPU profile and next targets

A separate Instruments Time Profiler capture sampled seconds 15–30 after launch and passed
request/count/script validation. The [analysis](profiles/gzip-cache-final/analysis.json) contains
5,019 running samples with stacks. Compared with the [original profile](PROFILE-2026-11-15.md):

| Category | Original share | Optimized share |
| --- | ---: | ---: |
| gzip path | 40.5% | 1.2% |
| socket/event-loop syscalls | 21.6% | 34.0% |
| TLS/crypto | 7.6% | 14.2% |
| scripting/V8 | 5.7% | 9.8% |
| regex | 1.2% | 3.5% |
| assertions | 1.4% | 2.0% |
| UTF-8 validation | 0.8% | 1.9% |
| other HTTP/runtime/system | 21.2% | 33.4% |

These are shares of different totals, not absolute regressions in the other categories.
The gzip bucket includes cache-path overhead. Leading leaves are sendto (14.3%), kevent (13.2%),
recvfrom (6.4%), memmove (5.9%) and AES-GCM decryption (4.0%). Socket wakeups, TLS/body copies
and timer management are the next general-purpose investigation targets; this profile alone
does not establish safe reductions in syscall count or a measured gain from those changes.

The optimized capture ran about 89.0% of sampled CPU time on efficiency cores, versus 68.4%
in the original capture. Thus the saving is not explained by moving work onto faster cores;
core scheduling still limits precise attribution. No affinity/priority setting was changed.

## Verification and reproduction

91 tests passed: engine library (55), end_to_end (14), extract_assert (15), pack (7).
New tests cover fingerprint collisions, body equality, bounds, eviction, retention restrictions,
error retries, changed bodies/corrupt gzip, and per-response assertions/extraction/status on hits.
The final release binary matches the measured optimized binary.

```sh
cargo test -p bt-engine --lib
cargo test -p bt-engine --test end_to_end --test extract_assert --test pack
python3 benches/mixed-https/compare_binaries.py --before /path/to/bt-before --after /path/to/bt-after --out /path/to/repeated
python3 benches/mixed-https/compare_binaries.py --before /path/to/bt-before --after /path/to/bt-after --out /path/to/varying --body-variants 256
python3 benches/mixed-https/cache_report.py
```

Build both binaries with the same release configuration. The isolated
[final patch](profiles/gzip-cache-development/final-cache.patch) records the removed change. At the time of this experiment it could be reverse-applied
to reconstruct the pre-cache source. The current source already has this cache removed.
[Binary SHA-256 hashes](profiles/gzip-cache-development/binary-hashes.json),
[test logs and variant validation](profiles/gzip-cache-development/),
[final repeated runs](results/gzip-cache-final-repeated/runs.json),
[final varying runs](results/gzip-cache-final-varying/runs.json), and
[combined summary](results/gzip-cache-final-summary.json) retain the evidence.
