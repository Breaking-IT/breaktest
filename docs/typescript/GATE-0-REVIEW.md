> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# TypeScript migration: Gate 0 review

Date: 2026-11-16. Scope: TS-00 execution contracts and TS-01 reproducible baseline.
This document records the coordinator's review and acceptance targets. It does not claim
that the proposed TypeScript runtime exists or meets these targets.

## CPU acceptance amendment — 2026-11-16

The user explicitly changed CPU acceptance after the original YAML-relative gates failed,
and selected **at least 20% lower CPU per successful request than Gatling** before replacement
comparison results. The CPU gate is now `TS CPU/successful request <= 0.80 * Gatling
CPU/successful request` on equivalent audited workloads. The two YAML-relative CPU targets
below remain historical targets and diagnostics, not current CPU blockers. Their failed
measurements are not retroactively passes.

Use fresh alternating paired runs with identical request mix, checks/extraction, protocol,
concurrency, pacing and successful-work accounting. Pin source/binary/tool versions and
report individual ratios and dispersion; noisy or unaudited evidence is inconclusive. Report
startup-inclusive and steady CPU separately so JVM startup does not create the apparent
advantage. Compare the mixed HTTPS and cheap-request cases; do not extrapolate a mixed-case
win to every workload. Existing cross-batch or differing-protocol numbers are exploratory.

If this CPU gate passes, further CPU optimization may be deferred and tracked as follow-up.
This amendment does not waive correctness, memory, throughput, Studio workflow or YAML
retirement requirements, and does not authorize feature expansion before the Gate 2 review.

## Performance budgets fixed before implementation measurements

These are engineering acceptance targets for Gate 2, not extrapolations from historical
measurements. Changes require a recorded rationale before looking at replacement results.
Use paired runs of the same revision/binary, fixture, workload, worker count and hardware;
compare TypeScript to the YAML executor still retained for migration. Report script-bearing
and script-free YAML baselines separately. Record the exact binary/source digests, toolchain,
build profile, commands and machine details. Do not run competing builds or agents' benchmarks
on the measurement host.

| Metric | Gate 2 target | Measurement conditions |
|---|---|---|
| Mixed HTTPS CPU/request | At most 15% above script-bearing YAML | Warmed paired medians, identical successful work and server audit |
| Cheap HTTP CPU/request | At most 25% above equivalent YAML | Small responses, no TLS; report both script-free and script-bearing comparisons |
| Steady and peak RSS, script-bearing baseline | Increase at most the larger of 15% of baseline or 64 MiB | Same VU/worker counts and body policies; report both RSS metrics independently |
| Script-free fixed startup RSS cost | At most 64 MiB incremental at one idle user | Report this separately from per-user growth; no claim that V8 is free |
| Native-only JS data conversion | Zero body/header/extraction-map payload bytes converted unless accessed | Instrument the host boundary; promise/handle/scalar allocations counted separately |
| Achieved arrival rate | At least 99% of configured rate below saturation | 5-minute measured interval, fixture server has spare capacity; count dropped arrivals |
| Scheduling delay | p99 added delay at most 2 ms | Same below-saturation load, measure scheduled versus actual start independently of HTTP duration |
| Request latency | p99 increase at most the larger of 5% of baseline p99 or 2 ms | Controlled server; report transaction and after-hook duration separately |
| Saturation throughput | At least 90% of YAML successful requests/second | Same error criterion and server capacity; compare like-for-like work |
| Startup to first request | p95 increase at most 250 ms | 20 warm-filesystem process starts; use a ready local plain-HTTP fixture; exclude builds and fixture startup |
| Sustained memory growth | Last 10-minute median RSS at most first steady 10-minute median + max(5%, 16 MiB) | 30-minute fixed-load soak after warmup, continuously novel/high-cardinality dynamic paths, bounded active responses and released handles; explicit retained user data excluded and documented |
| Correctness | Zero unexplained sample, attribution, side-effect or cleanup mismatches | Intentional differences enumerated in execution contract and parity matrix |

Run at least five alternating pairs after a warmup pair for CPU/RSS/latency tests. Publish
individual runs and dispersion as well as medians; a noisy result is inconclusive, not a
pass. A failed correctness audit invalidates a performance comparison. Run target Linux
x86-64 and ARM configurations; unavailable hardware leaves the relevant Gate 2 item open.
Body-reading workloads have no generic zero-copy target: report payload sizes and conversion
cost explicitly, and enforce lifetime/soak requirements. There is no hidden exemption for
`after` or `vu.parallel`; benchmark the primary APIs, not only the older Promise.all prototype.

## Review findings and disposition

**Gate 0 passed for the Phase 1 handoff.** TS-00 and TS-01 are complete at the design and
preservation level. No Phase 1 runtime work has started in this change.

| Finding | Reviewed resolution |
|---|---|
| Graceful stop versus immediate cancellation conflicted | Contract now has one cleanup matrix: graceful/local stops drain bounded dispatched work; forced cancellation cancels immediately; drain timeout escalates |
| Setup failure under continue was ambiguous | A failed request/check/hook fails setup regardless of continue; a successful retry restores the pre-attempt verdict |
| YAML after scripts can clear native failures | Intentional TS difference: monotonic sample.fail; importer must diagnose success overrides |
| Reporting filters currently suppress some transaction contributions | Intentional correction: filtering publication does not suppress failure truth; retry restoration remains explicit |
| Retry report:last buffers and discards samples | Exactly-once finalization/eligible recorder handoff, not unconditional immediate writer emission |
| Kept backgrounds outlive foreground iterations | Handles expire with their owner scope; background ownership is explicit |
| Async/pure-JS microtasks can escape a synchronous hook | Type checks alone are insufficient; Phase 1 must demonstrate enforcement or return to contract review; unsafe recovery cannot silently continue |
| Historical source/binary provenance is incomplete | Preserve original evidence and reconstructable current source, label historical numbers exploratory; require new traceable paired measurements at Gate 2 |

Verification reviewed:

- Baseline agent ran `cargo test -p bt-engine --test wp6_script_api --test retry --test background --test wp2_flow -- --test-threads=1`: **50 passed, 0 failed**.
- Coordinator independently ran strict TypeScript compilation of `api.d.ts` and
  `examples/contract.ts`: passed, including expected-error cases. This checks signatures,
  not execution behaviour.
- `python3 benches/typescript-phase0/verify.py`: all **428** archived files, patch hashes
  and **15** existing parity anchors verified.
- Both baseline agent and coordinator actually reconstructed the snapshot in separate fresh
  temporary directories. Coordinator command:
  `python3 benches/typescript-phase0/verify.py --restore /tmp/bt-typescript-phase0-coordinator-review-20261116`.
  Patched source hashes and archive contents passed.
- No full load benchmark was run; no proposed TypeScript runtime behaviour is marked tested.

The coordinator reviewed both work products and a third read-only review agent examined the
contracts, preservation tooling and budgets. The cancellation/setup findings above were
resolved before acceptance. The contract, type fixtures, baseline catalog and this review
are the Phase 1 handoff, rather than the older informal sketches.

Preserve this scoped handoff on `codex/typescript-phase0`, based on the inspected main revision,
without moving the user's current branch or including unrelated benchmark edits. Hashes in
the baseline manifest pin the preserved artifact bytes independently of the review commit.

Phase 1 starts with TS-02/03/04, then TS-05 as a slot frees. Its early go/no-go concerns are
scope propagation, lazy host lifetimes, enforcement of synchronous hooks/microtasks and
safe V8 interruption, alongside the substantial-recording Studio gate. These are feasibility
work, not unresolved choices for each implementation agent to invent. Stop and revise the
contract if the shared-worker model cannot meet them.
