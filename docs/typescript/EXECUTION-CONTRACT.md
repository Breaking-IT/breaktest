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
With `newUserEachIteration: true` a stopped user (setup failure, `stopUser`, `vu.stop("user")`)
ends only that user and its closed slot starts the next user after the pacing; a data file's
`onEnd: "stopUser"` running out ends the slot.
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
- `sample.fail` appends bounded diagnostics and does not throw. It cannot edit body or prior
  failures. `sample.setDuration(ms)`, `setLatency(ms)` and `setStatus(code)` replace the
  times and status the sample is recorded with (JMeter's `SampleResult.setElapsed`,
  `setLatency`, `setResponseCode`); an invalid value throws, which the hook's catch turns into
  an `after-script error`. The checks ran before `after` on the measured values, so a status
  set does not change the verdict. The recorded sample, the `sumSamples` transaction sum, the
  validation event, the results store and the thresholds use the values set; the event's
  `responseStats.measured` keeps the replaced ones. Latency is capped at the response time.
  Wall-clock transactions are unaffected. Only HTTP requests take `after`. Hook exceptions append an `after-script error` diagnostic to the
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
| One retained HTTP response body | 16 MiB | Automatic retention leaves the body unavailable (`BodyUnavailableError` on read) without failing the request. Never expose a truncated successful body |
| Compiled dynamic shape cache | 4096 entries per worker | Evict unused least-recently-used entries; live operations retain safe references |
| Diagnostic messages | 64 per request, 4 KiB UTF-8 each | Append truncation indicator, preserve failed verdict |

These limits are resolved run configuration (finite positive overrides), not arbitrary hidden
constants. The loader validates them; pack records them. Microtask fairness needs a separate
bounded scheduler design; the 5 s watchdog is a failure bound, not an acceptable scheduling
pause or a claim that V8 already supports per-user interruption. Phase 1 must demonstrate it.

During a load run, Studio Stop (or `stop` on control stdin) ends sleeps and rate-limit
waits immediately. Requests already in flight finish under their request timeouts. The
engine records their results, skips subsequent flow and teardown steps, and flushes output.

During a load run, `pause` holds the stage clock, including the test deadline. Open arrivals
and closed ramps resume from that point on `resume`. Active users continue to execute.

A validation also takes `pause` and `resume` on control stdin. While
paused, the op loop holds every operation from the first transaction start or sleep it meets
on, in order (the browser pump's wait excepted), and a browser session holds the messages its
client sends; operations and calls already dispatched complete and are recorded. On resume
the held messages are sent and the held operations run in order, and the span from the first
hold to the resume is excluded from every transaction open in the scope (the same exclusion
spans the browser glue uses for body and screenshot waits). The glue's clock
(`__browserNow`) stands still while paused, so no client timer expires. Stop while paused drops
the flow as it does otherwise. The engine prints `paused`, `resumed` and, once per pause and
flow scope, `held` (where the flow holds).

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
skip the handle when they have no after hook. Checks, extractors and diagnostics can still read the bytes they need.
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
- no numbered JMeter names unless asked for: `.length` is the count and `name[i]` is a match.
  With `compat: "jmeterNames"` (which the JMeter import writes) `vu.vars` also gets JMeter's
  `name_1 … name_N` and `name_matchNr` as text, and for a regex each match's groups as
  `name_N_g0 … name_N_gK`, because an imported script reads them; `response.extracted` keeps only
  the array. On a one-value regex extractor `compat` writes the groups of the match taken as
  `name_g0 … name_gK` and their count as `name_g`. No `name_rand` either: the JMeter fork's Regular Expression Extractor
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

## Browser sessions

A flow that calls `vu.page()`, `vu.browserContext()`, `vu.browser()` or a cookie copy drives a Playwright
browser server. Playwright's own client runs in the worker's isolate; the engine owns the
WebSocket. The rules below are what the implementation follows.

- **One session per user.** A user has one session: one connection to its endpoint (user id
  modulo the endpoint count), one browser context and one page, all made on first use.
  Parallel branches asking at once share what is being made. The session belongs to the user
  object: with `newUserEachIteration: true` every iteration has a new user and so a new session;
  with `false` the session, its context and its page live until the user ends. A context or
  page the flow creates itself is the flow's to close; the session never closes it.
- **Where.** The calls are allowed in the flow body, in `vu.parallel` branches, and in setup and
  teardown, which are scopes of the user's main branch. In `vu.background` (and on a child `vu`)
  they reject with a `TypeError`. A call needs an open flow scope and rejects otherwise. A run without a browser flow has no session and the calls
  reject with a `TypeError` naming the `browser` flow option.
- **Cookies cross only when asked.** The user's HTTP client and its context keep their own
  cookies. `vu.cookiesToBrowser()` and `vu.cookiesFromBrowser()` (same rules as `vu.page()`,
  and they make a flow a browser flow) copy one into the other at the moment of the call, with
  each cookie's domain scope (a domain cookie gets Chromium's leading dot; a host-only cookie
  stays host-only), path, `Secure`, `HttpOnly`, expiry and `SameSite`; expired cookies are left
  out and a cookie of the same name, domain and path is replaced. Nothing is copied otherwise,
  and Playwright's `context.request` is the context's, never a request sample.
- **Throttling is the user's.** `vu.browserNetwork(value)` (same rules as `vu.page()`, and it
  makes a flow a browser flow) takes what the `browser.network` setting takes, checked by the
  same code, and rejects with its message otherwise. The value is kept on the session: every
  open page of the user's contexts gets it before the call resolves, every page opened later
  gets it when it is attached, and it holds across the user's iterations. A new user starts
  from the setting; a session handed on (`newUserContext: "reset"`) gets the setting's
  conditions back in its reset. bt's own DevTools calls for it do not keep a session from being
  handed on.
- **The message pump belongs to the scope.** While a scope is open and the session has a
  connection or a timer, the main branch keeps one pending browser wait that wakes for queued
  messages, the earliest timer or a closed connection, dispatches a bounded batch in arrival
  order, runs the due timers and waits again. It is owned by the scope, not by the transaction,
  retry attempt or branch that started it, and nothing awaits it. At scope close the engine
  drops the wait, never settles it, and the glue clears the session's timers. A promise of
  Playwright work still pending then never settles.
- **Timers are private.** The client's `setTimeout`, `clearTimeout` and clock are not globals of
  the flow. Its timers are kept per session and run only from the pump, so nothing of one
  iteration runs in the next.
- **Messages between iterations stay queued.** Frames that arrive while no scope is open are
  kept, in order, and dispatched by the next browser call. The queue is bounded: past 64 MiB
  unread inbound or 16 MiB unsent outbound the session breaks, as below. A queue under its bound
  takes one more message of any size, up to 128 MiB, so one large upload or screenshot fits.
- **A broken or closed session fails every later call with the cause.** A closed connection
  (the server closed it, a write failed, a bound was passed, the heartbeat expired) is taken
  after the messages already read are dispatched; calls still waiting then reject with the
  cause, and so does every later call and send. A session is not reconnected.
- **Liveness is a heartbeat.** The engine pings every 5 s. A connection that delivers no frame
  for 15 s (a pong counts) is closed with the reason that the server did not answer. Reading
  continues while a large frame is written.
- **Stuck diagnosis.** While a connection is open and the main branch waits only on the browser
  pump, the flow is not diagnosed as one that awaits an operation that cannot complete: the
  connection, a timer or the heartbeat will wake it.
- **Stop.** Once a stop is latched (`vu.stop`, an error policy, the end of the test) a browser
  wait is no longer waited on. A pending browser wait ends with the stop as the scope outcome,
  not with a stuck-flow diagnostic. Opening the connection after the stop is latched is
  refused with `ScopeClosedError`.
- **Page metrics.** With capture on and `browser.metrics` selecting any, each page's DevTools
  session also follows its page loads (`script/browser-metrics.js`). A page load starts with a
  main-frame document request (its first redirect hop) and commits with that document
  (`Page.frameNavigated` or its first lifecycle event). It belongs to the frame owning that
  request when it started, exactly as the request sample does: the open leaf transaction or
  retry attempt, the deepest common ancestor of several, or none. An interaction belongs to the
  frame owning it when its `pointerdown` or `keydown` reached the page. FCP, DOMContentLoaded
  and Load are handed to the engine as they arrive; LCP, CLS and the INP per owning transaction
  when the load is finalised: at the commit of the page's next document, at the page's close,
  or when the scope ends, whichever is first, once. The scope's end finalises every measured
  page synchronously from the engine after the flow's last operation, on every path out of the
  scope (a normal end, an error, a stop of the user or the test), before its still-open
  transactions are published; the flow's own end first waits up to 500 ms for selected lifecycle
  metrics (FCP, DOMContentLoaded, Load) a committed page load has not reported yet, and a transaction's end up to 150 ms (not counted in its time) for the
  entry of an interaction it started. Metrics of a page load or interaction of an earlier scope
  are not recorded in a later one. They are custom samples named
  `<transaction> › <metric>` (`bt_sink::page_metric_name`), or outside any transaction
  `<page path> › <metric>` from the load's document URL without its query (`page` in the
  record): under the open transaction, or the ended one keeping its name; inside a retry attempt they are held and dropped with it like its
  other samples (`report: "last"`); they add nothing to the transaction's counters. A sample's
  end time is when the engine records it (the clock of results stores only moves forward); a
  validation event carries the navigation's start (`pageMetric.navigationStartMs`) to place
  the time on the waterfall.
- **Page stats (validation only).** With capture on and every exchange shown (`INSPECT`), each
  page's DevTools session also turns on `Performance` and installs the stats script
  (`script/browser-stats.js`) with its own binding (`__btPageStat`) and isolated world
  (`__bt_stats`), apart from INP's. A run sends none of it. `Performance.getMetrics` is read when
  a transaction's own frame opens (sent, not awaited), at each main-frame document request and
  commit, and as an own frame that used the browser closes: after `__browserTxMark` and before
  the screenshot is asked for, with the main document's element count, the close waiting at
  most 1 s and never failing the flow. Counters are added per page across renderer processes
  (a reading below the one before is a new process counting from zero); the transaction's
  `browserStats` event carries the growth between its two readings, summed over its pages, and
  each page's state at its end, and is not sent when its scope ended meanwhile or no page gave
  a reading. Each `browserLongFrame` belongs to the innermost own transaction of the current
  scope whose open span (bt's wall clock at open and close) holds the frame's start (the page's
  `performance.timeOrigin + startTime`), kept for 2 s after it closed, resolved by the engine
  through open or ended transactions as marks are; at most 500 per scope. While a handed-over
  session is reset nothing is attributed and the pages' totals count again from the next
  reading.
- **Settings.** The browser settings of a flow (the profile's, with the flow's overrides, and
  the profile's `http.baseUrl` as `baseURL` unless it is templated) are given to the session
  when the flow's scope is entered; the context is made from them on its first use.
  Browser settings are not templated.
- **Who starts the browser.** A run with a browser flow in its workloads, setup or teardown
  uses the endpoints given (`--browser-endpoint`), and starts nothing. Without one it starts
  `ceil(browser users / usersPerBrowser)` browser servers itself before any user starts (one
  for a validation), where browser users are the peak users of the workloads whose flow is a
  browser flow (summed, the largest in a sequence, at most the test's `maxUsers`), and an open
  workload without `maxUsers` counts as one browser. Each is a Node process running
  `chromium.launchServer` on loopback from the installed `playwright-core`; it is started from
  the run's coordinator after compiling, and must print its endpoint within 60 s.
- **Who stops it.** The run stops the servers it started after every user, setup and teardown
  has ended. None outlives bt: a server exits when its standard input closes (bt exited in
  any way), when bt's process is gone, on Linux on `PR_SET_PDEATHSIG`, and on Windows when bt's
  job object closes; it runs in its own process group, so a terminal's Ctrl+C reaches only bt,
  which stops the run in order first.
- **A server that dies stops the run.** A server bt started that exits during the run is a run
  error: the test stops in order, as with a stop, and the summary's failure says which server
  and why. It is not restarted. A page that crashes fails only its iteration.
- **Endpoints are probed before any user starts.** Each endpoint, given or started, is checked
  with the WebSocket upgrade a user makes, naming bt's Playwright version, and an unreachable
  server, a refusal or a version mismatch fails the run with what the server said.
- **Requests are request samples.** With `browser.capture` true (the default) the glue attaches
  one Chrome DevTools session to every page of the user's contexts (its own and those made
  with `vu.browser().newContext()`) and enables the Network domain there, nothing else: this
  needs Chromium. A page from `newPage` is attached before `newPage` returns; a page the page
  opens itself is attached when Playwright reports it, so its first requests can be missed.
  Each request of such a page is one `Kind::Request` sample per redirect hop, named
  `METHOD path` on the origin of the page's main document (from when that document is
  requested) and `METHOD host/path` elsewhere, without the query. Its time runs from
  `ResourceTiming.requestTime` to `loadingFinished` (or the next hop, or `loadingFailed`), with
  `ResponseStats` phases from `ResourceTiming`; received bytes are `encodedDataLength`, sent
  bytes an HTTP/1.1 estimate. Its start is placed on the engine's clock through Chromium's
  `wallTime` for the request: exact to the clocks' difference when the browser runs on the
  same machine, off by the machines' clock difference otherwise.
- **Only requests sent over the network are samples**, in runs and in validations alike.
  What went over the wire is what Chromium reports raw headers for
  (`requestWillBeSentExtraInfo`, `responseReceivedExtraInfo`). A response flagged
  `requestServedFromCache`, `fromDiskCache`, `fromPrefetchCache` or `fromServiceWorker` without
  raw headers is no request and produces nothing, no event included; one with raw headers (a
  range completed over the network) is a sample. A URL other than http or https and a request
  cancelled or blocked before a response are not samples either.
- **Revalidation.** A conditional request the server answers with 304 is a sample: status,
  headers and reason phrase are those of `responseReceivedExtraInfo` (Chromium's
  `responseReceived` may present the cached response, status 200 and its headers); timing is
  the exchange's `ResourceTiming`; received bytes are `loadingFinished.encodedDataLength`
  (headers only), and encoded and decoded body bytes are 0. Its body is not fetched; inspection
  notes it as unavailable. A response whose `hasExtraInfo` (a redirect hop's
  `redirectHasExtraInfo`) promises raw headers that have not arrived when it finishes is
  recorded when they arrive; raw headers are matched to a request's responses in order. A
  request that fails does not wait for them.
- **Attribution.** A request belongs to what is open on the user's main branch when its
  `requestWillBeSent` is dispatched. Transactions and retry attempts opened by the user (not in
  `vu.background`) are frames; the request takes the single open frame without open children,
  or, with several (`vu.parallel`), their deepest common ancestor, and from that frame its
  transaction and attempt. With no frame open it has no transaction. A request that finishes
  after its transaction ended is recorded with that transaction's name and identity and adds
  nothing to it; one that finishes in a later scope of the user has no transaction and no
  attempt.
- **Failures.** A status of 400 or more or a network error fails the sample (`ok: false`, its
  status and error kept), and it counts in the request-level errors (`Summary.errors`, error
  types, the live error list); `Sample.browser` marks it, and `Summary.browser_errors` counts
  those of `errors`. It fails no transaction, retry attempt or iteration, the main-frame
  document's included, and no error policy applies to it; a validation's verdict leaves the
  browser's failed requests out (`bt validate` exits 0 when they are its only failed samples,
  Studio counts them apart). Cancelled requests (`canceled`, `net::ERR_ABORTED`) and those
  blocked by DevTools (`blockedReason: "inspector"`, bt's `block`) are no sample; one the
  page's policies blocked (CSP, mixed content, CORP) is a failed one. The error is Chromium's
  `errorText`, then after ` · ` the cause: the CORS error with its failed parameter and
  explanation and the linked preflight's status (`initiator.type: "preflight"`), the
  `blockedReason`, or the host and port no connection was made to; never the URL's path, so
  `bt_sink::error_type` groups it (`CORS`, `Blocked`, `DNS`, `Connection timeout`, `TLS`,
  `Transport error`). A response refused after it arrived keeps the status and headers of its
  `responseReceivedExtraInfo`.
- **Retries.** A sample is recorded in the attempt scope of the attempt it belongs to, so
  `report: "last"` holds it and drops it with its attempt; one that finishes after a dropped
  attempt ended is dropped too, and one that finishes after a kept attempt ended is recorded
  without an attempt number.
- **Block and ignore patterns.** `browser.block` and `browser.ignore` are lists of patterns in
  one language, implemented once (`bt_plan::url_pattern`): a pattern without `/` is a host
  pattern (`h` matches host `h` and its subdomains, `*.h` only its subdomains, an optional
  `:port`, any scheme); any other is a glob on the whole URL without its fragment (`*` is
  `[^/]*`, `**` is `.*`, every other character literal; `*://` put in front unless it starts
  with `http://`, `https://`, `*://` or `**`). Scheme and host are lowercased in the pattern
  (browsers send them lowercase); a port is the URL's, or its scheme's default (80, 443) when
  it names none. Only http and https are matched. The engine compiles each pattern into one
  regular expression read alike by Rust's `regex` and JavaScript's `RegExp`; the glue runs
  those. A flow's override replaces each list whole; `[]` clears it. With no patterns the glue
  makes no extra DevTools call and matches nothing (`__browserCapture()` has no `FILTER` flag).
- **Blocking.** On each page session, before `newPage` returns: with the Network domain on
  (`capture`), host patterns whose port is none or no scheme's default go to
  `Network.setBlockedURLs` as URLPatterns (`*://{*.}?h:*/*`), which Chromium 145 applies to
  subresources only (not to documents of the page or its frames, not to WebSockets);
  `Fetch.enable` pauses, at the request stage, documents matching those host patterns and
  requests of any type matching the other patterns, through `Fetch` wildcards at least as
  wide as the pattern; the glue checks each pause with the exact expressions and answers
  `Fetch.failRequest` (`BlockedByClient`) or `Fetch.continueRequest`. With `capture: false`
  (no Network domain, on which `setBlockedURLs` depends) a session is attached to each page
  only when there are block patterns, and every pattern goes through `Fetch`. Popups are
  blocked from when they are attached; workers, service workers and WebSockets are not
  blocked. A request failed with `blockedReason: "inspector"` whose URL a block pattern matches
  is no sample and fails nothing; a Playwright error naming `net::ERR_BLOCKED_BY_CLIENT at
  <url>` (a blocked navigation) gets the matching pattern appended.
- **Ignoring.** In the capture's translation, as a request hop starts: a hop whose URL an
  ignore pattern matches and no block pattern does is kept only as a placeholder that takes
  part in matching raw headers to the request's hops, and never becomes a sample, details or a
  body fetch, the main-frame document's included. Page metrics and page-load marks are
  unaffected.
- **Counts.** In a validation run that prints events, each blocked or ignored request is
  counted per pattern on the transaction owning it when it started (attempt frames count on
  their transaction); the transaction's event carries
  `filtered: [{ pattern, blocked, ignored }]`, block patterns first, in settings order, also
  for a transaction that made no browser call. Requests owned by no transaction are logged as
  one line at the scope's end. Counts come from the Network domain, so not with
  `capture: false`. A run counts nothing.
- **Inspection and bodies.** A validation run that prints events, and a failed request when a
  sink keeps error details, carry the request and response headers (the wire headers Chromium
  reports, else the page's), the request body as Chromium gives it (up to 64 KiB), the response
  body (`Network.getResponseBody`: text up to the body limit in validation and 64 KiB otherwise,
  an image as `responseImage` in validation, other binaries noted), `method`, `resourceType` and
  the URL. The body is asked for after `loadingFinished`, from the pump, with a 2 s limit. A
  transaction whose requests still wait for a body takes its end time when its body returns
  (`__browserTxMark`), then waits for them before it is recorded; so does a retry attempt, and
  the flow scope waits for the rest before it ends. A body that does not arrive is noted
  unavailable. Chromium keeps no bodies for DevTools in a run without error details.
- **A failed browser transaction is a failed transaction with an error detail.** A
  transaction's frame is used once a browser call (a Playwright message, `vu.page()` and its
  relatives) is made in it or in a frame inside it. When a used transaction fails of its own
  (its body threw an error not yet reported in the scope), it reports one error as it ends:
  the message without ANSI codes, the page's URL and a screenshot. The sample is an ordinary
  `Kind::Transaction` sample, failed, with no error text of its own; its `ErrorDetail` has
  `protocol: "browser"`, which is what marks it: only such a detail on a failed transaction
  makes a sink write more than the transaction's row. An error object (or primitive value) is
  reported once per scope, so the transactions around the one that reported it fail without a
  detail.
- **Which page.** The session's page when open; else the newest open page of the session's
  context, then of the user's other contexts, newest first.
- **Screenshots.** `__browserShots(failed)` decides as a used transaction ends: in a validation
  run that prints events, a JPEG (quality 70) of every used transaction, shown in its event as
  `screenshot { mimeType, width, height, size, base64? }` (`base64` up to 1 MiB of image); in
  a run, only for a failed one, only when a sink stores error details and `screenshots.onError`
  is not false, as `screenshots.type` (and `quality` for JPEG). Nothing is taken for a
  successful transaction in a run. The transaction's end is taken first (`__browserTxMark`, the
  first mark wins); the screenshot is bounded at 5 s (Playwright's timeout, and a timer 250 ms
  later), and one that fails or times out is left out with a log warning. What a transaction
  did after its end (bodies, screenshot) is subtracted from its ancestors' durations as
  merged intervals.
- **Only the flow fails it.** A browser transaction fails only when its body throws (a locator,
  `waitFor`, navigation or check that times out or fails, an explicit `throw`). Its request
  samples, a failed main document included, never fail it, its retry attempt or the iteration,
  and never apply the flow's error policy. A report that arrives after its scope ended is dropped.
- **Retries.** The detail, screenshot included, belongs to the transaction sample, so a held
  attempt (`report: "last"`) keeps it and a dropped attempt drops it.
- **Storage.** The BreakTest DB writer writes, besides the `transactions` row, a
  `requests_error` row (transaction name, the message's first line up to 64 bytes as the
  sampler name, NULL code and times, the URL, the message, `response_data` the lowercase hex
  SHA-256 of the base64 screenshot or the text `null`), preceded by a `browser_screenshots` row
  (time, run_id, hash, MIME type, base64 data) when there is a screenshot of at most 7 MiB of
  base64. A batch with a screenshot may exceed the usual 4 MiB decoded bound, up to 8 MiB. CSV
  files and the summary are unchanged.
- **Cost.** None of this is compiled or called in a run without a browser flow. In a browser
  run, `vu.transaction` and `vu.retry` make one frame each, a used transaction makes one native
  call as it ends, and records cross into the engine as one JSON batch per pump wake.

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
and Studio; a loop or a shared function is one call site. A request call without `name` whose address
changes from call to call (a value in its path or host, a recorded token or id in a full URL) is the
warning `request-name`, with the name to give it (`bt_plan::request_name`, the one imports write). A saved run carries its source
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
