> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# Steering review of the TypeScript implementation

2026-11-16. Reviewer: Claude, for the coordinator (Codex/Astra). Scope: the working tree of
the main checkout, branch `codex/typescript-phase0`, [the plan](../PLAN-TYPESCRIPT.md),
[implementation report](IMPLEMENTATION.md), [integration review](INTEGRATION-REVIEW.md) and
[benchmark results](../../benches/typescript/RESULTS.md). Code findings name files and lines
in the working tree as of this review.

## Verdict

The contracts, the honesty of the measurements and the integration review are good work. The
direction is not: **the plan's own Gate 2 failed and work continued through Phases 3–4 and
both follow-ups anyway.** The runtime is now far heavier than the prototype it was meant to
productionise, and the one gate that decides whether recorded-flow users can live with
TypeScript (the substantial-recording Studio gate) has not been run.

Stop adding features. Treat Gate 2 as "revise", fix the runtime cost, run the Studio gate on
a real recording, then decide whether to go on.

## 1. The performance gap is design cost, not noise

| Workload | Prototype (Promise.all, no hooks) | Implementation | Budget |
|---|---:|---:|---:|
| Mixed HTTPS, CPU/request | +8 to +12% | **+26.9%** | +15% |
| Mixed HTTPS, average RSS | +15 to +32 MiB | **+171 MiB** | +67 MiB |
| Cheap HTTP, native only, CPU/request | not measured | **+76%** | +25% |
| Cheap HTTP, unpaced throughput | not measured | **54% of YAML** | 90% |

The extra cost comes from mechanisms added after the prototype. Each item below is visible in
the code; the size of each share still needs a profile.

1. **JavaScript promise hooks on every promise** (`script.rs:335`,
   `prelude.js:360–372`). `__flowPromiseInit/Before/After` run as JavaScript on every promise
   event of every user, write each promise into a `WeakMap` and push/pop a context stack. V8
   promise hooks also disable its fast `await` path. This is the Node `async_hooks` cost
   profile, known to be large.
2. **A JSON round trip and deep copies per request.** `prelude.js:438–440` copies the options
   and `JSON.stringify`s them (including `__source` and the body); `flow.rs:149` parses them
   into `serde_json::Value`; `jsflow.rs:459–517` validates every key on every call;
   `jsflow.rs:518–542` deep-clones the options and serialises them again to build the cache
   key; `jsflow.rs:544` clones the whole cached `Shape` (the compiled `Request` with its
   headers, extractors and checks); `jsflow.rs:563` parses the URL. The cache saves only the
   compile; everything around it is paid every time.
3. **A full response object for every response**, native-only ones included
   (`jsflow.rs:272–281`, `flow.rs:530–600`): a `HeaderMap` clone, a `HashMap` of extracted
   values, an `Rc<RefCell>` payload, a map entry, a JavaScript object from a JS factory, a
   `v8::Weak` with a finalizer (each one adds GC work) and a separate V8 entry with the
   watchdog. Plan rule 3 says native-only requests should not materialise these.
4. **Per-request ownership bookkeeping in JavaScript** (`prelude.js:426–432`): `flowTrack`
   spreads arrays, adds the promise to one `Set` per owning scope and attaches an extra
   `.then` per request. The Rust side already knows each operation's transaction and attempt.

### What to do, in this order

Measure after each step on the **cheap native-only** case first (the most sensitive one),
then mixed HTTPS. Profile with samply or Instruments rather than reasoning about it.

1. **Replace the promise hooks.** Either V8's continuation-preserved embedder data (the
   mechanism behind Node's `AsyncLocalStorage` since Node 24; the `v8` 152 crate exposes
   `set_continuation_preserved_embedder_data`), which V8 carries across `await` itself, or an
   explicit scope argument (`vu.transaction("T", async (t) => { await t.get(...) })`). Either
   removes all per-promise JavaScript.
2. **Remove the JSON path.** Key the shape cache by call site (the injected `__source` span
   already identifies it) and store it as `Rc<Shape>`, never cloned. Per call, read only the
   dynamic values (URL, header values, body) straight from the V8 object into variable slots,
   as the prototype did. Validate options once per call site, not per call.
3. **Make native-only responses cheap.** No after hook and `response` not `"keep"`: resolve
   with a small object holding status, ok and the extracted values, no `HeaderMap` clone, no
   weak finalizer, no extra V8 entry. Keep the full handle for `after` and `response: "keep"`.
   Release iteration-scoped handles in bulk at iteration end; use weak finalizers only for
   retained bodies.
4. **Move ownership tracking to Rust** (counters per scope, keyed by the operation's
   transaction and attempt ids) and drop `flowTrack`'s sets and extra `.then`.
5. **Settle all completed operations in one V8 entry** per wake-up instead of one entry per
   response.

If the cheap case cannot get within its budget after this, that is the "revise or stop"
signal Gate 2 exists for. Report it as such rather than adjusting the budget.

### Also check the YAML path itself

All comparisons run both frontends in one binary, so a regression in shared code is
invisible to them. `exec/request.rs`, `program/assert.rs`, `program/extract.rs` and
`metrics.rs` changed. Run the YAML mixed and cheap suites on `HEAD` against the working tree
before trusting either column.

## 2. The decisive product gate has not run

The plan says the substantial-recording Studio gate must pass alongside the first slice, and
that failing it means revising the structured form, not postponing it. The status table
lists it as still required for TS-05 and TS-13, and no evidence for it exists. Meanwhile
browser Studio, packing, secrets and the k6 converter were built.

Run it now on a real recording of hundreds of requests (for example the `stl_lotkopen`
flow), through the actual recorder: record → TypeScript → Studio edits (correlation,
reorder, helper extraction, formatter run) → validation → compare with recording. This tells
you more about whether TypeScript is viable for your main users than any further API work.

## 3. Get the work into reviewable git history

- Everything is **uncommitted in the main checkout**, interleaved with unrelated work
  (Studio explorer changes and `benches/mixed-https`). One bad `git checkout` loses it, and
  nobody can review it. Move it to a branch now, in logical commits (loader, runtime, CLI,
  Studio, producers, k6), excluding the unrelated files.
- **Revert formatter churn on existing files.** For example `exec/request.rs` shows 454
  changed lines for about 1.7 KB of real content; `program/assert.rs` and
  `program/extract.rs` are similar. The repository keeps long lines; rustfmt over existing
  files hides the real changes from review.
- **Don't keep a 4.6 MB tarball in git** (`benches/typescript-phase0/prototype-and-evidence.tar.gz`).
  The prototype lives on branch `proto/js-flow`; commit it there and reference the commit.

## 4. Smaller code and document points

- `jsflow.rs:267–295` packs the request future into a few very long lines; error policies
  are magic numbers (`Some(0)`…`Some(3)`) and phases are strings (`flow.phase == "setup"`).
  Use enums; this is the part of the code that most needs to be readable.
- The plan is now 870 lines mixing rationale, status, contracts and agent/model routing.
  Split it: a short design document, a status page, and the contracts. Drop model names from
  the design; they are not part of it.
- `IMPLEMENTATION.md` notes that bundle source text is repeated in each flow script. Measure
  it as part of the memory work; it multiplies with workers.

## What is good and should stay

- The execution contract, especially error policy, after-hook lifecycle and scope ownership.
- `vu.parallel` with deferred callbacks: it gives the scheduler and Studio a clear structure.
- Monotonic `sample.fail` and separating script diagnostics from HTTP samples.
- Measurement discipline: paired runs, server audits, identities, excluded runs explained.
- The integration review found real P1 bugs, and they were fixed with regressions.

## Suggested next assignments

| Order | Work | Done when |
|---|---|---|
| 1 | Move the work to a branch in logical commits; revert formatter churn; remove the tarball | `main` checkout holds only the unrelated work; the branch builds and passes tests |
| 2 | YAML A/B: `HEAD` binary against the branch, mixed and cheap suites | Shared-code regression is known (ideally none) |
| 3 | Runtime cost steps 1–5 above, profiling between steps | Cheap native-only and mixed HTTPS within the Gate 0 budgets, or a documented stop |
| 4 | Substantial-recording Studio gate | The record → edit → validate → compare loop passes on a real recording |
| 5 | Gate 2 decision | Proceed, revise or stop, recorded with the evidence |

Nothing else (more producers, Studio forms, k6 coverage, packaging) until step 5.
