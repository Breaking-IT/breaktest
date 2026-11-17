# Gate 2 steering status

> 2026-11-17: YAML plans were removed (owner's decision; see [PLAN-TYPESCRIPT.md](../PLAN-TYPESCRIPT.md)).
> The sections below record the Gate-2 steering state of 2026-11-16/17. Their "YAML" comparisons
> are measurements of the former YAML path in the same or an earlier binary and stay as history; the
> harnesses under `benches/` no longer run YAML.

Gate 2 decision: **REVISE**. No new product features until the ordered evidence in
[STEERING-REVIEW.md](STEERING-REVIEW.md) is addressed.

## 1. Isolate and preserve — complete

- Migration branch: `codex/typescript-gate2-revision`, based on main `4c9f321`.
  Separate commits preserve loader, runtime, producers, bounded k6 conversion, CLI,
  Studio, examples, benchmark evidence and contracts/status.
- Worktree: `/Users/jvangaalen/git/breakingit/breaktest-rs-typescript-gate2`.
  Main now holds only the pre-existing mixed-HTTPS benchmark work. Every unrelated
  file was checked against its pre-steering SHA-256 before and after restoration.
- Explorer work was already committed in `536be7f`, merged by `4c9f321`; it was not
  removed. Older prototype snapshots are not valid restoration sources for Studio.
- Local safety copies (not repository blobs):
  `/Users/jvangaalen/git/breakingit/typescript-steering-safety-20261116/`.
- Prototype source committed as `a800d71022a018d0f45043b29bbe87f81f7a70b5` on
  `proto/js-flow`; phase-0 tip `0df9f61` replaces the archive with this reference.
  The old archive remains in historical Git history; no shared history was rewritten.
  Neither current branch tip tracks the tarball.
- Formatting churn removed in request/assert/extract: combined +677/−107 becomes
  +277/−3. Canonical rustfmt output is byte-identical before/after the cleanup;
  the semantic-only request diff is +74/−1.
- Isolated branch verification: 464 Rust tests, 308 Studio tests, frontend check/build,
  strict checks for four maintained TypeScript examples, optimized CLI build: all pass.
  Verification logs and original binaries are preserved in the local safety directory.

## 2. Historical YAML comparison — primary cases complete

Five alternating pairs compare baseline `4c9f321` with the isolated implementation using
frozen release binaries and identical YAML. Cheap native-only CPU/request medians differ
by +1.03%; mixed HTTPS by -0.03%. Mixed average RSS differs by +0.46% and peak RSS by
+0.49%. These primary measurements show no large shared-path regression; small differences
must be read with the individual-run variation, not as proof of zero regression.

Raw evidence is in `benches/typescript/results/2026-11-16-head-yaml-ab-{cheap,mixed}`.
The optional hook/body/saturation series was interrupted to prioritize the fresh Gatling
comparison; its partial results are retained and are not acceptance evidence.

## 3. Gatling CPU gate — two-pair comparison done, five-pair gate open

On 2026-11-17 the Gatling harness (`benches/typescript/gatling_cpu.py`) compared TypeScript and Gatling in two measured pairs after a warmup pair. Steady CPU per request: mixed HTTPS 114.9 µs for TypeScript against 145.0 µs for Gatling; cheap HTTP 28.0 µs against 36.7 µs. This is two pairs, not the five-pair gate. See [call-site results](../../benches/typescript/CALL-SITE-RESULTS.md).

On 2026-11-16 the user explicitly accepted **at least 20% lower CPU per successful request
than Gatling** as the CPU criterion. This replaces YAML-relative CPU blockers; original
failed results remain historical failures. See the amendment in
[GATE-0-REVIEW.md](GATE-0-REVIEW.md).

The fresh comparison completed five alternating pairs per case, after warmups, on the
unchanged frozen implementation. **7.16 million measured requests, zero failures**.
Mixed uses HTTP/2 for both engines; cheap uses HTTP/1.1. Fixed completed work, aggregate
reporting and clean drains replace the old protocol/reporting/shutdown mismatches.

- Mixed median CPU/request: TS 107.22 vs Gatling 161.89 µs overall (**33.8% lower**);
  steady 104.38 vs 137.55 µs (**24.1% lower**). Two steady pairs miss 20%; the median target
  is met, but repeatability is inconclusive under the documented conservative pass rule.
- Cheap median CPU/request: TS 36.46 vs Gatling 51.69 µs overall (**29.5% lower**);
  steady 34.47 vs 32.55 µs (**5.9% higher**). The steady target is not met.
- All pairs remain in the evidence. Desktop background activity and wide mixed variation
  are disclosed; no favorable subset is used to declare acceptance.

See [results, method and raw evidence](../../benches/typescript/GATLING-RESULTS.md).
The controlled measurement window has ended and its processes have exited.

The four bounded cost reductions are now implemented in `7b9660f` and tested. The user's
requested short retest shows lower memory but no demonstrated CPU improvement: prior/new
TS CPU +2.3% with peak RSS -25.3%; fresh new-TS/Gatling steady CPU +3.9%. A native promise
hook remains for rejection ownership/after enforcement; no hook-free await claim is made.
See [short results and implementation limits](../../benches/typescript/RUNTIME-QUICK-RESULTS.md).
The short controlled window has ended. Individual cost attribution remains unprofiled;
these diagnostics do not clear Gate 2 or replace the longer acceptance measurements.

## 4. Substantial-recording Studio gate — static and interactive parts pass, target validation open

Status: the static and interactive parts pass on the real recording. See
[STUDIO-GATE.md](STUDIO-GATE.md), third pass. The gate script
(`apps/studio/tests/gate/typescript-gate.ts`) on the regenerated recording: 658 requests,
0 parse diagnostics, rename of all 658 succeeds, 66 of 66 sampled moves succeed, 132 of 132
response rules succeed, stale edit refused, comments kept. Validation against a target is
still open; no target was contacted.

Claude owns this gate and the inspector/outline changes in `apps/studio/**`, working in
a separate worktree based on `codex/typescript-gate2-revision`. Codex owns engine,
declarations and benchmarks; cross-boundary changes must be requested. No heavy Claude
work runs during controlled benchmarks, including gaps between clients.

Read-only discovery found the original `stl_lotkopen.har` and an existing derivative
project in Downloads: 505 used requests, eight transactions, all recording references
resolve. Some responses have missing bodies/statuses. Use an explicitly labelled offline
replay through the actual recorder; do not contact the live application or fabricate
successful responses. No private recording data is committed here.

## 5. Gate decision — pending evidence

Original CPU/RSS budget failures remain recorded. The user-authorized CPU amendment above
is the current CPU gate; RSS and other requirements have not been waived. Passing tests,
a CPU comparison or a local memory-growth soak alone does not permit feature expansion or
YAML retirement. Review the remaining gates explicitly before proceeding.
