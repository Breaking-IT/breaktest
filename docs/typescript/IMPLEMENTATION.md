# TypeScript implementation status

> 2026-11-17: **YAML plans were removed.** TypeScript projects are the only format; `bt` refuses
> a YAML plan (`unsupported-format`) and there is no converter. The rows and passages below that
> speak of retaining YAML (TS-15, "their YAML references remain", "do not retire YAML") describe
> the state before that decision; the YAML-relative performance numbers are recorded history. The
> benchmark harnesses now run TypeScript projects only. Test and example counts below were taken
> before the removal.

This records implemented behaviour and remaining gates; it is not a blanket claim that the
migration plan or all parity/performance requirements have passed. The
[package status table](#work-package-status-snapshot) distinguishes
implemented code from outstanding acceptance for each package.

Runtime cost reductions are now implemented without changing the TypeScript API. The latest
engine/plan and targeted flow tests pass; short paired measurements show a memory reduction
but no demonstrated CPU gain. The native promise hook remains, so hook-free await is not
claimed. See [the current experiment](../../benches/typescript/RUNTIME-QUICK-RESULTS.md).

The pre-optimization final integrated snapshot reports 464 passing Rust tests and 308 Studio tests, plus
frontend checking/build and strict TypeScript examples. The reviewed startup and seeded-sleep
changes are included in the Rust verification. Five measured mixed-HTTPS pairs show
+26.9% CPU/request, +38.2% average RSS and +42.4% peak RSS against YAML in the same binary:
**all three original performance targets failed**. CPU acceptance was subsequently
amended to comparison with Gatling. The [fresh comparison](../../benches/typescript/GATLING-RESULTS.md)
meets the mixed median target, with variation, but misses the cheap steady CPU target.
Cheap native-only throughput also misses its original target. The completed TypeScript-only soak passes local RSS-growth limits,
which does not establish low absolute memory cost or paired YAML parity. [The results report](../../benches/typescript/RESULTS.md)
records exact source/binary identities and the limits of comparing these runs to later
runtime changes. The historical prototype's 8–12% CPU overhead is not a measurement or
forecast of this implementation.

## Steering handoff: Gate 2 REVISE

Feature expansion is stopped under the [steering review](STEERING-REVIEW.md). The
[current plan](../PLAN-TYPESCRIPT.md) requires reviewable isolation/commits first, then a
baseline-HEAD versus implementation YAML comparison, measured profiling/optimization,
the real substantial-recording Studio workflow, and a new Gate 2 decision. Existing code
beyond Gate 2 is an inventory, not acceptance. No performance fix or Studio gate pass is
claimed by this handoff. The baseline comparison is necessary because same-binary TS/YAML
measurements can conceal shared native-code regressions.

## Work-package status snapshot

“Implemented” below describes available code, not completed acceptance. The remaining
checks stay binding even where implementation advanced beyond an earlier phase gate.

| Package | Implementation status | Acceptance still required |
|---|---|---|
| TS-00 Contracts | Contract, signatures and parity matrix recorded | Keep implementation and intentional differences synchronized |
| TS-01 Baseline | Historical provenance and comparison fixtures recorded | Exact-revision evidence for new runs; historical limitations remain visible |
| TS-02 Loader/source identity | Oxc stripping, local imports, symbol-based request spans, maps | Arbitrary stack mapping and large-project behavior; untyped cross-module helpers need annotations |
| TS-03 Minimal runtime | Requests, transactions, sleep, parallel, after hooks and lazy handles | Integrated gate evidence on the proposed acceptance revision |
| TS-04 Initial types | Callback/generic declarations and strict examples | Complete floating-promise diagnostics and composition cases |
| TS-05 Studio slice | AST outline, guarded edits, recording/result identity | Full substantial-recording workflow acceptance across the specified edit scenarios (2026-11-17: explorer remove, duplicate and add step, and flow, test and profile forms added; "Disable" is refused; target validation remains) |
| TS-06 Robustness | Scope cleanup, rejection ownership, weak handles and safety caps | Latest targeted regressions pass; remaining long-run matrix and platform evidence |
| TS-07 Performance | Local mixed/cheap suites and soak completed; CPU/RSS/throughput gates fail; local growth passes | Resolve measured regressions; remaining metrics and Linux x86-64/ARM evidence (2026-11-17: steady µs per request in the four-tool harness, two runs each: TypeScript 77.1, YAML 68.9, Gatling 138.1, k6 202.7, JMeter fork 178.0; five-pair and Linux runs remain) |
| TS-08 Independent review | Findings and fixes documented | Review latest fixes and final measurement methodology/results |
| TS-09 Runtime parity | Native operations, lifecycle, retry/background and CSV implemented | Broader JMX/routing/auth corpus; native seeded sleep verification passed |
| TS-10 Config/pack | Resolved configuration, assets, identities and external secret bindings | Integrated packaged parity and deployment-override coverage |
| TS-11 Types/diagnostics | Generated data types, CLI checking and local type setup | Scope-mutation/floating-promise diagnostics and complete API diagnostics |
| TS-12 Producers | Recorder/HAR/curl/JMX structured output | Representative corpus round-trips, failures and unsupported-conversion coverage (2026-11-17: recorded output reads extracted values as `vu.vars` and uses header-set constants with no `after`; the 658-request recording converts; corpus coverage remains) |
| TS-13 Studio completion | Structured editing and recording/result mapping available | Remaining workflows/forms and complete producer-to-validation acceptance (2026-11-17: explorer remove, duplicate and add step, and flow, test and profile forms added; "Disable" is refused; target validation remains) |
| TS-14 Fixtures/docs | Maintained TS counterparts, type checks and updated user docs | Final fixture parity and API/documentation audit after runtime changes |
| TS-15 YAML retirement | **Done 2026-11-17 by the owner's decision**, with the acceptance gates (TS-09–14, runtime, Studio and performance) not all closed; they stay open | Open gates as listed in this page |
| TS-F1 Browser Studio | Loopback server and browser transport implemented | Remaining desktop/agent workflows and browser parity |
| TS-F2 k6 converter | Bounded converter implemented with explicit rejections | Broader supported-subset evidence; no general k6 compatibility claim |
| TS-F3 Imported helpers | Optional bare `sleep()` helper deferred | Scope propagation evidence before adding convenience API |

## Loader and authoring tooling

Implemented in `crates/bt-plan/src/typescript.rs`:

- Rust Oxc parsing, semantic binding checks and TypeScript stripping. Static local imports,
  named/default/namespace exports and re-exports are bundled without Node in the runtime.
  Directory entry resolution prefers `breaktest.config.ts`. Unsaved buffers are supported.
- Static check does not execute configuration. Execution uses an isolated evaluator supplied
  by the engine, then validates resolved JSON against the native Rust model. Unknown native
  configuration fields fail validation. `flow` options are checked by the host shim.
- Imported flows are lowered to stable module/export references and normal native workload
  configuration. Bare default flows and colocated `export const options` are supported.
- `env(name, fallback?)` sees only explicit configuration inputs, never ambient process.env.
  Inputs are snapshotted for worker module initialization and are **non-secret build inputs**:
  they become part of the resolved scripts/package. Do not supply credentials through this API.
- Each worker shares a module cache keyed by project bundle and input snapshot. Three-flow
  tests verify a shared module initializes once. Configuration is resolved once by the CLI;
  module top-level initialization still runs on each worker. If a config module also exports
  a flow, its top-level code runs during that module initialization; workers do not use it to
  re-resolve the workload. Keep side effects out of module/config scope.
- Request source attribution follows semantic bindings for imported flow callbacks,
  renamed receivers, lifecycle/background callbacks, immutable aliases and typed VU helpers.
  Original UTF-8 spans and module hashes let Studio reject stale positions. Ordinary objects
  named `vu` are not instrumented. Unsupported computed/destructured/reassigned receivers get
  diagnostics; untyped helpers across module boundaries need an explicit `VU` annotation.
- Per-module generated source maps and original source/call metadata are retained. Runtime
  request-result positions use the injected original spans. Full arbitrary stack-trace mapping
  through module wrapping/instrumentation is not yet implemented; the emitted maps alone must
  not be described as a complete debugger integration.
- Packed `.btz` files contain resolved native JSON, modules, maps, metadata and known assets.
  Listing the archive does not evaluate configuration. Literal CSV paths, native profile
  file references and explicit `defineProject({ assets: ["data/file.json"], ... })` paths are packed; dynamic assets and path/symlink escapes are rejected. Private
  key/certificate embedding is rejected by this path. Metadata records flow identities,
  file roles/checksums, original/resolved config hashes and the nonsecret-input hash.
- `secrets: ["NAME"]` declares required runtime bindings. Config `secret("NAME")` produces
  a native parameter template for profile fields supporting templates; imperative flows
  use `vu.secret("NAME")`. `--secret NAME=VALUE` or `--secrets runtime-secrets.json` supplies
  values after config evaluation. Archives store names only and require fresh bindings when
  executed. Ordinary `env()` inputs remain serialized nonsecret inputs. This feature does not
  redact wire-data capture: requests/responses can contain values actually sent to the server.
- `packages/breaktest/index.d.ts` provides callback/generic API types;
  `packages/breaktest/native.d.ts` is generated from the Rust JSON Schema. Generate it with
  `cargo run -p bt-plan --example typescript_types`. The drift test enforces synchronization.
  `examples/typescript` contains a typed purchase flow and profile/test configuration.

Current module restrictions: local project files and `breaktest` only, no npm/Node imports,
cyclic imports, dynamic imports or top-level await. Module bundling does not implement general
ESM live binding semantics for reassigned exported primitives; module state is required to be
immutable. The implementation currently repeats bundle source text in individual native flow
scripts even though runtime module initialization is cached. Large-project source/compile
memory and startup must be measured before claiming the corresponding gate passed.

Verification: thirteen loader integration tests cover import/typing removal, static no-evaluation,
unsupported constructs, unsaved buffers, standalone options, resolved archive opening, explicit
inputs/assets, generated type drift, shared module identity and source injection. The example
passes strict TypeScript checking with the repository's TypeScript compiler. These tests use
Node as a development-time JavaScript oracle; production execution uses the embedded engine.

## Runtime and integration

The async runtime uses native HTTP, extraction, checks, cookies and reporting. Supported
operations include requests, explicit sleep, transactions, deferred `vu.parallel`, ordinary
JavaScript promise composition, retry attempt buffering, background lifecycle controls,
native CSV and per-user setup/state/teardown. `after(response, sample)` runs synchronously
before finalization. Manual failures and hook exceptions change the original sample; the
resolved response verdict reflects the finalized result. Body access requires `response:
"keep"`, and text/JSON are created on demand. Expired handles reject subsequent access.

Promise contexts carry transaction/attempt ownership. Closing scopes reject new descendant
operations and drain existing work under an absolute deadline. Canceled dispatched requests
publish a failed sample once. Detached promise rejections fail the owning invocation.
Script/lifecycle failures appear as `scriptErrors` and diagnostic events, not fabricated HTTP
requests; the CLI exits unsuccessfully for those failures. An unsafe V8 interruption or
asynchronous after-hook activity deliberately fails the worker/run.

Responses use a shared JS prototype with lazy extraction/body access. Native weak handles
reclaim unreachable payloads during an invocation; V8 accounts for retained native bytes.
Weak cache references preserve deterministic cache clearing for live handles at scope close.
Two 66,001-request tests cover discarded handles and text/JSON access within one invocation,
including a live cached response that must survive GC. Explicit safety limits still reject
more than 65,536 live handles or 64 MiB of retained native response payload per invocation;
these are not total RSS ceilings. `releaseBody()` releases bytes and caches early.
`FinalizationRegistry` is unavailable in flows because its user callbacks run outside the
owned execution lifecycle; internal V8 weak finalizers do not execute user callbacks.
`keepOnError` is explicitly rejected.

Twenty-nine runtime integration cases cover failures, ownership, cancellation, response
expiry, hooks, retries, lifecycle, CSV and rejection handling. The independent findings and
fix dispositions are in [INTEGRATION-REVIEW.md](INTEGRATION-REVIEW.md); these tests do not prove
all JMX corpus or routing/auth parity.

## CLI, Studio and producers

`bt run`/`validate` accept TS projects; `bt check` is static and explicitly does not resolve
configuration. `bt check --typecheck` invokes the project's TypeScript compiler. `bt init-types`
writes local declarations and a tsconfig without overwriting existing files. `bt pack` writes
a resolved archive: `--params` evaluates the configuration with a parameter file's values,
`--include` adds project files by glob (inside the project folder, no links out of it), and
`--include-secrets` lets key and certificate files in, each named in a warning.

`bt studio <project>` serves embedded Studio assets on loopback with a confined project file
API, same-origin checks, revision checks, recording/import commands and validation events.
Studio parses TS without executing it, outlines imported flows and nested control statements,
edits supported properties with source revisions, and maps injected request spans/recording
IDs. Unsupported source stays in the editor. The bundled TypeScript compiler increases the
main frontend asset to roughly 5 MiB before compression. Browser chat agents and some desktop
project-import/translation commands are not yet implemented by the HTTP transport.

Recorder/HAR/curl and JMX producers emit structured TS. The emitter preserves native
checks/extraction, recording IDs, parallel limits and supported lifecycle/after scripts.
Legacy after scripts use a compatibility facade; attempts to force success fail conversion.
The CLI integration suite executes emitted after failures and variable propagation through
V8, HTTP and the JSON recorder, plus real packing, curl/k6 output and stale browser saves.

`bt import-k6` implements a deliberately bounded conversion, including async propagation for
supported calls. It rejects incompatible checks/shared state and unsupported options instead
of claiming general k6 parity. Converted JavaScript compatibility output uses `@ts-nocheck`;
the existing benchmark with post-request checks requires manual migration.

Maintained shop/uploads/benchmark examples have TypeScript counterparts and strict type checks.
Their YAML references were deleted on 2026-11-17 (the examples are TypeScript only). Native seeded sleep support has now been
implemented and verified against native seeded distributions; shop and benchmark examples
use it for random think intervals. Ordinary JavaScript
`Math.random()` remains outside the native plan seed and must not be described as reproducible
through it.

## Request ids

A request option `id` is the stable identity of a request (`packages/breaktest/index.d.ts`); `rec` is its
deprecated spelling, still read everywhere: the compiler pass lists both as changing options, the runtime
(`exec/jsflow.rs`) takes `id` over `rec` when both are given. HAR/recorder output writes `id`, made from the request
(`api-csrf`, `post-api-orders`). `Project::duplicate_ids` warns, in `bt check`, about two request call
sites with one literal id; Studio's outline check does the same. Validation samples keep their wire
field `rec`.

## Acceptance status

The implementation is reviewable and runnable, but the full migration is **not yet accepted**.
YAML was retired on 2026-11-17 although the plan's gates had not all passed. Remaining work includes arbitrary runtime
stack-trace mapping, broader producer/JMX parity, remaining Studio workflows,
scheduler/allocation measurements and required Linux platform evidence. Benchmark
results must be interpreted against the pre-agreed budgets, not used to waive them. The
measured mixed-HTTPS CPU and RSS regressions already prevent performance acceptance;
unmeasured gates remain open independently.

## Final coordinator verification

The eight affected Rust packages pass **464 tests**, run serially after the final runtime
review fixes. This includes module initialization watchdogs/rejections, overflow handling,
seeded sleep and compound durations, plus nine real CLI integration cases. Strict TypeScript
checking passes for typescript/shop/uploads/benchmark-rust examples. Studio previously passed
308 tests, checking and production build; the embedded browser UI was rechecked for nested
transactions, parallel branches, requests and after hooks.

One rerun found an HTTP test reading until EOF after Host rejection, which can observe a
legitimate TCP reset with unread request bytes. The test now reads the declared response
length; the full suite then passed. An earlier native background timing assertion passed
in isolation and in the serial suite. Neither issue was hidden by relaxing runtime checks.
