> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# Runtime cost experiments — Gate 2 revision

This document preserves the original source review and experiment constraints. The four
cost mechanisms are source-confirmed, but their individual CPU contributions remain
unprofiled. The execution contract remains binding.

## Implemented experiment — 2026-11-16

Commit `7b9660f` implements bounded reductions for all four costs: CPED with native promise
ownership/after bookkeeping instead of JS hooks; direct option transfer and shared immutable
request checks/extractors; no response wrapper for compiler-proven unused requests without
`after`; and native pending-operation cleanup without extra `.then` callbacks. A native
promise hook remains, so V8's hook-free await fast path is not claimed. Nested scope drains
still retain pending-promise sets. Assigned/composed/after responses remain live and lazy.

The user's requested short retest shows about 25% lower peak RSS versus the prior runtime,
but no CPU improvement in that five-second paired case (+2.3%). A fresh 20-second Gatling
comparison puts new TS steady CPU about 3.9% higher, not 20% lower. These are directional
experiments, not acceptance runs. See [implementation, tests and results](../../benches/typescript/RUNTIME-QUICK-RESULTS.md).
No mechanism-specific profile or ablation has been completed; further attribution is needed.

The explicit user amendment in [GATE-0-REVIEW.md](GATE-0-REVIEW.md) remains authoritative:
20% lower CPU/request than Gatling, with correctness and repeatability. Original YAML-relative
CPU budgets are historical diagnostics, not current CPU blockers.

## Required sequence

1. Preserve the implementation in isolated, reviewable git history, excluding unrelated
   work and formatter churn.
2. Establish the YAML baseline: compare the original `HEAD` binary with the implementation
   binary on identical YAML cheap-HTTP and mixed-HTTPS workloads. Record source/binary
   identities, request audits and paired results. A shared-code regression must be resolved
   or quantified before attributing the TypeScript gap to its frontend.
3. Profile the unchanged implementation, starting with cheap native-only requests. Use
   Instruments or samply with native symbols and verified V8 JIT symbolization. Capture
   CPU stacks and allocation/heap evidence separately. An unresolved V8 frame is not proof
   that a particular JavaScript function owns its cost.
4. Make one isolated optimization commit. Run its contract tests, then the cheap comparison
   without the profiler. Keep or reject the change using measured results and correctness.
5. Run mixed HTTPS after the cheap case demonstrates an improvement. Repeat the process for
   the next mechanism. Profiled runs locate costs; unprofiled paired runs assess budgets.
6. Record Gate 2 as proceed, revise or stop against the existing budgets. The substantial
   real-recording Studio gate remains a separate required decision input. Do not expand
   features or relax budgets while this revision is unresolved.

Use the same workload, concurrency, worker count, TLS settings, warm-up and request auditing
for each comparison. Keep cold startup evidence separate from steady-state worker costs.
Measure bundle/source duplication across worker counts rather than assigning its memory
cost to response handles by inference.

## What to measure before choosing an optimization

| Hypothesis | Evidence to collect | Important control |
|---|---|---|
| Promise hooks and scope propagation | Exclusive samples in hook functions, WeakMap/context-stack work and V8 promise/await machinery; JavaScript allocation evidence | Separate native-only, ordinary Promise composition and after-hook cases. Do not infer all V8 promise cost belongs to hooks. |
| Request serialization and compiled-shape copying | Samples/allocations for stringify, serde parsing, cache-key serialization, Shape/Request clones and URL parsing | Hold native assertions/extractors and dynamic request values constant. Measure cache hits and misses independently. |
| Response materialization | Samples/allocations for response factory, header/extraction copies, native payload containers, weak handles/finalizers, watchdog/V8 entry | Separate status-only use, header/extraction reads, after callbacks and retained-body reads. |
| Ownership tracking | Samples/allocations in flowTrack, arrays, Set operations and the extra promise continuation | Compare identical transaction/retry/background structure. Do not remove bookkeeping and call the resulting incorrect execution a speedup. |

Report exclusive and inclusive stack costs distinctly; do not sum overlapping inclusive
frames. If instrumentation is subsequently necessary, use aggregate counters or sampled
tracing in a dedicated profiling build, not per-request logging in the measured binary.

## Original CPED feasibility review from the installed V8 sources

The version examined is `v8` **152.2.0**, installed under
`/Users/jvangaalen/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/v8-152.2.0`.

- [scope.rs:652](/Users/jvangaalen/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/v8-152.2.0/src/scope.rs:652)
  exposes `set_continuation_preserved_embedder_data` and the corresponding getter.
  The binding uses the isolate's CPED value. The bundled C++ API describes restoring
  that value while a continuation runs.
- [context.rs:123](/Users/jvangaalen/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/v8-152.2.0/src/context.rs:123)
  exposes `get_extras_binding_object`. The bundled V8 bootstrap installs direct JavaScript
  `getContinuationPreservedEmbedderData` / `setContinuationPreservedEmbedderData` builtins
  on that binding object (`v8/src/init/bootstrapper.cc:6644`). Selecting those two functions
  could avoid a Rust callback for every scope read/write. Do not expose the entire extras
  object, which contains capabilities unrelated to this task.
- `v8/src/builtins/promise-misc.tq:303` stores CPED in promise reactions;
  `v8/src/builtins/builtins-async-gen.cc:112` stores it in async resume tasks;
  `v8/src/builtins/builtins-microtask-queue-gen.cc:173` restores it for microtasks.
  `v8/BUILD.gn:417` enables CPED by default. The actual linked binary still needs an
  await/then behavior test: the crate's existing `tests/test_api.rs:5815` only tests a
  synchronous set/get round trip.

The candidate design is to save/restore a scope record only at explicit boundaries:
module initialization, invocation, transaction, retry attempt, background branch and
synchronous after callback. A record contains user/invocation identity, transaction and
attempt identifiers, and references to their closing state. V8 carries the record through
continuations. This would remove JavaScript init/before/after hooks, the per-promise scope
WeakMap and its push/pop stack for propagation.

Native callbacks must verify that the CPED owner matches the active native user and
invocation. Restoring JavaScript scope B while Rust's current Call/FlowOps belongs to A
must never route B's request through A's client or variables. Shared promises resolved by
another user are an explicit test case, not an assumption that the current native entry
and the continuation always have the same owner.

### Two unresolved correctness issues

**Unhandled rejection ownership.** Keep the promise-rejection callback, including
handler-added revocation and same-checkpoint handling. CPED at rejection describes the
active continuation; it does not necessarily identify where the rejected promise was
created. For example, a module-held reject function for a promise created in user A can
be invoked in user B. No public getter for a promise's original CPED was found in this
crate. Decide and verify ownership for that case before removing the existing mapping.
A permanent native promise-init hook could retain that mapping, but still activates V8
promise-hook machinery; it is not evidence that the fast path was restored.

**Immediate rejection of asynchronous after work.** CPED alone does not detect an after
callback that queues `Promise.resolve().then(...)` and returns `undefined`. Rejecting
native operations later, or merely checking a returned promise, does not preserve the
current contract: queued JavaScript can mutate state after the sample verdict was sent
to the writer. A temporary init hook around after is a candidate, with a measured cost.
However, [isolate.cc:7240](/Users/jvangaalen/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/v8-152.2.0/v8/src/execution/isolate.cc:7240)
shows that enabling hooks invalidates the PromiseHook protector; clearing hooks does not
restore that protector. Runtime hook flags may clear, but some compiler optimizations
remain unavailable in that isolate. Native-only and after-capable workers therefore need
separate measurements. Do not silently weaken after semantics to avoid this issue.

These findings make CPED a promising experiment, not a proven drop-in replacement.
Changing callbacks to require a separate transaction-scoped VU object would be an API
change and needs its own decision; it is not the default fallback for failed CPED tests.

## Contract checks required for the CPED experiment

- Interleaved users across pending and already-settled promises, await, then/catch/finally,
  Promise.all, Promise.race and thenables; verify native Call ownership as well as JS state.
- Nested and parallel transactions, bounded deferred parallel branches, retry attempts,
  background branches and lifecycle hooks retain the correct parents after each await.
- Synchronous throw, falsy throw, native rejection, cancellation and scope closure restore
  the outer context. Closing scopes reject new descendants while draining started work.
- Detached rejection before and after a native await; same-checkpoint catch; caught root
  errors; cross-user externally settled promises; initializer rejections and watchdog expiry.
- Async-function after, returned promise/thenable, queued continuation with undefined return,
  scheduling against a pre-existing promise, thrown error and timeout. Publication remains
  exactly once and after sample.fail/after exceptions affect the original sample.
- Scope cleanup releases CPED references and retained bodies; saved expired handles fail;
  a live user's cached response survives other users' traffic. Re-run long single-invocation
  native-only and body-reading tests, not only many short iterations.

## Constraints on the following experiments

Call-site caching must tolerate a call site whose method, header names, checks, extractors
or body form change dynamically. A source span identifies a site; it does not prove that
its structural options stay constant. Sharing immutable compiled shapes is useful, but
validation once per site is only sound with a verified structural invariant or explicit
invalidation. Dynamic body/header values must still reach the native request unchanged.

**No after callback and no retained body does not mean the response is unused.** Code may
still read `response.header(...)` and `response.extracted` after awaiting it. A cheaper
representation must preserve those operations, final ok/status, readonly behavior and
expiry semantics. Consider moving native header ownership after report finalization,
lazy metadata, shared immutable structures and bulk scope cleanup. Avoiding finalizer
callbacks for native-only metadata may be possible with weak handles plus periodic sweeps;
retaining every ignored handle until a huge iteration finishes is not a replacement for
reclamation. The header/extraction copy cost must be profiled before choosing a design.

Rust scope counters must count queued operations before publication decisions, cover
sleep and background-control operations as well as HTTP, and respect child transactions
and retry report buffers. Track scope closure independently of callback truthiness.
Tests must cover an unawaited sleep that later attempts a request, rejection with active
siblings, retry drain timeout and cancellation of dispatched versus undispatched work.

Batched settlement is a separate experiment. Preserve per-request after-before-writer
ordering, native HTTP timing, error policies, retry buffering and cancellation behavior.
Check one failed after callback among simultaneous completions, plus transaction sample
ordering, before measuring reduced V8 entries.
