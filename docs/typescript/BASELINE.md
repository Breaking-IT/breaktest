> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# TS-01: preserved baseline and parity fixtures

Captured 2026-11-16. This is Phase 0 evidence, not a TypeScript implementation or a
performance acceptance result. Main repository revision:
`4c9f32169172bb390be95b28a23ffe213fe3a1a1`.

## Preserved artifacts and provenance

The source snapshot is now committed on `proto/js-flow` at
`a800d71022a018d0f45043b29bbe87f81f7a70b5`. It contains the eight engine files plus the prototype benchmark
plans and summary. The source bytes were preserved; this commit does not assert that
all historical binaries were built from that snapshot.

`benches/typescript-phase0/` contains a small manifest referencing that commit, the
15 existing parity anchors, and `verify.py`. Verification checks committed source hashes;
restoration uses `git archive` and never touches an existing checkout:

```sh
python3 benches/typescript-phase0/verify.py
python3 benches/typescript-phase0/verify.py --restore /tmp/bt-jsflow-review
```

The earlier 4.6 MB archive and patch are no longer stored in this branch. Their hashes
and member inventory remain in the manifest, and local safety copies remain outside git
at `/Users/jvangaalen/git/breakingit/typescript-steering-safety-20261116/`.
Original historical run files remain in the prototype worktree. Optional archive verification
accepts `--archive /path/to/prototype-and-evidence.tar.gz`; no archive is needed to restore
committed source. Binary payloads and raw source archives should be external artifacts,
not repository blobs.

**Historical binary provenance remains unverified.** Metadata named several revisions and
some runs used dirty code/harnesses. The preserved source includes the later shape cache.
A source commit does not make the old executable hashes reproducible retrospectively.
New experiments must pin client/server binaries, sources, commands and toolchains.

## Existing semantics to preserve or explicitly change

| Behaviour | Evidence in current implementation | Migration implication |
|---|---|---|
| Native extraction/checks precede after scripts and recording | `crates/bt-engine/src/exec/request.rs`, `after_scripts` and `request` | `after` must contribute before sample finalization/recorder handoff |
| YAML after may set `response.ok = true` and clear native assertion failures | `wp6_script_api::after_scripts_read_the_response_and_change_its_verdict` | **Intentional difference:** monotonic `sample.fail` cannot represent this. Importers must diagnose it; do not claim blanket JMX parity |
| YAML public `onError` is `stop` (default, next iteration) or `continue`; internal signals also stop user/test | `bt-plan/src/model/workload.rs`, `bt-engine/src/exec/mod.rs` | Preserve default, distinguish public policy from control signals; TS transport rejection requires explicit catch for true continue semantics |
| Retry ends an attempt at its first failure, then applies flow policy after exhaustion | `retry::all_attempts_failing_ends_each_attempt_at_its_first_failure_then_applies_on_error` | Catching a JS error cannot silently bypass retry ownership |
| `report: last` buffers/discards earlier attempt records; nested retries compose | `retry::report_last_records_only_the_last_attempt`, nested variant | Exactly-once finalization/recorder handoff is required; immediate writer emission for every sample is incorrect |
| Transaction around retry uses final attempt outcome and elapsed time across attempts | `retry::a_transaction_around_a_retry_takes_the_last_attempt_and_all_the_time` | Native/manual failure must participate in the same attempt accounting |
| Background stop drains in-flight request, cancel interrupts; keep/wait differ | `background` integration suite | Ordinary pending promises cannot implicitly acquire keep/background lifetime |
| User/test teardown runs on stop and setup failure | `wp2_flow` lifecycle cases | Preserve teardown ordering and final cleanup |
| Cookies, native seeded choices and explicit shared values have existing ownership | `wp6_script_api` and `wp2_flow` fixtures | Do not equate worker-shared JS globals with per-user state or explicit cross-worker sharing |
| Script timeouts currently fail synchronous script steps | `wp6_script_api::a_script_over_its_time_limit_fails_the_step_not_the_user` | Does not prove safe interruption of a shared async V8 flow context |

The JSON fixture catalog uses IDs `Y-01`–`Y-15`. Those are historical expectation anchors,
not a claim that proposed TypeScript-only behaviour is already implemented. It includes
success overrides and buffered writer delivery so intentional differences remain visible.

## Bounded verification performed

Executed in the main checkout on 2026-11-16:

```sh
cargo test -p bt-engine --test wp6_script_api --test retry --test background --test wp2_flow -- --test-threads=1
```

Result: **50 tests passed**: 14 script API, 16 retry, 8 background, 12 flow/lifecycle;
zero failures. Initial compilation took 10 seconds; the four suites took approximately
3.5 seconds. These run local in-process servers and include cleanup/failure behaviour.
The working tree has unrelated changes, but no changes to these test files or engine
execution sources; the modified mock benchmark example is not used by these suites.

Also executed `verify.py --restore /tmp/bt-typescript-phase0-snapshot-20261116`: all 428
archive files, six patched source hashes and 15 fixture anchors verified. The restoration
completed successfully in a fresh temporary directory. No full load benchmark was rerun.

## Historical numbers checked from raw data

Recomputed medians from the archived twelve `runs.json` records, without accepting these
as new experiments:

| Round / plan | Runs | Full-run CPU µs/request | Average RSS MiB | Peak RSS MiB |
|---|---:|---:|---:|---:|
| First / YAML + inline JS | 3 | 54.96 | 412.53 | 509.81 |
| First / JS | 3 | 59.55 | 444.55 | 535.34 |
| Cached / YAML + inline JS | 3 | 52.91 | 413.75 | 501.81 |
| Cached / JS | 3 | 59.13 | 429.26 | 531.98 |

These match the rounded proposal figures. Both baselines load V8. The prototype uses
`Promise.all`, not the proposed `vu.parallel`, and does not implement the new after-hook,
lazy-handle or complete error-policy contract. Linux/x86, native-only versus script-free
YAML, GC/tail latency and long-lived body/cache tests remain unmeasured.

## Fresh benchmark procedure

Restore the snapshot to a fresh directory, then build that source rather than running an
unidentified existing binary:

```sh
cd /tmp/bt-jsflow-review
cargo build --locked --release -p bt-cli
cargo build --locked --release -p bt-engine --example mock_https
python3 benches/mixed-https/run.py --tools bt --users 4000 --seconds 115 --ramp 26 --repeats 1 --bt-binary target/release/bt --bt-plan benches/js-flow/plan-yaml.yaml --out /tmp/bt-yaml-fresh-1
python3 benches/mixed-https/run.py --tools bt --users 4000 --seconds 115 --ramp 26 --repeats 1 --bt-binary target/release/bt --bt-plan benches/js-flow/plan-js.yaml --out /tmp/bt-js-fresh-1
```

These are commands for a **new experiment**, not commands asserted to regenerate the old
measurements. The fixture server binds localhost port 18443 and must be the only server
using it. For acceptance, follow Gate 0: at least five alternating pairs after a warmup pair, each
output directory unique, with at least 35 s
cooldown between runs; no concurrent builds or benchmarks. Record server and client hashes,
OS/architecture, toolchain, flags, revision plus patch hash, effective worker counts and
fixture audit. Investigate missing/extra requests and audit failures before comparing CPU.
The saved plans request HTTP/2, but this is not evidence that a fresh harness/server run
actually negotiated it. Check the new run's protocol counters and require all intended
requests to use HTTP/2; fail the comparison if the restored harness cannot expose or verify
that condition. Historical harness snapshots are archived alongside their runs; the commands
above use the reconstructed checkout's harness, not a claim of historical protocol parity.
The harness has platform/tool assumptions: validate those on each target host rather than
assuming the macOS harness is a ready Linux acceptance test.

For new TS implementation comparisons use the same revision/binary for both frontends and
the same controlled fixture workload. Keep the original snapshot read-only. The Phase 1
slice must supply new body/hook/parallel correctness fixtures before Phase 2 budgets apply.

## Acceptance budgets

The authoritative numeric thresholds and run methodology are in
[GATE-0-REVIEW.md](GATE-0-REVIEW.md). They are fixed before new implementation measurements;
this baseline does not introduce a second set of budgets. No historical observation or
successful source restoration establishes a Gate 2 performance pass.
