# TypeScript execution contract — TS-00

Status: Phase-0 design contract, 2026-11-16. This defines intended behaviour, not implemented
runtime support. On conflicts, this contract supersedes older proposal sketches; the coordinator
recorded review decisions and acceptance in GATE-0-REVIEW.md (now in the git history), as are
the proposal, the Phase 0 API declarations and type fixtures; the current declarations are
[`packages/breaktest/index.d.ts`](../../packages/breaktest/index.d.ts). Inspected baseline
HEAD: `4c9f32169172bb390be95b28a23ffe213fe3a1a1`; the working tree also contains unrelated
benchmark changes. The declaration file covers the initial slice plus lifecycle interfaces;
its configuration types intentionally cover the example subset, not every existing option.
Deferred declaration surface includes request report filters, CSV/random/counters, advanced
extractor match modes, HTTP configuration and open workloads. Their existing data semantics
remain the migration baseline; TS-09/10/11 complete signatures before those features migrate.
The lifecycle signatures included here reserve the required ownership/error boundaries.

## Decisions and API boundary

- Keep `await vu.sleep("1s")`. No implicit awaits and no blocking JavaScript sleep. Imported
  `sleep` is deferred until implicit scope propagation is demonstrated.
- `flow(options, body)` creates an opaque definition. Export it from a local module; config
  references it by import. The loader registers module/export identity; anonymous computed
  flow definitions in config are rejected until they can be given reproducible identities.
- Request promises return lazy host-backed handles; assignments do not copy HTTP responses.
- `after(response, sample)` is one general synchronous response hook. `sample.fail(message)`
  monotonically adds a failure. There is no `sample.pass()` or separate `validate` hook.
- `vu.parallel(branches, { concurrency })` owns a batch scope. A branch is a deferred callback,
  or a request written directly in the array literal (`vu.get(…)`), which is the same branch
  (see Parallelism). `Promise.all` retains ordinary JavaScript semantics and has no implicit
  batch scope.
- `onError` is `continue | stop | stopUser | stopTest`; default `stop`. `stop` retains YAML's
  meaning: end this iteration, not the user. The last two spellings expose existing compiled
  engine outcomes explicitly rather than overloading `stop`.
- No Node globals or arbitrary filesystem/network module capabilities. Local imports plus
  the `breaktest` host module form the initial loader surface. Configuration inputs and asset
  reads are explicit loader capabilities, separate from VU HTTP operations.

## Ownership and lifecycle

A worker owns a V8 context and module instances. Module objects are shared by its users.
`const`, linting and freezing selected objects are not isolation guarantees. A flow's
`state()` factory must return a fresh object per user; setup runs once before iterations,
then each invocation gets fresh locals. `vu.state` persists until that user ends. Teardown
runs once on normal/graceful user termination, including setup failure, with whatever state
was initialized. State-factory failure prevents setup, teardown and user startup and is a
run configuration error. Setup failure ends that user regardless of the flow continue policy.
This includes a failed request, native check, manual after failure or an uncaught setup exception; catching a request
rejection does not erase that failure. A setup retry that eventually succeeds restores the
pre-attempt setup verdict just as it restores an enclosing transaction: recovered attempt
failures do not themselves prevent user startup. An exhausted retry fails setup. Teardown
failure records a lifecycle error but never retries teardown automatically.

Every host operation captures immutable ownership at creation:
`runId, workerId, userId, userGeneration, scopeId, iterationId, branchId, transactionAncestry,
retryAncestry, sourceCallId`. Resolve the owning scope from the actual callback/continuation,
not a single mutable global current user/transaction. `VU` instances are bound to a user;
a saved instance used by a different user or ended scope rejects. Reusing state between
workers is unsupported. Seeded RNG and CSV sharing remain explicit native services;
`Math.random()` is not the seeded plan RNG.

Scopes form a tree and transition `open → closing → closed`. Closing refuses new host
operations, owns cleanup, then invalidates handles. No child may extend a closed parent except
an explicitly registered background scope under its documented keep policy. Lifecycle hooks
have distinct scopes, not a resurrected iteration scope. State mutations already made before
failure are not rolled back. Awaited callback return values are ordinary JS values.

## Error policy

The table is for foreground requests outside retry. Checks and after failures are **sample
failures**; transport and arbitrary JS failures are **rejections**. Sample failure is never
made successful by catching a later rejection.

| Event | continue | stop (default) | stopUser | stopTest |
|---|---|---|---|---|
| Successful response/checks/hook | Resolve response | Resolve response | Resolve response | Resolve response |
| Failed native check, sample.fail, or caught hook exception | Finalize failed sample; resolve response | Finalize; latch end-iteration and reject | Finalize; latch stop-user and reject | Finalize; latch graceful stop-test and reject |
| Transport failure, no usable response | Finalize failed request; reject TransportError; caller may catch and continue | Finalize; latch end-iteration and reject | Finalize; latch stop-user and reject | Finalize; latch graceful stop-test and reject |
| JS exception outside a hook, caught by user | Ordinary JS catch; enclosing transaction crossing the exception remains failed | Same, unless a stop action is already latched | Same | Same |
| JS exception escapes flow | Record flow diagnostic; end invocation and allow next iteration | Record diagnostic; next iteration | Record diagnostic; end user | Record diagnostic; stop test gracefully |
| Explicit vu.stop(scope) or external cancellation | Requested scope action overrides policy | Same | Same | Same |
| Unsafe V8 termination/recovery | Fail run, never silently resume potentially corrupted context | Same | Same | Same |

A latched engine action cannot be undone by `catch`. Later host calls reject ScopeClosedError;
the runner discards a nominally successful return from a scope already marked for termination.
Flow/lifecycle diagnostics are execution errors, not fabricated HTTP samples. They count in
run outcome independently of request reporting filters. A transaction crossed by an uncaught
callback rejection is failed; catching inside its callback does not itself mark a transaction
failed unless a child sample or explicit engine failure already did.

A request inside retry first applies attempt policy: any failed request/check/hook or uncaught
callback error ends the attempt, regardless of `onError`. Caught JS errors with no failed sample
do not force retry. The failed-attempt latch prevents subsequent operations even if caught.
After bounded cleanup, retry starts the next attempt. `times` means extra attempts;
`wait` defaults zero, `backoff` defaults 1 and must be at least 1. On success return
`{ ok: true, value }`. Exhaustion with `continue` returns `{ ok: false, error }`; other policies
latch their action and reject. This avoids pretending a failed callback produced a generic T.

`report: all` retains every attempt's finalized samples; `report: last` retains only the
successful/final attempt. Earlier attempt results are buffered and dropped, never retracted
from the writer. An enclosing transaction's failure state is restored to its pre-retry state
between attempts; bytes also restore under `last`, as in current Rust retry logic. Therefore
an eventually successful retry can leave its outer transaction successful despite earlier
failed attempts, while all reported failed request samples remain failures.

## After hook and writer boundary

The order is request completion → native extraction/checks → after → finalization → recorder
handoff → policy action → promise settlement. Recorder handoff may buffer/filter rather than
write immediately (retry/report policy). Each attempted request is finalized once; a reportable
sample is emitted at most once. No writer sees a provisional success that is revised later.

- Run after exactly once with a usable response, even if native checks fail; skip it on a
  transport failure with no usable response. Partial bodies from failed transfers are not
  usable response handles in the initial API.
- `sample.fail` appends bounded diagnostics and does not throw. It cannot edit status, timing,
  body or prior failures. Hook exceptions append an `after-script error` diagnostic to the
  same sample; invalid JSON access therefore fails that request, not a separate script sample.
- Async callbacks are forbidden. API types use return `undefined`, not `void`, because TS
  otherwise accepts async functions where a void callback is expected. Runtime checks remain
  mandatory for unchecked JS and thenables. Do not invoke an identified async callback.
- A callback that nevertheless returns a thenable has violated the synchronous contract.
  Invalidate its scope token/sample context immediately. Suppress any delayed host operations
  and observe promise rejection. Since its continuation can still mutate ordinary JS objects,
  token invalidation alone is not isolation: fail/retire the affected worker and fail the run
  if pending user code cannot be proved safely suppressed. Do not resume that worker silently.
- Scheduling deferred JS work from a hook (including Promise.then/queueMicrotask while returning
  undefined) is also forbidden. A return-type check cannot detect this. The runtime must track
  microtasks created in hook scope or otherwise demonstrate safe suppression; if it cannot,
  this is a failed feasibility gate, not a claim of isolated synchronous execution.
- Host requests, sleep, parallel, background and retry are forbidden inside the hook, including
  indirect calls through helpers. General-purpose means bounded response processing and state
  updates. Logging is allowed. sample context expires on hook return; later fail calls throw
  ScopeClosedError and cannot alter the frozen sample.
- HTTP duration ends when native HTTP completes. `afterDuration` measures hook wall time
  separately; transaction wall time includes hook processing. Queue and continuation delays
  have separate diagnostics, not silently added to native HTTP response duration.
- Request reporting filters govern publication, not truth: an unreported failed request still
  fails its enclosing transaction, subject to retry restoration above.

## Parallelism, deadlines and cancellation

Branches are deferred callbacks. A request call written directly as an element of the array
literal of `vu.parallel([...])` — `vu.get|post|put|patch|delete|head|request(…)` on a VU
receiver — is a branch too: the module loader compiles it as `() => vu.get(…)` (a static
source rewrite at load time, nothing at run time), so both spellings are one runtime path and
behave identically: the block starts the request under its concurrency limit and in input
order, it is in the enclosing transaction, its `after` hook and native checks run, its failure
follows the error policy below, and its response handle has the same lifetime. As with a
callback, the request's arguments (path, options) are evaluated when the branch starts, not
when the array is built. Only that syntactic form is rewritten. A promise in the array that
was not written so (a request made earlier, `urls.map(u => vu.get(u))`, a spread, a computed
array) has already started when it was created: the block awaits it with its branches,
outside the concurrency limit, and its rejection is a branch rejection; it never reorders or
delays it. Any other element that is neither a function nor a promise fails the block before
it launches work. The types accept a callback or a request promise per element; a pause or
other operation in a block is written as a callback. Optional concurrency is a positive
integer; absent means all branches eligible. Invalid options fail before launching work. Empty input resolves `[]`.
Concurrency counts active callbacks in this batch, not nested requests globally. Results keep
input order, with tuple inference for literals. Each branch owns its operations and ancestry;
parallel itself emits no transaction sample.

The first observed callback rejection stops queued callbacks from launching, drains active
branches, then rejects that error. Subsequent errors are observed and retained as diagnostics.
A native/manual sample failure under `continue` is not a rejection. A latched control action
wins over the branch error as the enclosing scope outcome, but does not automatically mean
forced cancellation. Apply this cleanup matrix consistently to parallel and enclosing scopes:

| Cause | Launch gate | Already active native work | Completion |
|---|---|---|---|
| Ordinary branch rejection | Close batch gate | Bounded drain | Reject first observed branch error after cleanup |
| Local stop/end-iteration or stop-user policy | Close affected scope and descendants | Bounded drain | Apply latched iteration/user action after cleanup |
| stopTest or external graceful stop | Close affected run scopes | Bounded drain | End run after cleanup and bounded teardown |
| Forced user/test cancellation or background endIterationNow | Close affected scope and descendants | Cancel immediately, then bounded cancellation join | Apply forced action; teardown may be skipped when unsafe |
| Drain deadline expires | Remains closed | Cancel immediately, then bounded cancellation join | Preserve original failure/control action and append timeout diagnostic |

For ordinary branch rejection, only the batch launch gate closes: already-active callbacks
may finish their awaited sequences within the drain deadline. For a latched scope stop,
closing that scope forbids new requests from continuations; only already-dispatched native
work and its safe finalization drain. Waiting or queued branches do not launch in either case.
JavaScript Promise.all can reject earlier; enclosing scope cleanup still owns its operations.
Unawaited operations at scope exit are diagnosed and drained/cancelled, never silently moved into a new iteration.

Proposed initial numeric safety defaults (configuration contract, not measured performance):

| Limit | Default | Behaviour |
|---|---:|---|
| Synchronous JS/after execution | 5 s per uninterrupted entry | Interrupt; finalize hook failure when safe, otherwise fail worker/run |
| Closing-scope drain deadline | 5 s | No new work; cancel remaining native operations when deadline expires |
| User teardown total deadline | 5 s | Cancel and record lifecycle error; no repeated teardown |
| Forced native cancellation join | 1 s after cancellation | If resources cannot be safely released, fail run rather than detach work |
| One retained HTTP response body | 16 MiB | With explicit `response: "keep"`, fail request with retention-limit diagnostic. Default retention leaves the body unavailable (`BodyUnavailableError` on read) without failing the request. Never expose a truncated successful body |
| Compiled dynamic shape cache | 4096 entries per worker | Evict unused least-recently-used entries; live operations retain safe references |
| Diagnostic messages | 64 per request, 4 KiB UTF-8 each | Append truncation indicator, preserve failed verdict |

These limits are resolved run configuration (finite positive overrides), not arbitrary hidden
constants. The loader validates them; pack records them. Microtask fairness needs a separate
bounded scheduler design; the 5 s watchdog is a failure bound, not an acceptable scheduling
pause or a claim that V8 already supports per-user interruption. Phase 1 must demonstrate it.

During a load run, Studio Stop (or `stop` on control stdin) ends sleeps and rate-limit
waits immediately. Requests already in flight finish under their request timeouts. The
engine records their results, skips subsequent flow and teardown steps, and flushes output.

Cancellation before native request dispatch produces an execution cancellation diagnostic,
not an HTTP sample for unsent work. Once dispatched, cancellation finalizes one failed request
with a cancellation diagnostic and the elapsed native time, except when the test is ending: a
request cut off by the duration's hard stop, by a scripted stop of the test (
`vu.stop('test')` or `onError: 'stopTest'`, for background branches that
`onTestEnd` cancels), or by Stop in a validation is interrupted, not failed. It is no sample (not
in errors, transactions, the CSV, BreakTest DB or the exit status) and is counted only in the
summary's `interrupted`. Its transaction, also cut off, is not published. Users that finish
their iteration on a ramp down are not cut off. A cancellation caused by a failure stays a failed
request: a per-request timeout, an error policy closing a scope or a `vu.parallel` block, a
background branch cancelled at the end of an iteration that its owner's failure ended
(`onIterationEnd: 'cancel'`), the closing-scope drain deadline. The runner decides this on the
cancellation path only (a per-user flag set just before it drops the flow at the hard stop or
Stop); the request path is unchanged. If a response is complete but its
hook is skipped due to cancellation, it cannot be finalized successful. Graceful stop permits
already in-flight work/finalization to finish until the drain deadline, forbids new work, then
runs teardown. Forced stop cancels operations and may skip JS finally/teardown if safe execution
cannot be guaranteed; record that omission. Never promise arbitrary JS finally always runs.

## Response handles

The promise resolves a small read-only host handle. No body, header collection or extraction
map is eagerly serialized into JS. Scalar getters read status/duration; header(name) converts
one value; extracted.key converts one declared value. Native writer input remains in Rust.
Enumeration of extracted values, if implemented, explicitly materializes accessed values.
Missing extraction values are undefined; keys are inferred in the declaration API. An extractor
with `which: "all"` reads as a fresh `string[]` per access (see "All matches" below).

HTTP calls retain bodies when the script consumes the result or supplies an after hook.
The handle exposes the final prepared request through `request`. Standalone awaited calls
skip the handle when they have no after hook. Explicit `response: discard` disables body
reads even when checks or diagnostics need bytes.
text() and json() materialize only their requested representation and cache it; repeated json()
returns the same JS object, whose mutation never changes native bytes. No automatic deep copy
or freeze of returned parsed JSON is promised. releaseBody() invalidates subsequent body reads
and clears native/cached body references; explicit copies already saved by user code survive.

Handles belong to their owner scope: foreground iteration, setup/teardown, or an explicit
background branch. They expire when that scope closes (a kept background therefore owns its
own lifetime across foreground iterations). All native-backed access after expiry throws
ResponseExpiredError; already copied strings/objects remain ordinary JS values. Storing a
handle in vu.state does not keep native memory alive. Keeping user-copied JSON in state is
user-managed memory. Access without retention throws BodyUnavailableError.

## User variables (`vu.vars`)

`vu.vars` is the one place for a user's variables, by name, as text. When the user starts its
first flow (setup or iteration) it holds every variable the YAML runtime gives that user at that
point: the variables of the profile the flow runs with and the values of the profile's value
files, with templates resolved per user exactly as for a YAML plan (`${param(name)}` reads
`--param`/parameter files, `${env(…)}` and other functions), then the flow's `overrides.variables`, then
the first row of the profile's CSV files. At the start of every later iteration the next CSV row
is stored again (only the CSV columns; other entries are left as they are). This is done once per
user start and once per iteration, never per request. Not included: values a native `${store(…)}`
or a script's `vars.put` sets later (YAML-only mechanisms), and data a flow reads itself with
`vu.csv()`.

CSV rows (profile `files` and `vu.csv()`/`csv()`) follow one width rule, applied when the file
loads so the per-row path is unchanged: blank lines are skipped; a row with fewer fields than
the columns has `""` for the missing trailing columns (JMeter would keep the previous value); a
row with more fields keeps only the columns. Each of the two cases is reported once per file on
stderr as `warning: CSV <file>: line N ...` (first offending line, number of rows). A row object
has exactly the file's columns as own text properties. During `bt validate` (and only then) the
object returned by `vu.csv()` is a guard that throws `CSV <file> has no column "x" (columns: a,
b, ...)` when a column the file lacks is read; load runs return the plain object, so such a
read is `undefined` there.

When a response of a request with `extract` has been received and extraction ran, every
extracted name that has a value is stored as `vu.vars[name]` (a string), replacing any profile
value of that name. A name without a value (no match, no default) keeps its previous entry; an
all-match extractor always stores its array (below).
Values are stored before the request's promise settles and before its `after` runs; this holds
for requests in transactions, parallel branches, retry attempts (failed attempts included) and
background flows, for responses that fail their checks, and for requests whose result is
discarded. A request without a response stores nothing.

The object belongs to the user, like `vu.state`: kept across iterations, shared with the user's
background flows, and never seen by other users. Concurrent requests that store the same name are
last-writer-wins, in the order their responses complete. Code may assign entries
(`vu.vars.token = "…"`); an assignment is seen by the flow only, not by native `${name}`
templates. `response.extracted` is unchanged: it reads only that response's values. `vu.state`
remains for user-defined typed state.

The type is `Record<string, string>` (with the all-match names of `ListVars` as arrays, below), so `vu.vars.thinkMin` can be sent as a header value, a
query value, a path or a pause bound as it is. A name that was never set reads as `undefined` at
run time. A request whose path, header value or query value is `undefined` therefore fails
before it is sent, with an error naming it (`header "x-csrf-token" is undefined`,
`query parameter "q" is undefined`, `request path is undefined`) instead of leaving the header
out or sending the text "undefined" (before, an undefined header or query value was left out
silently; to leave one out, leave it out of the object, for example with
`...(token ? { "x-token": token } : {})`). The check is made where the engine reads those values, so it
costs nothing per request. A template literal (`` `/orders/${vu.vars.id}` ``) has already turned
`undefined` into the text "undefined" before the request sees it; that cannot be detected.

### All matches (`which: "all"`)

An extractor with `which: "all"` (or the older `match: "all"`) gives a JavaScript array of
strings, in `vu.vars[name]` and in `response.extracted[name]`:

- every match, in the order the extractor finds them; a match that holds a newline is one element;
- nothing matched and a `default`: `[default]` (the default is one value, as it is for any other
  extractor); nothing matched and no default: `[]`. A required extractor (the default when there is
  no `default`) also fails its request then; `vu.vars[name]` is `[]` either way. Unlike a
  one-value extractor, an all-match name is always replaced, so an earlier, longer list never
  survives a request that found nothing.
- no numbered JMeter names: `name_1 … name_N`, `name_matchNr` are not written in a TypeScript flow,
  also not with `compat: "jmeterNames"` (which has no effect there). `.length` is the count and
  `name[i]` is a match. No `name_rand` either: the JMeter fork's Regular Expression Extractor
  writes it with Match No. -1 (one match, picked once at extraction time, removed first on every
  run); a flow picks from the array itself, or uses a second extractor with `which: "random"`.

`vu.vars.items[1]`, `vu.vars.items.length` and `for (const id of vu.vars.items)` work directly; the
old `vu.vars.items.split("\n")` no longer applies. Code may replace the array or assign a string.

Native reads of the variable inside the same request's options (an extractor or check with
`from: { variable: "items" }`) still see the matches joined one per line, the value the engine
keeps in its slot; that is the only native reader in a TypeScript flow, whose request options are
literal values (no native `${items}` substitution).

Cost: only an extractor with `which: "all"` pays for the array. The engine already collects its
matches in a vector for the joined value; the response hook moves that vector into one shared
`Rc<[String]>` (no copy of the strings) that both `vu.vars` and the response handle hold, and V8
strings are made only when the flow next enters V8 (for `vu.vars`) or reads
`response.extracted[name]`. Every other extractor runs exactly as before.

Types. `response.extracted[name]` is `string[]` for an extractor written with `which: "all"` (or
`match: "all"`), inferred from the request's options, and `string | undefined` otherwise.
`vu.vars` is `Record<string, string> & ListVars`, where `ListVars` is an empty, augmentable
interface of "breaktest". Studio's language service adds every name that an `extract: { name: {
…, which: "all" } }` object of the project writes, as `string[]` (`string | string[]` when another
extractor writes the same name as text), so `headers: { x: vu.vars.token }` stays a string, and
`vu.vars.items[9]`, `.length` and `for … of` check as an array while `headers: { x: vu.vars.items }`
or `vu.vars.items.split(…)` are type errors. Outside Studio, `bt init-types` writes the same
declaration to `vars.d.ts` and `bt check --typecheck` rewrites it before running `tsc` (only a file
that starts with the generated marker line). An extractor built at run time is not seen; declare
it with `declare module "breaktest" { interface ListVars { items: string[] } }`. Rejected: a typed
accessor `vu.list(name)` beside a `Record<string, string>` (the array would still be typed as
text, so `vu.vars.items[9]` would type-check as a character and `.length` as the text length:
misuse would be silent); one interface with an index signature `[name: string]: string` and
`items: string[]` (not allowed by TypeScript); a looser index type `string | string[]` (every
ordinary variable would need narrowing before it can be sent).

YAML plans, removed on 2026-11-17, kept a different form: an all-match variable was the matches
joined one per line, with numbered names under `compat: jmeterNames`. Their reference
(`docs/FEATURES.md`) was removed with them and is in git history.

## Background compatibility

The initial runtime slice need not implement background, but its ownership must allow it.
Defaults mirror YAML: onIterationEnd stop; ifRunning skip; onError continue; onTestEnd stop.
A stable explicit key identifies repeated starts. stop means finish the request in flight and
start no more; cancel means immediate native cancellation; wait joins bounded completion;
keep reparents under the user and may cross iterations. Restart drains old work before starting
a replacement. No new background survives final user teardown. Error policies stop/endIteration/
endIterationNow apply to the branch as currently defined; continue cannot resume after an uncaught
JS exception, so that branch ends and records its diagnostic without aborting the foreground.
Background callbacks and the foreground can interleave writes to the same vu.state. The runtime
does not serialize these mutations or provide transactional state; users must avoid conflicting
updates (use branch-local state or explicit coordination). This is within-user concurrency, not
permission for cross-user access. A background callback uses its captured invocation/iteration
identity for reporting, even if the foreground advances; it must not infer ownership from the
user's mutable current iteration.

Background work started in retry has its own branch scope and reporting, matching current Rust
rather than inheriting a stale attempt. It must not use closed attempt handles.

## Source and package interfaces

These are serializable boundaries for loader, runtime, Studio and pack implementations:

```ts
interface SourceCall {
    id: string;                 // deterministic within this source revision
    module: string;             // normalized project-relative POSIX path
    sourceSha256: string;
    span: { startByte: number; endByte: number }; // UTF-8, half-open
    recId?: string;             // the request option `id` (or old `rec`): stable identity and recording link, preserved by edits
}
interface OperationOrigin {
    callId: string;
    invocationId: string;       // unique within run, distinguishes repeated calls/loops
    parentInvocationId?: string;
    callerInvocationIds: string[]; // helper ancestry, outermost first
}
interface FlowReference {
    module: string;
    exportName: string;
    sourceSha256: string;
}
interface PackageManifest {
    schemaVersion: 1;
    apiVersion: string;
    engineVersion: string;
    entryModule: string;
    flows: Record<string, FlowReference>;
    files: Array<{ path: string; sha256: string; role: "module" | "asset" | "sourceMap" }>;
    resolvedConfig: unknown;    // validated against versioned Rust data schema
    resolvedInputs: Record<string, string | number | boolean>;
    runtimeBindings: Array<{ key: string; secret: boolean; required: boolean }>;
}
```

Call IDs combine source hash/span/kind; they are not expected to survive arbitrary source edits.
Recorder IDs provide cross-revision recording correspondence: the request option `id` (`rec` is the
deprecated spelling; `id` wins when a call gives both) is a stable identity, unique in the project, that
never changes what is sent. Two call sites with one literal `id` are the warning `duplicate-id` in `bt check`
and Studio; a loop or a shared function is one call site. A saved run carries its source
revision/maps; Studio never blindly maps old line numbers onto a newer buffer. Before edits,
check source hash/revision. Config evaluates once; workers receive validated data and load only
flow modules. Packing lists dependencies explicitly, validates hashes and rejects path escapes
or missing local imports. Secret values are never serialized into resolvedInputs/config;
only binding references remain. Deployment bindings cannot silently change discovered flow/test
identity; overrides revalidate against the same manifest. Arbitrary functions inside resolved
configuration are rejected, except registered flow references lowered to FlowReference.

## Deliberate YAML differences and review findings

The inspected implementation is the evidence, not a promise that TS already behaves this way:

| Current behaviour / location | TypeScript decision |
|---|---|
| model/workload.rs OnError exposes continue/stop; compiled program also has stop-user/test | Preserve stop = next iteration; add explicit stopUser/stopTest names |
| exec/request.rs after_scripts permits response.ok=true to clear assertions | Monotonic sample.fail only; importer must reject/flag scripts that force a pass, never silently translate |
| exec/request.rs gates transaction contribution with reporting | Report filtering must not hide failure from transaction outcome; documented intentional semantic correction |
| exec/retry.rs buffers report:last attempts and restores enclosing transaction state | Preserve buffering/restoration; exactly-once finalization is distinct from writer emission |
| YAML continue can execute the following step after transport failure | TS transport rejects; converter must emit catch where continuation is required |
| YAML loop/step boundaries are interpreter-controlled | JS arbitrary loops require watchdog/fairness and may force worker/run failure |
| YAML background keep can cross iterations | Branch-owned response lifetime survives only within the explicit background scope |

Phase-0 validation: declaration/example compile with strict TypeScript, including expected
errors for numeric sleep, non-request parallel elements, async hooks and nonexistent extraction
keys. This is contract evidence only, not runtime parity evidence.

Phase-1 feasibility questions remain: safe V8 interruption and microtask budgeting; suppressing
invalid async hook continuations without shared-state contamination; low-allocation scope
propagation and lazy host access; native request handoff that supports finalization before
conditional writer emission. If these cannot meet the contract, return to review; do not
silently weaken the contract in an implementation subtask.
