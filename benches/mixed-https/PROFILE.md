# BreakTest CPU profile — parallel page workload

Follow-up: [Idle TLS buffer memory A/B](TLS-MEMORY-RESULTS.md) — 58% lower average RSS with all 40,000 connections, ten-way parallelism and 14 workers retained.

Follow-up: [TLS/read-buffer A/B results and memory investigation](TLS-IO-RESULTS.md) — 3.1% lower median steady CPU with 14 workers unchanged.

16 November 2026. The gzip cache is removed. This is a separate instrumented run of the same
4,000-user page workload and binary as the [new comparison](RESULTS.md), with the default
14 client workers unchanged. It is not included in the timing medians.

Instruments Time Profiler captured 52 seconds, approximately seconds 55–107 after process
launch, after the 26-second ramp. Analysis includes **15,785 running samples with stacks**.
The run finished with 453,596 requests, zero HTTP/audit errors, exact client/server counts,
4,000 audited users, and 40,000 client TLS connections (plus one final statistics connection).
No system sleep overlapped the capture. About **81.1%** of running samples were on efficiency
cores and 18.9% on performance cores. Shares below are approximate symbol/stack attribution,
not separately measured savings.

| CPU category | Share of running samples |
| --- | ---: |
| socket/event-loop syscalls | 27.5% |
| other HTTP/runtime/system | 25.4% |
| TLS/crypto | 23.4% |
| gzip decoding | 19.8% |
| scripting/V8 | 2.2% |
| regex | 0.7% |
| assertions | 0.5% |
| UTF-8 validation | 0.3% |

The main change from the old workload is where the work occurs: only two of the 26 requests
need body assertions/extraction. The unused static bodies are drained without gzip decoding
in BreakTest, but every HTTPS byte still requires TLS processing. The old profile and this one
are different workloads; their CPU totals must not be interpreted as an optimization A/B test.

## Prominent self-time frames

| Leaf frame | Share of all running samples |
| --- | ---: |
| Unnamed native zlib routine | 14.6% |
| `__sendto` | 13.6% |
| AES-GCM decryption kernel | 10.9% |
| `__recvfrom` | 8.4% |
| `_platform_memmove` | 7.7% |
| `kevent` | 5.6% |
| Tokio timer processing | 3.2% |
| `inflate` | 2.7% |

The unnamed frame (`0x1938e6858`) maps to `/usr/lib/libz.1.dylib`; its parent stacks include
inflate/decode work. The capture does not provide a reliable internal function name.
Leaf shares overlap the category table and must not be added to those percentages.

## What is worth investigating next

1. **TLS receive copies and read sizes.** [The receive path](../../crates/bt-engine/src/lean.rs)
   uses pooled 32 KiB network and plaintext buffers around rustls. Copy-stack attribution
   shows about 4.5% of all sampled CPU in three explicit rustls read/plaintext-copy paths,
   within the 7.7% total `memmove` share. Reallocation accounts for another approximately
   1.7% in copy frames. Measure larger pooled reads and reduced-copy paths; do not assume
   the entire TLS category can be eliminated or that larger buffers necessarily help.
2. **Socket/event-loop overhead.** The send/receive/event syscalls together account for
   27.5%. Determine which calls are avoidable (especially repeated reads/wakeups) before
   changing buffering or scheduling. Some syscall and TLS cost is inherent in this workload.
3. **General gzip improvements, preserving behavior.** Native gzip decoding is still 19.8%.
   Halving that category would imply roughly 10% lower total CPU if everything else stayed
   equal; that is an upper-level estimate, not an achieved gain. Do not reintroduce the removed
   repeated-body cache or weaken concatenated-member, corruption or limit handling.

Scripting (2.2%), regex (0.7%) and UTF-8 validation (0.3%) are small targets here. Even complete
elimination of any one would not produce a large overall improvement. The broad “other”
category includes runtime, HTTP and allocation work; it is not a single optimizable function.

No new production optimization was implemented as part of this rerun/profile task.

## Evidence

- [Category, frame, thread and core analysis](profiles/2026-11-16-page/analysis.json)
- [Copy-stack breakdown](profiles/2026-11-16-page/copy-stacks.json)
- [Validation and exact command](profiles/2026-11-16-page/validation.json)
- local Instruments trace (`profiles/2026-11-16-page/cpu.trace`; not versioned)
- [Earlier six-request profile](PROFILE-2026-11-15.md)

Reproduce with `python3 benches/mixed-https/profile.py --out /path/to/new-profile --profiler xctrace`
after building the same release binary and fixture. Run profiling separately from all timed
engine comparisons; keep the Mac awake and provision enough ephemeral ports.
