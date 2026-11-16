# Runtime cost reductions: short diagnostics — 2026-11-16

**Memory improved; CPU improvement is not demonstrated.** These are deliberately short
signals requested by the user, not acceptance runs. The release binary includes the four
bounded reductions in `7b9660f`; source/build revision is `f591e70`. No Studio code changed.

## Changes implemented

| Cost | Change | Remaining boundary |
| --- | --- | --- |
| JS promise hooks | V8 continuation-preserved embedder data propagates context; JS init/before/after hooks and the per-promise JS WeakMap are removed | A native init hook stores original rejection ownership and detects async work in `after`; V8's hook-free await fast path is **not** restored |
| JSON/options and request cache | Direct V8-to-native option transfer; structural value keys replace JSON cache-key strings; cache excludes dynamic bodies, names, URLs, source/recording metadata and header values; checks/extractors share immutable slices | Actual JSON HTTP bodies still need wire serialization; request-local mutable fields still need storage; explicit raw JSON and large numbers retain compatibility conversions |
| Unused response creation | The compiler marks direct, discarded `await vu.get(...)`/request expressions; without `after`, the engine skips header/body/extraction copies, JS response factory, weak finalizer and separate response V8 entry | Assigned/composed results retain response handles; `after` always gets a response; this is not general dead-value analysis |
| JS ownership cleanup | Root work relies on the native executor; native settlement removes nested operations and marks retry failure without per-operation `.then` callbacks | Nested transaction/retry drains retain sets of pending promises; the entire scope model was not redesigned |

No individual mechanism has been profiled or benchmarked in isolation. The numbers below
measure the combined change and cannot attribute its CPU cost to a particular mechanism.

## Short before/after: native cheap HTTP

Same TypeScript input, 1,000 users, two workers, 256-byte HTTP/1.1 response, 100 ms pacing,
50 completed requests per user. Warmup pair then two alternating measured pairs. Each run
has five seconds of per-user paced work plus a two-second ramp. Startup/JIT contributes
materially at this duration; these are whole-process CPU figures, not steady estimates.

| Median | Prior runtime | New runtime | Change |
| --- | ---: | ---: | ---: |
| CPU/request, µs | 43.25 | 44.25 | +2.3% |
| Average RSS, MiB | 70.80 | 54.21 | -23.4% |
| Peak RSS, MiB | 82.52 | 61.67 | -25.3% |

This supports a memory reduction in this case, not a CPU win. The input/result counts are
identical. The comparison is against the frozen prior implementation, not a rebuilt moving
baseline. [Raw comparison](results/2026-11-16-runtime-quick-typescript/comparison.json).

A separate identical-YAML check used one measured pair after warmup: 25.43 vs 25.42 µs/request
(-0.05%). It shows no CPU regression in that short sample; one pair cannot establish broad
YAML parity. [Raw comparison](results/2026-11-16-runtime-quick-yaml/comparison.json).

## Fresh short comparison against Gatling

Warmup pair then two alternating measured pairs, 1,000 users and 200 completed requests per
user: 20 seconds of per-user paced work plus ramp. Both use HTTP/1.1 and aggregate reporting.
Steady counters cover seconds 5–15 after the first observed request. Same checks, fixed
completed work, frozen fixture and zero-error accounting as the longer comparison.

| Median CPU/request | New TypeScript | Gatling | TS change |
| --- | ---: | ---: | ---: |
| Whole process, µs | 37.37 | 59.22 | -36.9% |
| Steady, µs | 34.08 | 32.79 | +3.9% |

Individual steady TS/Gatling ratios: **0.977 and 1.103**. Neither demonstrates a 20% advantage.
Startup-inclusive CPU again looks much better than steady CPU; it must not be used alone
to declare the acceptance target met. [Raw comparison](results/2026-11-16-runtime-quick-gatling/comparison.json).

## Verification and limits

- 312 engine/plan tests passed after the shared request/cache changes. Final targeted flow
  verification passed 33 tests, including cross-user rejection ownership, compiler-discarded
  requests, live assigned/chained/parallel results, `after`, and JSON conversion errors.
  JSON conversion and an echo-server test of changing cached bodies/headers also pass.
  Loader tests pass.
- Existing scope/retry/background, async-after enforcement, error publication, cancellation,
  retained-response lifetime and long-invocation reclamation tests pass.
- Optimized CLI build passed. The frozen new binary SHA-256 is
  `90ca0f43bf900ea4df249d59cea627219f0322bb1fb193f954dbb65b25c16464`.
  Prior binary: `49effa2eb2881b24db6a187577d7e08cfc21b91add08bbc8134d7821d8faa614`.
- Across the three short suites: **1,100,000 measured successful requests, zero errors**;
  1,400,000 including warmups. Raw OS usage and CPU/request calculations were independently
  checked. Counts, commands, plans, source snapshots and binary identities are preserved.
- Mixed HTTPS, saturation and the long soak were **not rerun** for this revision. These
  results do not replace their previous evidence or establish the 20% CPU gate.
- The controlled window is complete; clients, fixtures and harness have exited. Claude may
  resume heavy Studio work. Profiling or isolated ablations are still needed to explain
  why the combined reduction did not improve CPU in this test; do not invent attribution.
