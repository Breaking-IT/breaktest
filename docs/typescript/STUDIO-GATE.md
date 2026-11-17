# Substantial-recording Studio gate

> 2026-11-17: YAML plans were removed. The YAML mentions below (the YAML plan of the same
> recording, the YAML measurements, "as in a plan") record the state at the time of each pass;
> Studio now edits TypeScript projects only.

## Fourth pass: remaining explorer actions (2026-11-17)

**Result: Studio's TypeScript editing has no known gaps that can be closed without an API
decision; validation against a target remains open.**

Built (`apps/studio`):

- "Duplicate profile" and "Set as default profile" for a profile of `defineProject`, from the
  explorer menu. The default is `default: true`, as in a plan; the mark is taken off the others.
- A new request option is written at the place the recorder writes it (name, id, query,
  headers, body, extract, assert, the rest, `after`). Existing options are never reordered.
- Steps can be added inside an `if` and before or after steps in its branches. A branch
  without braces is refused with a message.
- "Extract to function" on a transaction of a flow: the transaction moves to
  `async function name(vu: VU)` before the flow and the flow calls it. Refused when the
  transaction uses a variable the flow declares outside it, or sits in a parallel branch.

Fixed while clicking through: after a form edit that changed neither the label nor the line of
an item (a profile setting, a test duration, a header value), the item kept the positions of
the old text. The next edit was refused and the form fell back to the code view. The explorer
now never keeps a TypeScript item of an older text.

Checked: 350 Studio tests pass, `svelte-check` reports 0 errors. In the browser on the real
recording: duplicate a profile, set it as default, two profile edits and two test edits in a
row through the form, extract a transaction (the import gains `type VU`, the selection follows
the call), duplicate a request, name it (the name is written first), add a pause from the menu.

Not clicked through: adding a step inside an `if` (the recording has none; unit tests only).

Limits: the profile form itself has no "Duplicate" and "Set as default" buttons for
TypeScript; the explorer menu has them. An extracted function stays in the same file.

Still open, each needs an API decision or a target: disabling a step, transaction pacing,
typed profile variables, splitting a recording over files, validation against a real target.

## Third pass: extracted values and explorer actions (2026-11-17)

**Result: the static and interactive parts pass on the real recording; validation against a
target remains open.**

Runtime:

- `vu.vars` is set when a request with `extract` gets a response. Each extracted name that has
  a value is stored in `vu.vars[name]` for that user. No `after` function and no response
  handle are needed. `response.extracted` is unchanged.
- Contract: `docs/typescript/EXECUTION-CONTRACT.md`, section "Extracted values (`vu.vars`)".
  Typed in `packages/breaktest/index.d.ts`. Test: `extracted_values_are_kept_in_vu_vars_per_user`.
- In the four-tool harness, TypeScript measures 77.1 µs per request steady against 68.9 for
  YAML (two runs each). Gatling measures 138.1, k6 202.7 and JMeter fork 178.0 (two runs each,
  measured earlier the same night). See `benches/typescript/CALL-SITE-RESULTS.md`.

Recorder (`crates/bt-recorder/src/typescript.rs`):

- A recorded flow reads every variable, extracted or from the profile, as `vu.vars.name`: the
  engine fills `vu.vars` with the profile's variables when a user starts.
- Recorded output has no `after` function and no state factory. Scripts and conditions of a
  plan get a `vars` object over `vu.vars`.
- On the real 658-request recording, the default `bt import-har` to `.ts` converts. The output
  has 47 header-set constants, 8 uses of `vu.vars` and no `after`.

Studio (`apps/studio`):

- New for TypeScript: remove, duplicate and add a step (request, pause, transaction, parallel)
  from the explorer.
- New forms: a flow (name, on error, profile), tests and profiles inside `defineProject`.
- "Disable" is refused with a message, because TypeScript has no form for it.
- 332 Studio tests pass. `svelte-check` reports 0 errors.
- Checked in the browser on the real recording: the test form, flow form and pause form open
  with the right values. Deleting a step removes it, selects its neighbour and offers Undo.
- Not clicked through: duplicate, adding steps from the context menu, and editing a test or
  profile through the form (unit tests only).
- Known limits: a newly added option is appended at the end of its object. "Duplicate profile"
  and "Set as default profile" do nothing useful for TypeScript profiles. Steps cannot be added
  inside an `if`.

Static gate script (`apps/studio/tests/gate/typescript-gate.ts`) on the regenerated real
recording:

- 658 requests, 0 parse diagnostics.
- Rename of all 658 requests succeeds.
- 66 of 66 sampled moves succeed.
- 132 of 132 response rules succeed.
- A stale edit is refused. Comments are kept.

Still open:

1. Validation and comparison with the recording against a real target. None was contacted.
2. Profile variables in a flow still have no typed access.
3. Transaction pacing has no TypeScript form and is refused on import.
4. Everything is in one file.
5. Five-pair acceptance benchmarks and Linux measurements.
6. Nothing is committed.

## Second pass: new recorder output (same day)

**Result: the static and interactive parts pass on the real recording; validation against a
target and the items under "Still open" remain.** The emitter
(`crates/bt-recorder/src/typescript.rs`) was rewritten after the first pass below.

| Measure | First pass | Second pass |
|---|---:|---:|
| Default `bt import-har` to `.ts` | fails | converts (a transaction delay is a pause before it) |
| Size | 693 KB | 441 KB |
| Lines over 200 characters | 658 | 106 (single long header or URL texts) |
| Median line | one request per line, up to 17 305 | 38 characters |
| Requests reachable for a move (66 sampled) | 2 | 66, all moves succeed |
| Extra explorer rows (`Branch N`, `Scope`, `For`) | 631 | 0 |
| Shared header sets | copied into 658 requests | 47 constants, shown under Shared → Headers with a form |
| Correlated value | `String(vu.state["x"] ?? "")` and a wrapper block | `vu.state.x`, typed, set in the request's `after` |

What the output looks like now:

```ts
const recordedCommon = { "user-agent": "…" };
const state = () => ({ oauth_state: "" });
type State = ReturnType<typeof state>;

export const recorded = flow({ name: "…", state }, async (vu) => {
    await vu.transaction("Login", async () => {
        await vu.parallel([
            () => vu.get("/authorize", {
                id: "n707",
                headers: { ...recordedCommon, accept: "text/html" },
                extract: { oauth_state: { from: "headers", regex: "state=([^&]+)" } },
                after(response) {
                    vu.state.oauth_state = response.extracted.oauth_state ?? vu.state.oauth_state;
                },
            }),
        ]);
        await vu.post(`/login?state=${vu.state.oauth_state}`, { json: { remember: true } });
    });
});
```

Shared transactions become functions (`await login(vu)`). Scripts and conditions of a plan get a
`vars` object over `vu.vars`, so they see the same values as the flow; data files need nothing:
their columns are in `vu.vars`.

Checked:

- `cargo test -p bt-recorder -p bt-import`: pass. `-p bt-cli --test typescript_cli`: 8 of 9
  pass, including both tests that run emitted TypeScript with scripts; the ninth
  (`browser_bridge_…`) needs built Studio assets, which this worktree's build does not have.
- A generated flow with header sets, a shared transaction, two extractors in a parallel
  branch and their use in a path, a header and a JSON body ran against a local test server
  that checks the values: 6 requests, 0 errors (frozen `9c80967` runtime).
- 315 Studio tests and `svelte-check` pass. In the browser on the real file: the correlated
  request shows its extractor in the form and `${vu.state.…}` in its address.

Still open:

Items 2 and 5 of this list are addressed by the third pass above (item 2: `vu.vars`; item 5: explorer actions and forms, except helper extraction; "Disable" is refused).

1. Validation and comparison with the recording against a real target.
2. An API decision: a request that extracts needs the `after` line to keep the value.
   If extracted values were kept by the runtime (for example `vu.vars.x`), Studio's "add
   extractor from the recorded response" would be one edit instead of two.
3. Profile variables in a flow (`${thinkMin}`) still go through `(globalThis as any).vars`;
   the API has no typed way to read them.
4. Transaction pacing has no TypeScript form and is still refused.
5. Forms for flows, tests and profiles; add, duplicate, remove and disable in the explorer;
   helper extraction from the explorer.
6. Everything is in one file; 47 header constants take the first 600 lines.

## First pass

2026-11-16, branch `claude/studio-ts-gate` (from `codex/typescript-gate2-revision` at `9c80967`).

**Result: not passed.** The recorder cannot produce TypeScript with its default options, and
what it produces with `--delay none` is not a file a person can read or maintain. Studio's
side improved a lot in this pass and now handles the generated file, but the generated
file is the blocker. The emitter findings below are for whoever owns `crates/bt-recorder`.

## What was run

- Recording: the real `stl_lotkopen` HAR (not in the repository; converted in a scratch folder).
- Binary: the frozen `bt-candidate-isolated` build of `9c80967`.
- `bt import-har <har> --out x.ts` → **fails**: `Transaction delay/pacing needs manual conversion`.
  `as-recorded` (the default), `fixed` and `random` all fail; only `--delay none` converts.
- With `--delay none`: 658 requests, 8 transactions, 76 parallel blocks, 6 correlations applied.
- Static part: `apps/studio/tests/gate/typescript-gate.ts <file>` (outline, rename of every
  request, moves, response rules, stale guard, comment preservation).
- Interactive part: the browser Studio (`bt studio` as API, the frontend of this branch) on
  that file: select, rename, recorded response, drag to reorder.

No run against the live application; validation and comparison with the recording are open.

## The generated file (emitter, `crates/bt-recorder/src/typescript.rs`)

| Measure | Value |
|---|---:|
| Size | 693 KB (the YAML plan of the same recording: about half) |
| Lines over 200 characters | 658 of 2121 (every request) |
| Longest line | 17 305 characters |
| Requests without a name | 611 of 658 |

1. **Default import fails.** A transaction delay has no TypeScript form, so the conversion
   stops. It should become a `vu.sleep(...)` before the transaction, or the API needs a place
   for it.
2. **Every request is one line of quoted JSON**: `vu.request("GET", "…", { "rec": "…",
   "headers": { "user-agent": "…", … } })`. Wanted: `vu.get("/path", {` with one option per
   line, unquoted keys.
3. **Shared header sets are copied into every request.** The YAML has `useHeaders:
   [recorded-common, …]`; the TypeScript repeats the same user-agent 658 times. Wanted:
   `const recordedCommon = { … }` once, and `headers: { ...recordedCommon, accept: "…" }`.
   Studio already reads and writes that form as header sets (see below).
4. **Correlation is a shim, not code.** Each extracting request is wrapped in
   `{ const response = await …; vu.state["x"] = response.extracted["x"]; }`, uses are
   `String(vu.state["x"] ?? "")`, and the flow starts with
   `for (const key of [...]) { … (globalThis as any).vars.get(key) }`. This needs an API
   decision. Recommendation: extracted values are readable from one per-user place
   (`vu.vars.x`), so an extractor needs no wrapper and a use is `` `…${vu.vars.x}` ``.
5. **`async () => { await vu.request(…); }` for every parallel branch** instead of
   `() => vu.get(…)`, and `{ concurrency: 100 }` on every block although it is the default.
6. Inline scripts get a 600-character `VARS` line and a `Proxy` shim each; the lotkopen
   recording has none, so this is from reading the emitter, not measured.
7. Everything is in one file: flow, profile and test.

## Studio: what failed and what this branch changed

| Finding on the real file | Before | Now |
|---|---|---|
| Request form | A box for an option name and one for an expression, plus a source textarea | The same form as for a plan: method, address, name, parameters, body, headers, assertions, extractors, advanced, recorded request and response |
| Reordering | 64 of 66 sampled requests could not move at all (each is alone in its branch); moving into or out of a transaction or parallel was refused | Before, after and into, across transactions and parallels; a step becomes a branch and back |
| A move that breaks a variable | Not checked (declarations were simply not movable) | Refused with the variable's name |
| Explorer after any edit | Collapsed and lost the selection (items were identified by text position) | Stays; items are identified by their place in the tree |
| One extra level per parallel request (`Branch N` → request) | 623 extra rows | A branch of one step is shown as that step |
| Unnamed request label | `REQUEST "https://…"` | `GET /path` |
| Outline of the 693 KB file | 41 ms | Same |
| Form edit (rename) | 10 ms each | Same |
| Stale edit refused, comments kept | Yes | Yes |

How the form works: a step written as plain data is shown to the existing form inspector as
the same step in plan form, and an edit is written back changing only the option that
changed. A value that is code is shown as `${expression}` and written back as it was;
`headers: { ...a, ...b, k: "v" }` is shown as header sets `a`, `b` plus own headers. Options
that are computed, and `after(response, sample) { … }`, stay in the code view of the step.

Checked: 314 Studio tests and `svelte-check` pass. In the browser on the real file: rename
keeps the tree open and selected, the recorded response opens, a drag reorders a request out
of a parallel block and the selection follows it.

## Open before the gate can pass

1. Emitter items 1–5 above, then this pass again on the new output.
2. Validation run and comparison with the recording (needs a target; none was contacted).
3. Correlation from a recorded response: adding an extractor works; replacing the value in
   later requests depends on item 4.
4. Helper extraction (a transaction to an imported function) and editing flows, tests and
   profiles in forms: not built for TypeScript.
5. Add, duplicate, remove and disable from the explorer are refused for TypeScript items.
6. `For` appears as the first step of the flow (the generated variable loop of item 4).
