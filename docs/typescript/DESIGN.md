> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# TypeScript authoring design

TypeScript is the intended authoring language for flows, tests and profiles. Rust remains
responsible for configuration validation, workload scheduling, HTTP, native extraction and
checks, cookies, recording and reporting. The implementation is available but migration is
not accepted: follow the [current plan](../PLAN-TYPESCRIPT.md) and
[implementation status](IMPLEMENTATION.md). Precise observable semantics belong in the
[execution contract](EXECUTION-CONTRACT.md), not this rationale.

## Why change the authoring language?

YAML expresses a request tree well. Programmable flows already combine that tree with
`${...}` templates, `${= ...}` expressions and JavaScript strings. That split makes ordinary
imports, refactoring, control flow and IDE assistance awkward. TypeScript puts those tasks
in one familiar language without moving the HTTP engine into JavaScript.

The tradeoff is real: arbitrary code is not a guaranteed tree, static checks know less
before execution, and every TS run pays embedded-runtime and continuation costs. Current
measurements exceed accepted budgets. Developer familiarity alone does not justify those
costs or losing the recording workflow used by performance engineers.

## Authoring surface

A project has a `breaktest.config.ts` exporting `defineProject(...)`, profiles and tests as
plain data, and imported `flow(options, async vu => ...)` modules. Small projects may use a
default flow and colocated options. See the [complete purchase example](../../examples/typescript)
and [current declarations](../../packages/breaktest/index.d.ts).

- Requests use `await vu.get(...)`, `vu.post(...)` or `vu.request(...)`. Native `check` and
  `extract` options stay in Rust. Assign the returned response only when subsequent code
  needs it; an unused response must not trigger eager payload conversion into JavaScript.
- `after(response, sample)` is a synchronous general post-response hook. It may update state
  and use `sample.fail(...)` for manual validation before exactly-once sample publication.
  Failures are monotonic; later code after `await` cannot change a published sample.
- Response data is accessed lazily. Body access requires `response: "keep"` and explicit
  `text()`/`json()` calls. Keeping a handle in user state does not extend its owned lifetime.
- `vu.parallel([() => ...], options)` takes deferred branches so the engine can control
  launch limits and cleanup. `Promise.all()` keeps ordinary eager JavaScript composition
  and rejection semantics; it does not acquire a batch concurrency policy.
- `vu.transaction`, retry/background scopes and per-user lifecycle hooks express owned
  work. Their exact draining, cancellation and error behavior is specified in the contract.
- `await vu.sleep(...)` suspends work through native scheduling. Omitting `await` does not
  suspend a flow. A bare imported `sleep()` is optional future ergonomics and would require
  proven scope propagation; it must not depend on one global current user.

User state belongs in `vu.state` or per-invocation locals. Module scope is shared per worker
and must be treated as immutable: `const` does not make referenced objects immutable.
The shared worker model avoids one V8 context per user, but requires explicit lifecycle,
ownership and fairness guarantees. Static diagnostics cannot prove arbitrary-code isolation.

## Loading, checking and distribution

The Rust loader strips TypeScript and resolves local project modules; Node is not required
at execution time. The supported subset deliberately excludes npm/Node dependencies,
cycles, dynamic imports and top-level await. See implementation status for bundling limits.

`bt check` parses/checks imports without executing configuration. `--typecheck` invokes the
project's TypeScript compiler. Execution evaluates configuration in a bounded context,
then validates plain data against Rust definitions. Generated data declarations and
hand-authored callback types serve different purposes; runtime checks still protect
untyped or invalid inputs.

Packing resolves flow module/export references and stores native configuration, modules,
assets, source metadata, versions and hashes. Listing a package must not execute arbitrary
configuration. Explicit `env()` inputs are nonsecret serialized build inputs. Runtime
secret bindings are declared by name and supplied separately; config `secret()` produces a
native parameter reference, while imperative flows use `vu.secret()`. This separation does
not redact data actually sent on the wire from request/response capture.

## Studio is a required product constraint

Recorded and Studio-produced flows use a recognizable structured form. Transactions,
requests with literal options, deferred parallel branches and sleep calls can appear as
explorer nodes. Unsupported or dynamically constructed code remains visible and editable
as code. Forms must decline edits they cannot make safely.

The loader uses Rust Oxc; the current Studio adapter uses the TypeScript compiler API.
They preserve a shared source-identity interface rather than claiming one parser
implementation. Targeted edits preserve surrounding comments and formatting, check the
current revision and retain recording IDs. Result mapping uses original module/hash/span
identity; a line number alone cannot identify same-line calls or repeated helper callers.
General debugger stack mapping remains separate work.

The decisive acceptance loop uses a real recording of hundreds of requests: record → TS →
Studio correlation/reorder/helper/formatter edits → validate → compare with recording.
Unit tests and the small purchase example do not substitute for that observed workflow.
Failure means revising the structured form or authoring direction, not postponing the gate.

Browser Studio (`bt studio`) is a delivery choice independent of TypeScript. A localhost
transport can serve the same UI while the desktop wrapper remains. Browser feature breadth
must not displace the recorded-flow acceptance work.

## Alternatives and migration boundary

Keeping YAML and improving standalone script files would preserve a guaranteed request
tree with less migration work. Splitting TS flows from YAML configuration would retain two
authoring languages. Permanent equal support for both formats adds maintenance cost; the
current dual-reader period exists for controlled parity and performance comparison.
A k6-compatible runtime is a different project: k6's blocking calls and isolation model do
not match this async shared-worker design. The bounded importer must diagnose unsupported
semantics rather than imply transparent compatibility.

Do not remove YAML until runtime parity, Studio usability and performance pass their
recorded gates. Existing later-phase features do not satisfy that condition by themselves.

## Evidence and historical rationale

The [script-engine report](../../benches/script-engines/REPORT.md) explains the embedded
engine choice. The [baseline provenance report](BASELINE.md) preserves historical prototype
results and their limitations. Its exploratory 8–12% CPU overhead is not a prediction for
the implemented hooks, ownership or lazy-response machinery.

Use [current measured results](../../benches/typescript/RESULTS.md) and the
[pre-agreed numeric budgets](GATE-0-REVIEW.md) for acceptance. The
[integration review](INTEGRATION-REVIEW.md) records correctness findings; the
[steering review](STEERING-REVIEW.md) requires shared-code baseline checks, profiles and the
real Studio gate before further feature expansion.
