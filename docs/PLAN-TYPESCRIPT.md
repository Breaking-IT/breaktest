# TypeScript migration: current plan

> **2026-11-17: YAML plans have been retired.** The owner decided that TypeScript projects
> (`breaktest.config.ts`) are the only format. YAML support was removed from the engine, the CLI,
> the agent and Studio; there is no converter (`bt` refuses a YAML plan with the error
> `unsupported-format`). The Gate-2 text below, including "YAML remains the production baseline
> and must not be retired", records the plan as it stood on 2026-11-16 and is kept as history.
> Past benchmark results that compare YAML with TypeScript stay in the repository as evidence;
> the harnesses now run TypeScript projects and compare `bt` with k6, Gatling and the JMeter
> fork. The user guide is [TYPESCRIPT.md](TYPESCRIPT.md).

Updated 2026-11-16. **Gate 2: REVISE. Stop feature expansion.** The implementation exists,
but memory/throughput acceptance and the substantial-recording Studio gate remain open.
CPU acceptance was explicitly amended by the user: **at least 20% lower CPU per successful
request than Gatling** on equivalent workloads. The fresh comparison is complete: mixed
medians meet 20% with substantial variation; cheap steady CPU does not meet it.
(Until 2026-11-17: YAML remained the production baseline and was not to be retired. It was.)

The [steering review](typescript/STEERING-REVIEW.md) determines the order below. Work already
implemented beyond earlier gates is retained for review; its existence does not waive those
gates or authorize further producers, forms, packaging or compatibility features.

## Required order

1. **Isolate the implementation in reviewable history.** Work on the dedicated
   `breaktest-rs-typescript-gate2` checkout. Create logical loader, runtime, CLI, Studio and
   producer commits; preserve unrelated changes in the original checkout. Remove incidental
   formatter churn. Preserve prototype evidence through a referenced commit rather than a
   large tracked tarball. Record the source/binary identities used by each comparison.
2. **Check the YAML path before optimizing TypeScript.** Run identical cheap-HTTP and mixed-
   HTTPS YAML fixtures against baseline HEAD and the isolated implementation. Existing
   same-binary TS/YAML comparisons cannot detect regressions introduced into shared native
   code. Explain or fix shared-code regressions before trusting either column.
3. **Measure TypeScript against Gatling before further CPU optimization.** Require at least
   20% lower CPU per successful request on equivalent audited mixed-HTTPS and cheap-request
   workloads, using fresh alternating pairs. Report steady and startup-inclusive CPU,
   throughput, memory and dispersion; pin versions and protocol. YAML-relative CPU failures
   remain recorded diagnostics. If the Gatling CPU gate passes, defer further CPU work.
   Otherwise profile the suspected promise, JSON, response-handle and ownership costs before
   bounded changes; preserve execution contracts and remeasure. Memory and other gates still
   need their own disposition. See the [CPU amendment](typescript/GATE-0-REVIEW.md).
4. **Run the actual Studio gate (Claude).** Use a real recording of hundreds of requests, such as
   `stl_lotkopen`, through recorder → TypeScript → Studio edits → validation → comparison.
   Exercise correlation, reordering, imported helper extraction, variables and formatting;
   preserve comments, recording IDs and result attribution. Include repeated helpers,
   same-line requests, nested transactions and unsupported code. Revision guards must reject
   stale edits. Record the observed workflow and failures, not just AST unit-test results.
5. **Review Gate 2 again.** Decide proceed, revise or stop from the baseline comparison,
   profiles, performance measurements and real Studio evidence. A missing measurement or
   platform is an unmet gate. Only an explicit proceed decision reopens later phase work.

Do not run builds, tests or competing benchmark workloads on a measurement host while a
controlled run is active. Validate each implementation change before its measured run.

## Work ownership — 2026-11-16

- Claude owns `apps/studio/**`, the substantial-recording Studio gate, and the TypeScript
  inspector/outline work required to pass it. Claude works in a separate worktree on a
  branch cut from `codex/typescript-gate2-revision`, rebasing when that branch advances.
- Codex owns `crates/**`, `packages/breaktest/**` and `benches/**`. Claude requests any
  required change outside Studio instead of editing those paths.
- During controlled measurement, Claude runs no Rust builds, test suites or Studio runs.
  Check for `bt` (including frozen `bt-*` binaries), `mock_https`, `bench_target`, Gatling,
  and the benchmark harness (`gatling_cpu.py` currently). Cooldown gaps remain part of the
  measurement window even when no client is running. Codex announces the end explicitly.
- The private `stl_lotkopen` recording remains outside the repository and is replayed only
  offline. No successful captures may be fabricated for missing recording data.

## Current evidence

- On 2026-11-17 a call-site cache and removal of the always-on promise hook brought TypeScript to 80.7 µs/request steady, against 69.4 for YAML, 138.1 for Gatling, 202.7 for k6 and 178.0 for the JMeter fork in the four-tool harness (two runs each). In the Gatling harness the cheap HTTP steady case changed from +5.9% to −24% against Gatling. Five-pair acceptance runs and Linux are still open. See [call-site results](../benches/typescript/CALL-SITE-RESULTS.md).
- Runtime cost reductions are implemented and contract-tested in `7b9660f`. The requested
  short retest shows **25.3% lower peak RSS**, but no CPU gain versus prior TS (+2.3%).
  New TS steady CPU remains **3.9% above Gatling** in two short pairs. These diagnostics
  are not acceptance evidence; see [the results and remaining limits](../benches/typescript/RUNTIME-QUICK-RESULTS.md).
  The longer measurements below concern the prior runtime.

- Fresh five-pair TS/Gatling comparison: **7.16 million measured requests, zero errors**.
  Mixed median CPU/request is **33.8% lower overall, 24.1% lower steady**; two paired
  steady comparisons miss 20%. Cheap is **29.5% lower overall but 5.9% higher steady**.
  The CPU gate is not cleared across both workloads. See the
  [full results and variation](../benches/typescript/GATLING-RESULTS.md).
- Historical YAML binaries show no large consistent shared-path regression in the primary
  cheap/mixed cases; see [the baseline check](../benches/typescript/HISTORICAL-YAML.md).

- Five paired mixed-HTTPS runs: **+26.9% CPU/request, +38.2% average RSS and +42.4% peak RSS**
  versus YAML in the same binary. These failed the original budgets; CPU acceptance now
  uses Gatling, while RSS failures remain.
- Cheap native-only HTTP: roughly **+76% CPU/request** and **54% of YAML throughput** at the
  measured unpaced operating point. The throughput point is not a saturation plateau.
- A completed TypeScript-only 30-minute soak passes the local RSS-growth limit. It does not
  establish a paired YAML comparison or overturn CPU/RSS cost failures.
- The existing verification snapshot is **464 Rust tests, 308 Studio tests and four strict
  TS example checks**. These prove neither the missing real Studio gate nor performance.

See [results and exact revision limits](../benches/typescript/RESULTS.md) and
[acceptance budgets and explicit CPU amendment](typescript/GATE-0-REVIEW.md). Linux x86-64/ARM, independent
scheduler/arrival metrics and other unmeasured acceptance cases remain required.

## Document ownership

- [Design](typescript/DESIGN.md): rationale, authoring model and architectural boundaries.
- [Implementation status](typescript/IMPLEMENTATION.md): package inventory, verified behavior
  and outstanding acceptance. Update that page rather than duplicating status here.
- [Execution contract](typescript/EXECUTION-CONTRACT.md): authoritative lifecycle, error,
  ownership, after-hook and response-lifetime semantics.
- [Phase 0 signatures](typescript/api.d.ts) and [current declarations](../packages/breaktest/index.d.ts):
  contract fixture and implemented authoring surface respectively.
- [Baseline provenance](typescript/BASELINE.md), [integration review](typescript/INTEGRATION-REVIEW.md)
  and [steering review](typescript/STEERING-REVIEW.md): evidence and required follow-up.

YAML retirement (TS-15) was on hold until runtime, project, producer and Studio parity, all
required performance gates and the exact retirement revision were accepted. It was carried out on
2026-11-17 by the owner's decision, before those gates were closed; the gates that were open
(five-pair CPU acceptance, RSS, Linux, Studio validation against a target) remain open and are
tracked in the documents above. Dual-format support existed for comparison only.
