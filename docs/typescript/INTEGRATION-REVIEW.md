> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# Independent integration review

Review date: 2026-11-16. Scope: TS-08, working tree implementation, before the
benchmark freeze. This is a findings log, not acceptance of the full migration.
The runtime owner and coordinator received these findings during implementation;
fixes require their regression evidence and a subsequent review.

## Runtime findings at first review

1. **P1: final response verdict is stale.** `exec/jsflow.rs` constructs
   `NativeResponse.ok` before the after hook. `script/flow.rs::flow_response` does
   not update it after `sample.fail()` or an exception. Reproduced with the real
   debug CLI and a local HTTP server: after failing the sample, `if (r.ok)` sends
   a second request. The writer correctly records the first failure, but JS sees
   success. Regression: assert `response.ok === false` after both manual failure
   and throwing hooks, preserving native failures.

2. **P1: child work can outlive transaction/attempt publication.** In the initial
   `prelude.js` transaction implementation, callback settlement immediately queues
   `__txEnd`; retry immediately queues `__retryEnd`. Neither waits for operations
   owned by that scope. Reproduced `await vu.transaction('parent', async () => {
   vu.get(slow500); })`: the successful transaction is published first with zero
   bytes, then the failed HTTP child. Root floating-operation detection happens
   too late to repair the immutable transaction result. Similarly, rejecting
   `Promise.all` in retry can advance to another attempt while a sibling is active.
   Regression: delayed child requests, early Promise.all rejection, report all/last,
   caught failure and a next attempt; require cleanup before restoration/publication.

3. **P1: detached rejections are silently successful.** Only context promise hooks
   were registered at initial review. Reproduced `Promise.reject(new Error('detached'));
   await vu.get(url)` exiting zero with one request and zero errors. Observe rejection
   ownership through the end of the microtask checkpoint, remove subsequently handled
   rejections, and fail the owning invocation for genuinely unhandled rejection.

4. **P1: cleanup is not the contracted bounded finalization path.** The initial
   `jsflow.rs` drain timeout restarts for each `waiting.next()`, not once per closing
   scope. Ordinary parallel branch rejection has no timeout while other callbacks
   finish. Dropping unfinished request futures bypasses their recorder finalization.
   Regression: several staggered requests whose total drain exceeds five seconds;
   forced cancellation after server dispatch; assert one failed sample per dispatched
   request and no sample for unsent work. A passing happy-path parallel test cannot
   establish this gate.

5. **P1: state factory failure retries initialization during teardown.** The initial
   `__flowStart` invokes `options.state()` before its context-restoring try/finally.
   Reproduced a throwing state factory producing two failed script samples (setup
   and teardown). The contract requires one configuration failure and no lifecycle
   callbacks. Latch initialization failure, restore context even when it throws,
   and prevent teardown/state retry. Also reject asynchronous factories at runtime.

6. **P2: execution diagnostics are synthetic HTTP requests.** The new runtime calls
   existing `execution_failed`, which emits `Kind::Request`, status zero, and counts
   toward request totals. The contract explicitly separates lifecycle/JS diagnostics
   from attempted HTTP requests. This affects counts, rates and writer interpretation;
   fix the diagnostic/result model before claiming the execution contract is complete.

7. **P2: request options are only partly validated.** Unknown keys fail, but known
   malformed values such as `followRedirects: 'false'`, non-object `query`/`headers`,
   or non-boolean `keepAlive` can silently fall back or be ignored. Untyped callers
   need runtime errors, not just declaration checks.

8. **P1: ignored response handles accumulate within a long invocation.** Every
   response is strongly stored in `FlowOps.responses`; each also adds a JS cleanup
   closure to `root.responses`. Both are cleared only at scope close. A bounded
   local probe with 20,000 ignored GETs in one invocation, stable URL/name, two-byte
   body and 512-byte padding header showed RSS increasing from 66.2 MiB at 4,796
   requests to 111.5 MiB at 17,436 requests. This was a 2.54-second diagnostic probe,
   not a release performance measurement. Ordinary one-request-per-iteration soaks
   hide it. Weak native handles and non-retaining invalidation metadata are needed
   for garbage collection of unreachable responses without expiring reachable ones.
   A hard safety cap bounds damage but does not provide that reclamation behavior.

The above reproductions used the existing debug binary, without rebuilding while
other agents were working. They establish failures in that binary; later fixes need
new tests against the final measured binary.

## Remediation evidence during review

The coordinator approved the reviewer implementing the isolated detached rejection
fix in `script/host.rs`, registration in `script.rs`, and coordinated small additions
to `prelude.js`/`script/flow.rs`. V8 rejection events now record the promise's captured
root scope, remove handled rejections, and report genuinely detached rejection after
a microtask checkpoint. The root promise is consumed separately by the executor.
Reason conversion occurs inside the watched V8 entry. The coordinator must review
this reviewer-authored fix; it is not independently self-approved.

`cargo test -p bt-engine --test typescript_flow rejection -- --test-threads=1`:
**3 passed** (direct detached rejection, deferred rejection after native await,
and caught/same-checkpoint handled rejections). Assertions use the new separate
`script_errors` counter rather than inventing failed HTTP requests.

The runtime owner is addressing transaction/retry drains, final response verdict,
initialization failure, and cancellation. A 65,536-handle / 64 MiB retained-body
safety limit was added during review; this still requires documentation and does
not constitute automatic reclamation. These in-progress changes are not a blanket
approval of the original findings. Re-run integrated and adversarial cases after
the final source freeze.

## Second review disposition

The coordinator independently reviewed the reviewer-authored promise rejection
callback and its three passing regressions. Source re-review confirms these changes:

| Finding | Current disposition |
|---|---|
| Final `response.ok` | Fixed after hook completion; dedicated regression checks no stale-success follow-up request. |
| Detached rejection | Fixed with captured-root rejection tracking; three focused regressions passed. |
| Script/lifecycle HTTP fabrication | Replaced in the new flow path with separate diagnostics and `scriptErrors`; coordinator verified CLI failure status. |
| State factory failure | Context restoration and failure latch added; teardown skips the failed factory; async/shared state factories rejected. |
| Absolute cleanup / canceled request | Absolute closing deadline and native request drop guard added; targeted cancellation/root-rejection tests added. Full suite evidence remains required. |
| Transaction/retry child drain | Request/sleep/control ownership and strict closing checks added after the boundary cases below; final suite rerun pending. |
| Invalid known option values | Object/string/boolean guards added for the reviewed malformed fields; retain native schema checks for nested values. |
| Response accumulation | Safety cap now counts native body/header/extraction payload bytes plus a handle-count bound. Automatic unreachable-handle reclamation remains absent. |
| Receiver alias source mapping / full package bindings | Still open; no claim of complete source or packaging parity. |

Two additional boundary cases were found during the second review and reported before
the freeze:

- Transaction failure uses the truthiness of the caught value. `throw undefined`,
  `null`, `false`, `0`, or `""` can be mistaken for success. A distinct failure flag
  must preserve all JavaScript thrown values.
- The first child-drain fix tracks request promises but not `vu.sleep()` and other
  host operations. An unawaited sleep continuation can issue a request after its
  transaction/attempt closes. Track every owned host operation and close scopes so
  continuations cannot extend a finalized parent; add request-after-sleep regressions.

The runtime owner subsequently reported **24 TypeScript regressions passing**, including
both boundary cases. Source confirms a distinct transaction failure flag and ownership
tracking for sleep/background-control promises. A remaining distinction was returned
to the owner: draining an unawaited transaction currently allows its continuations to
start new descendant requests, rather than refusing operations when that transaction
enters closing. The transaction is failed and drain time bounded, but this is still a
contract difference until a closing-scope check is added and covered. The owner then
added `owned.closed` / `attempt.closed` and ancestry checks in `flowScope`; source
re-review confirms new operations are refused while existing native work drains.
The sleep-descendant regression now requires the late HTTP request to remain unsent.
The owner is rerunning the suite on these final changes.

The benchmark harness now includes body-reading cases, matched dynamic URLs,
retained-body iteration soaks, steady-window RSS growth, request p99 summaries,
startup p95, and source snapshots. Those address the corresponding first-review
coverage gaps. A retained-body **iteration** soak still does not establish reclamation
within one long invocation. Scheduler lateness, a demonstrated saturation plateau,
and required native Linux platform evidence remain separate unmet gates until measured.
Timed-load cancellation must also be accounted for: TS now publishes canceled dispatched
requests whereas the legacy YAML executor may drop them. Use a graceful workload drain
or report that semantic difference, rather than accepting an unexplained count mismatch.

## Weak response bridge follow-up

The runtime owner replaced strong per-invocation response retention with native V8 weak
handles, an `Rc<RefCell<Option<NativeResponse>>>` payload, shared JS response prototypes,
and WeakMap-backed response/cache metadata. This follow-up is a source-level review;
the coordinator paused measurements before allowing regression builds.

The reviewed lifetime mechanics are sound:

- Finalizers capture owned `Rc` payload/counter values, not pointers to stack-local
  `FlowOps` or a user. Native response reads first promote the weak wrapper to a strong
  V8 global, and reject a collected wrapper before borrowing its payload. This prevents
  a GC allocation inside a read from finalizing the same borrowed payload.
- GC and explicit scope cleanup both `take()` the payload before adjusting external
  memory. Scope cleanup drops the weak handle to cancel its callback. The local V8 crate's
  documented weak-handle/drop implementation supports that cancellation; the callback
  cannot release a payload twice.
- Explicit body release subtracts body bytes and clears cached JS representations.
  GC/close subtract the remaining native payload estimate. Live wrapper references remain
  valid; scope close invalidates native access and clears reachable cached body values.
- Dead native entries are pruned periodically. The first revision left WeakRef cache
  cells growing in `root.responses`; the owner added periodic dead-cell pruning. Native-only
  access does not allocate a cache WeakRef.
- External memory pressure informs V8 about retained native data. The hard live-data
  safety limit remains a fallback after collection, not a substitute for reclamation.

No native memory-safety blocker was found in this targeted source re-review. Acceptance
still requires the owner's full regression result and a release memory probe. Added
regressions exercise more than 65,536 ignored responses in one invocation, separately
exercise `json()`/`text()` on every response, and retain a live cached response throughout
to guard against premature collection. Expiry/body-release and interleaved-user tests
remain relevant alongside those long-invocation cases. Do not reuse the pre-optimization
benchmark pair as evidence for this changed memory implementation.

The owner subsequently reported **26/26 TypeScript runtime regressions passing in
17.09 seconds**, including both 66,001-request long-invocation cases and saved cached
response expiry. A later promise-allocation optimization and an added multi-user
retained-cache regression require their own final rerun. This is source-level approval
of the weak lifetime design, supported by the stated tests; steady release RSS/CPU
acceptance is determined by the new benchmark runs, not this review alone.

Final owner handoff: the **26-test suite passed again in 17.64 seconds after the
promise-chain optimization**. The additional three-VU interleaving regression passed
separately: a live cached body survives its owner's traffic, and another VU cannot read
that cache through the retained handle. No remaining native memory-safety blocker was
identified in this review. The weak bridge is approved for the frozen performance run;
this approval does not assert a measured memory/CPU budget pass.

## Runtime secret bindings follow-up

Source review confirms explicit runtime secret values enter `Program.params` only after
project configuration evaluation. The `__bt_secret_` prefix is reserved against ordinary
configuration inputs. Names are declared by the project and restored from the package
manifest; missing and undeclared bindings fail CLI execution. Packed metadata includes
binding names rather than runtime values. The `secret()` helper produces a native config
template, while `vu.secret()` reads the execution binding. The coordinator added a real
CLI regression covering native profile headers, flow headers, hook access, and packed
execution. Its completed result is required before closing the earlier binding omission.

The synchronous hook bridge now receives its exact VU/root context, allowing the read-only
runtime secret API while retaining the ban on async host operations. Public JS finalization
callbacks are being disabled in flow engines to avoid a separate deferred-work path from
hooks; this does not disable the Rust-owned V8 weak finalizers described above.

## Startup and shaped-delay source review

This review ran without builds/tests while the mixed benchmark was active. The startup
watchdog now surrounds worker Flow module compilation, execution and the initialization
microtask checkpoint. Cache creation happens after the watch ends; a terminated initializer
does not populate the shared code cache. Native callback registration rejects null-call
access before entering implementations which require a user, avoiding the old assertion
panic from top-level `vars`/`vu`/logging calls.

Three concrete follow-ups were sent to the runtime owner:

1. Initialization promise rejections need separate ownership. Promise context hooks are
   installed after modules, and the VU rejection handler ignores promises without a root.
   Thus the new checkpoint can execute `Promise.resolve().then(() => { throw ... })`
   while silently accepting its rejection. Track initialization rejections and check them
   after the checkpoint, allowing rejections handled in that same checkpoint.
2. Checked `Duration` parsing prevents floating-point conversion/addition panics, but
   `Instant::now() + runtime.timeout` can still overflow for a huge representable duration.
   Validate script timeout or construct a checked watchdog deadline.
3. The emitted native duration for ninety seconds is `"1m30s"`, but `vu.sleep` still
   validates strings with the JS single-unit regex before calling the native parser.
   Align emitted/API duration syntax and native parsing, including retry wait handling.

The shaped-delay path itself reuses native Random/Gaussian `Delay::pick` and the user's
seeded RNG. It validates range order before queuing, drops the RNG borrow before awaiting,
and skips random draws when validation skips pauses. Cached `json()` reusing an already
materialized `text()` is consistent with the contract: the live/expiry check still runs
first, parsed-object identity remains cached, and body release clears both representations.
These are source conclusions, not claims that the newly added tests have run.

Source re-review of the frozen follow-up confirms initialization promise hooks are now
installed immediately after the prelude, with a separate initialization root and a
post-checkpoint rejection check. Script watchdog deadlines now use checked `Instant`
arithmetic; ordinary `vu.sleep()` delegates string parsing directly to the native parser.
Two details still needed follow-up at that review point: `retry.wait` retained its old
single-unit parser, and the public duration type excluded compound strings. The coordinator
also identified a termination-path hazard: a checkpoint timeout can leave the script's
return value present, followed by an unchecked global lookup of `__flowModuleEnd` before
termination is cleared. The reviewer concurred and requested cached/fallible helper access
so timeout handling cannot panic during a V8 lookup. Final startup regressions must exercise
the Promise-loop timeout as well as the synchronous loop and thrown-value formatting.

**Final targeted source disposition:** those follow-ups are now addressed. Module start/end
function handles are acquired before the watchdog begins; post-checkpoint termination skips
user-value formatting and module-end invocation, and the cached invocation is fallible rather
than an unchecked global lookup. The watch is ended and termination cleared before returning
the timeout diagnostic. Initializer rejections are owned by the initialization root and checked
after its microtask checkpoint; handled rejections are removed normally.

Script deadlines and native sleep bounds use checked platform `Instant` arithmetic. Ordinary
sleep strings use native parsing; retry waits now accept compound sequences, `min`, and `0`,
with finite-value checks before the resulting sleep is queued. Public duration declarations
cover the common compound forms. Cached JSON/text reuse retains the existing live-handle
check and release behavior. No remaining blocker was identified in this targeted source
review. Approval is for proceeding to coordinator-run regressions and the release build;
no builds or tests were run by the reviewer during the active benchmark, and this does not
change the separately blocked performance/YAML-retirement gate.

## Initial loader and packaging findings

Static preparation does not evaluate user code, resolved data is checked natively,
and explicit assets are confined to the project with symlink checks. Private-key
material is refused. These are useful boundaries.

Source injection initially recognizes only a receiver literally named `vu` in
`typescript.rs::Scan`: valid `async user => user.get(...)`, `bg.get(...)`, and
helper receiver aliases lose request source identity. CSV discovery similarly
recognizes bare `csv(...)`, while `vu.csv(...)` needs an explicit asset declaration.
Cover actual callback parameter bindings and helper calls, or diagnose/document
unsupported forms rather than silently losing mapping/assets.

The package metadata is not yet the full agreed manifest: runtime secret bindings,
flow reference inventory, and hashes/roles for every asset/source map are incomplete.
Explicit config inputs are serialized **non-secret** values. Private-key scanning
does not prove arbitrary credentials remain external. Do not claim the secret-binding
acceptance gate passes until that feature exists and is tested.

Coordinator integration disposition: semantic receiver/alias instrumentation, CSV asset
discovery, manifest file roles/hashes/flow identities and runtime secret bindings were
subsequently implemented. Loader tests and the nine real CLI integration cases pass,
including archive execution with fresh secret bindings. The earlier omissions above are
historical findings; arbitrary runtime stack mapping and broader parity remain open.

## Benchmark methodology

The paired harness has useful controls: same binary and native HTTP engine, warmups,
alternating order, raw CPU/RSS samples, hashes, and server/protocol correctness audits.
It is suitable for an explicitly labeled local frontend comparison. JSON event output
is enabled on both frontends and is part of the measured workload. It is not a pure
engine-only benchmark or a historical-binary comparison.

At initial review, the following gate coverage was missing:

- The cheap soak varied TS URLs but kept YAML URLs static. It did not retain/read
  bodies, so it was a dynamic-cache/native-only soak, not a body-retention soak.
- Startup summary used medians; Gate 0 specifies p95 over twenty starts.
- Request p99 exists in raw summary rows but was not compared. Scheduler lateness
  and achieved arrival rate were not measured by a dedicated probe.
- Fixed 64-user unpaced load is a throughput point; demonstrate a plateau or CPU
  saturation before calling it maximum saturation throughput.
- Long-run acceptance needs the specified first/last steady ten-minute RSS windows,
  not only whole-run average and peak.
- The mixed YAML generates a random user identifier once; TS uses `vu.id`. This
  does not change fixture traffic/check semantics, but is a small CPU-work difference.
- Local macOS ARM results cannot satisfy Linux ARM and native Linux x86-64 gates.

These gaps do not invalidate correctly reported CPU/RSS measurements; they limit
which acceptance claims those measurements support. Serialize builds and measurements,
record the exact final source/binary, and preserve failed pilots separately from accepted
runs. YAML retirement remains gated on correctness and all required platform evidence.

## Final regression verification

After the targeted source approval, the coordinator ran all eight affected Rust packages
serially: **464 passed, zero failed**. Initializer rejection/timeout/host-access/deadline
regressions and native seeded/compound sleep tests pass. All four maintained TypeScript
examples pass strict checking. This closes the pending targeted test evidence above; it
does not close the broader corpus, Studio, platform or performance acceptance gates.

Five paired mixed HTTPS runs completed 4,539,223 measured requests with zero request/script
errors or fixture mismatches. CPU/request +26.9%, steady RSS +38.2% and peak RSS +42.4% exceed
the fixed budgets. See the benchmark report for exact revision and measurement details.

## Benchmark evidence review (mixed-v2 and cheap-v2)

Source-only independent recomputation from the archived `runs.json` files confirms the
reported request totals (4,539,223 mixed and 29,000,000 cheap, excluding warmup/startup),
zero request/script errors, mixed dispersion ranges, twenty-start nearest-rank startup p95,
and unpaced median CPU use (1.978 YAML and 2.026 TS cores). The CPU/RSS gate failures are
reported correctly; the unpaced result is explicitly one operating point. Mixed and cheap
use separately identified revisions and must not be pooled as final-revision evidence.

The startup timer begins in CLI `main()`, excluding process creation and pre-main loading;
the report now labels that boundary explicitly. Separate transaction/after-hook timing
comparisons remain missing alongside scheduler lateness and cross-platform evidence.
The sustained retention run is still pending at this review; the harness uses median RSS
for seconds 60–660 and the final ten minutes, but no soak pass is asserted before completion.
