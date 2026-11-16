# Gate 2 steering status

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

## 2. Historical YAML comparison — next

Build the original main commit and compare identical YAML in baseline/current binaries,
with pinned fixtures, release flags, warmups and five alternating pairs. Measure cheap
native-only HTTP first, then mixed HTTPS. Do not infer unchanged YAML performance from
same-binary frontend comparisons.

## 3. Runtime cost experiments — not started

Profile first; use [RUNTIME-COST-EXPERIMENTS.md](RUNTIME-COST-EXPERIMENTS.md).
Each change must preserve contracts, pass focused tests and improve the cheap workload
before a mixed run. Do not treat the four cost hypotheses as quantified profiles.

## 4. Substantial-recording Studio gate — not run

Read-only discovery found the original `stl_lotkopen.har` and an existing derivative
project in Downloads: 505 used requests, eight transactions, all recording references
resolve. Some responses have missing bodies/statuses. Use an explicitly labelled offline
replay through the actual recorder; do not contact the live application or fabricate
successful responses. No private recording data is committed here.

## 5. Gate decision — pending evidence

Failed CPU/RSS budgets remain failed. Passing tests and a local memory-growth soak do not
permit proceeding to feature expansion or YAML retirement. Keep numeric budgets unchanged.
