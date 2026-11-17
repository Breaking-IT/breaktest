> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# WP2 flow control — 2026-11-11

Base: `f7be086`, including WP5. Branch: `parity/wp2-flow-control`.

## Scope

Implemented reusable fragments/calls, untimed groups, once-only execution, percentage
selection, weighted/random/round-robin/value/switch choices, indexed loops, timed blocks,
iteration/user/test/break/continue actions, scripted samples, dummy samples, per-user
setup/teardown and scenario setup/teardown. Native choices accept a plan seed. The loader,
validator, outline, compiler and executor all understand the new child paths.

FEATURES.md (removed with the YAML format; see git history) documents syntax and exact behavior.
Background/fork execution was deferred as the plan permitted; it landed on 2026-11-12 as the `background` step (FEATURES.md, "Background (fork controller)"). Plugin-specific
weighted-switch/ForEach mapping, random-order-all-children, critical sections and wait-for-
value remain reported as pending; native weighted selection and forEach execution exist.

## Corpus

| Measure | Before | WP2 |
|---|---:|---:|
| Files read/converted | 440 | 440 |
| Requests emitted | 92,756 | 135,772 |
| Plans passing checks | 318 | 274 |
| Plans with nothing left to review/convert/translate | 91 | 91 |
| Files with regex errors | 93 | 135 |
| Files with unresolved fragment targets | 0 | 7 |

This is expanded conversion coverage, **not an improvement in check-clean percentage**.
Previously skipped test-fragment bodies and module targets are now converted and checked,
exposing Java regex incompatibilities (WP4) and untranslated scripts (WP7). There are
12 unresolved calls in seven files; they deliberately fail checks instead of silently
removing behavior. Unreferenced named fragments are checked too.

Modules can target ordinary controllers. Conversion preserves the target's own children
and the caller's configuration, specializing a fragment only when scopes differ. Reused
specializations share compiled steps. Cycle detection handles recursive modules even when
their headers/configuration would otherwise grow on each expansion. Source elements are
accounted once; emitted request and script counts include specialized copies.

[Before scoreboard](corpus-scoreboard-wp2-before.md) · [WP2 scoreboard](corpus-scoreboard-wp2.md).
The corpus itself stays outside the repository; reports contain aggregate counts only.

## Functional verification

102 tests pass in the core crate regression suite. New local HTTP tests cover nested loops and
fragment calls, nearest-loop break/continue, once-only state, all choice modes, deterministic
seeded sequences, script/dummy transaction samples and failures, lifecycle ordering and
cleanup after stop/duration expiry/setup failure, open arrivals, and cancellation of a
native busy loop inside a timeBox. Importer tests cover fragment calls, loop indices,
setup/teardown mapping, caller-header scope and cycle detection. Schema checks include the
new model and accepted enums. The HTTP/2 lifecycle regression passes.

```sh
cargo test -p bt-plan -p bt-engine -p bt-cli -p bt-import -p bt-recorder -p bt-writer-csv -p bt-writer-db
```

## State and integration

No new fields in `User`. Each compiled once/round-robin controller reserves one 8-byte
cursor in the existing scoped-data vector, plus that vector's shared workload-index slot.
Without scoped data/once/round-robin controllers the vector remains empty and allocates
nothing. Compiled fragments/conditions/settings are shared; the seed initializes the
already-existing per-user RNG. Only scenarios with lifecycle flows allocate the separate
coordinator runtime, LocalSet and recorder.

WP3 integration touches `runner.rs`: keep per-user setup before the iteration loop and
teardown after all normal exits/duration expiry, and the same hooks for open arrivals.
Scenario hooks bracket workload worker execution; workload deadlines start after setup,
while total result elapsed time includes all phases. Preserve the coordinator LocalSet for
HTTP/2 and HTTP/3 connection tasks. New Abort variants are consumed by loop executors or
normalized by User.iteration before reaching the scheduler.

The WP1 integration now makes parallel detection traverse `load::child_blocks`, flow setup/steps/teardown,
named fragments and included files. WP4 can keep its request/extraction work isolated.
Generated schemas are refreshed on the combined integration branch; neither package
branch commits them. The subsequent main merge preserves concurrent engine/Studio diagnostics from `51e7106`.

## Compatibility boundaries

Stop-test drains iterations already running; it is not process cancellation. Parallel
branches drain and the strongest abort wins. Teardown is guaranteed for graceful exits,
not crashes/process kills. TimeBox cancels pending async work; incomplete samples may not
be recorded. Synchronous JavaScript preemption/result-object mutation belongs to WP6.

The importer reports differences for nested OnceOnly reset rules, percentage distribution,
Stop Now, runtime cancellation and setup/teardown group scheduling. Dynamic switches now
support both numeric and named selection natively. Loop index names are UTF-8 encoded to
avoid invalid variable names or collisions; references inside untranslated scripts still
need WP7 handling. Scenario setup variables are not implicitly exported to workload users.

Semantics checked against Apache's [Flow Control Action source](https://github.com/apache/jmeter/blob/master/src/components/src/main/java/org/apache/jmeter/sampler/TestAction.java)
and [Switch Controller source](https://github.com/apache/jmeter/blob/master/src/components/src/main/java/org/apache/jmeter/control/SwitchController.java).

## Combined integration verification and performance

WP1 and WP2 together pass **115 tests** across bt-plan, bt-engine, bt-cli, bt-import,
bt-recorder and both writers. Generated schemas match the combined model. The combined
corpus preserves WP2's 440 files / 135,772 requests / 274 check-clean plans.

The isolated Linux arm64 quick rig passes **all 20 measured budget entries**, with zero
request errors. Sixteen larger-scale budget entries are unmeasured in this quick run;
this is a regression check, not a maximum-throughput claim. Budgets were not changed.
CPU runs last six seconds at nominal 1k/5k RPS; memory runs use 1k/3k users.
Docker assigns target cores 0–3 and client cores 4–7; compilation and corpus work finish
before measurements.

| Protocol | CPU at nominal 1k RPS (µs/request) | CPU at nominal 5k RPS | Incremental KiB/user |
|---|---:|---:|---:|
| HTTP/1.1 | 49.28 | 31.39 | 0.00* |
| HTTPS/1.1 | 61.63 | 43.79 | 10.05 |
| HTTP/2 | 87.73 | 56.21 | 39.17 |
| HTTP/3 | 115.26 | 61.70 | 47.21 |

*Plain HTTP populations fit below the allocator/RSS floor; zero measured slope is not
zero per-user state. Achieved CPU-run rates including startup are 877–904 and
4,459–4,543 RPS. Use the raw results when comparing rates.

[Measurements](../benches/rig/results/wp1-wp2-linux-quick.md) ·
[Raw results](../benches/rig/results/wp1-wp2-linux-quick.json).

The integration branch includes refreshed schemas and README status so it is independently
testable. The subsequent main merge includes the concurrent engine/Studio edits. Neither isolated
package branch contains generated schema changes.

## Main integration with concurrent response diagnostics

The main merge preserves commit `51e7106` (also retained as
`codex/pre-wp1-wp2-main`), including Studio inspector fields, compression/body sizes,
DNS/connect/TLS timing and source/destination/reuse information. Studio source files are
unchanged from that snapshot. Connection pools now carry both WP1 settings and diagnostic
metadata; first-use HTTP/2 and HTTP/3 responses retain their setup timings and report
`reused: false` even when the multiplexed connection is published into the pool early.
WP2 synthetic samples explicitly carry no HTTP response statistics.

Validation on main: 117 core Rust tests pass, plus the enhanced HTTP/2 regression; all
29 Studio tests pass, Svelte reports zero errors/warnings, the frontend production build
and Tauri backend check pass, and the native release CLI builds. The production frontend
retains its existing large-chunk advisory. Regenerated schemas match the model, and the
440-file corpus remains at 135,772 emitted requests / 274 check-clean plans.
Docker context now excludes `.claude` so other agents' worktrees/build artifacts are not
copied into the regression image.

Performance after the main merge: the quick run passes all memory measurements but fails
four of 20 checked budgets (HTTP script startup and nominal-1k CPU for HTTP, HTTPS and
HTTP/2). The follow-up uses normal 20-second CPU runs at nominal 1k RPS and repeats startup:
**all 12 measured budgets pass**, zero request errors. CPU is 53.34 / 66.90 / 72.96 /
108.87 µs/request for HTTP / HTTPS / HTTP2 / HTTP3, at achieved rates of 953–957 RPS.
The quick memory slopes are 0.00 / 10.75 / 39.75 / 46.60 KiB per user (the plain-HTTP
allocator floor caveat still applies). Budgets were not relaxed; larger-rate/population
budgets remain unmeasured. This supports the measured regression check, not a full-scale
capacity claim.

Both runs are retained:
[quick measurements](../benches/rig/results/main-wp1-wp2-linux-quick.md),
[quick raw data](../benches/rig/results/main-wp1-wp2-linux-quick.json),
[confirmation measurements](../benches/rig/results/main-wp1-wp2-linux-confirm.md),
[confirmation raw data](../benches/rig/results/main-wp1-wp2-linux-confirm.json).
