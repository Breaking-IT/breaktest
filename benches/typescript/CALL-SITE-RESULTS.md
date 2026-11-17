# TypeScript runtime: call-site cache and comparison with other tools

Date: 2026-11-17. Machine: macOS ARM64, Apple M4 Pro. This is a desktop with background activity.

## What changed in the runtime

- **Request call sites.** The compiler (`crates/bt-plan/src/typescript.rs`) gives every `vu.get`, `post`, `put`, `patch`, `delete` and `request` call a site. It marks which options can differ between calls:
  - mode 1: none;
  - mode 2: only the name, the recording id, a JSON body, and header or query values;
  - mode 0: anything.
- The engine (`crates/bt-engine/src/exec/jsflow.rs`, `site_shape` and `rebind`) converts and prepares a site's options once per worker. Later calls read only the options that can differ.
- Recently prepared requests are kept per site, up to 8 entries. A site whose values are new on almost every call stops using this lookup.
- **Promise hook.** No V8 promise hook is installed now, except while an `after` function runs.
  - This is a behaviour change. An unhandled rejection is reported for the user whose code rejected the promise. Before, it was reported for the user that created the promise.
  - The difference only matters for promises shared between users through module state. The contract does not allow that.
  - Test: `rejection_of_a_shared_promise_is_reported_once_for_the_rejecting_user`.
- **Smaller changes.** Prelude functions that the engine calls are looked up by name once per engine. Pause durations are decoded once per worker. The JavaScript wrappers make fewer allocations per request.

## Four tools, same harness, same night

Harness: `benches/mixed-https/run.py`. HTTP/2 over TLS, 4,000 users, 26 requests per iteration, 26 s pacing, 115 s runs. Two runs per tool. All runs had zero errors. Values are the mean of the two runs.

| Metric | bt Rust, YAML | bt Rust, TypeScript | k6 | Gatling | bt JMeter fork |
|---|---|---|---|---|---|
| CPU µs/request, full run | 72.1 | 83.6 | 213.3 | 168.0 | 228.6 |
| CPU µs/request, steady 52 s window | 69.4 | 80.7 | 202.7 | 138.1 | 178.0 |
| Average memory during load, MiB | 421 | 458 | 2,985 | 690 | 2,774 |
| Peak memory, MiB | 514 | 557 | 3,500 | 728 | 3,357 |

Derived comparisons:

- TypeScript uses 16% more CPU and 9% more memory than YAML.
- Compared with Gatling, TypeScript uses 50% less CPU over the full run and 42% less in the steady window.
- Compared with k6, TypeScript uses about 60% less CPU.
- Compared with the JMeter fork, TypeScript uses 63% less CPU over the full run and 55% less in the steady window.

Raw runs:

- `results/2026-11-17-call-sites/four-tools-yaml-runs.json`
- `results/2026-11-17-call-sites/four-tools-typescript-runs.json`

The TypeScript run used a temporary copy of the harness. That copy writes the plan as `breaktest.config.ts`. The flow is `benches/typescript/mixed.ts`.

Limits:

- Two runs per tool. The acceptance method asks for five pairs.
- One machine only.
- Linux was not measured.
- The same harness measured bt YAML at 58–60 µs/request on the afternoon of 2026-11-16 (`benches/mixed-https/HTTP2-RESULTS.md`). It measured 72 µs that night with the same binary. Conditions that night cost about 20% more. Compare columns within this table only, not across the two documents.

## After the per-feature work (same harness, later the same night)

Response handles, transactions, parallel blocks and changing options were made cheaper after the table above was measured. bt was measured again in the four-tool harness, two runs each, zero errors; the other tools were not rerun.

| Metric | bt Rust, YAML | bt Rust, TypeScript |
|---|---|---|
| CPU µs/request, full run | 72.5 | 80.7 |
| CPU µs/request, steady 52 s window | 68.9 | 77.1 |
| Average memory during load, MiB | 418 | 451 |
| Peak memory, MiB | 504 | 551 |

TypeScript now uses 11% more CPU over the full run and 12% more in the steady window than YAML (16% before), and 8% more memory. Against the Gatling steady figure above (138.1) that is 44% less.

Raw runs: `results/2026-11-17-call-sites/four-tools-yaml-runs-after-agent.json` and `four-tools-typescript-runs-after-agent.json`.

Quick saturation medians, four alternating runs per binary (µs/request, peak RSS): plain request 13.7 (58 MiB, was 79); header values changing every call 15.8 (was 16.8); inside a transaction 14.7 (was 15.2); inside a parallel block 14.9, 111 MiB (was 16.1, 179 MiB); response used 14.3, 59 MiB (was 15.3, 225 MiB).

Note for whoever runs the four-tool harness: it starts `target/release/examples/mock_https` of the main checkout. The HTTP/2 version of that server exists only as uncommitted changes there; a build of the examples from another worktree into the same target folder replaces it with the HTTP/1.1 version and every run then fails the protocol audit.

## TypeScript against Gatling in the Gatling harness

Harness: `benches/typescript/gatling_cpu.py`. Two measured pairs after a warmup pair. Raw data: `results/2026-11-17-call-sites/gatling-comparison.json`.

| CPU µs/request | TypeScript | Gatling | Difference | TypeScript before the change |
|---|---|---|---|---|
| Mixed HTTPS, whole run | 115.2 | 167.5 | −31% | 107.2 |
| Mixed HTTPS, steady | 114.9 | 145.0 | −21% | 104.4 |
| Cheap HTTP, whole run | 29.5 | 53.0 | −44% | 36.5 |
| Cheap HTTP, steady | 28.0 | 36.7 | −24% | 34.5 |

- The cheap HTTP steady case failed before. TypeScript used 5.9% more CPU than Gatling. It now uses 24% less.
- The mixed case did not improve in this harness. The "before" column was measured on another evening, with five pairs. The small increase is within the variation between sessions.
- Cheap HTTP average memory: 60 MiB for TypeScript (134 MiB before), and 348 MiB for Gatling.

Open question: for the same YAML plan, binary and payloads, this harness and `benches/typescript/run.py` report about 100 µs/request for bt. `benches/mixed-https/run.py` reports 72 µs. The cause was found later; see "Why the two harnesses disagree". Worker count (4 or 14), output format flags and the binary revision were ruled out.

## Why the two harnesses disagree (found 2026-11-17)

`benches/mixed-https/run.py` reports about 70 µs/request for bt where `benches/typescript/run.py`, `gatling_cpu.py` and hand runs report about 104 µs for the same plan, binary, server and payloads. The difference is the first harness's sampler: every 0.5 s it runs one `ps` call that names two processes. Adding only that call to a run of the second kind brought bt from about 104 to about 68 µs/request and the mock server's CPU down by about a quarter, with identical request and connection counts and zero errors. The same call with one process had no effect; the second process can be any process.

| Run | µs/request | Server CPU |
|---|---|---|
| Four-tool harness as is (two runs) | 70.6, 72.0 | 21.7 s, 22.3 s |
| Second harness's setup, no sampler (two runs) | 103.7, 103.3 | 29.4 s, 29.6 s |
| Same, with the first harness's client flags and statistics polling, no `ps` | 106.7 | 29.2 s |
| Same, plus `ps` on client and server every 0.5 s | 65.6–67.8 | 20.1–21.8 s |
| `ps` on the client only | 99.0 | 29.5 s |
| `ps` on the server only | 100.6 | 29.5 s |
| `ps` on the client and an unrelated process | 71.4 | 23.4 s |

The mechanism is not confirmed. A likely one is that the periodic process-table scan changes how macOS places or clocks the lightly loaded threads (performance or efficiency cores, clock speed), so the same work takes less CPU time. Consequences:

- CPU time per request on this machine depends on how the run is observed. Compare numbers only within one harness.
- The four-tool table was measured with the sampler running for every tool, so its columns were measured alike; whether the effect is the same size for the JVM tools and k6 was not tested.
- The Gatling-harness comparison has no sampler for either side.
- Both harnesses should sample the same way before their numbers are put side by side, and acceptance numbers should come from Linux, where this effect is not expected.

## Quick saturation measurements

Setup: `benches/typescript/quick`. 200 users, 2 workers, HTTP/1.1, 256-byte response. Values are CPU µs/request.

| Case | CPU µs/request |
|---|---|
| YAML | 11.5 |
| TypeScript before the change | 19.5 |
| TypeScript, fixed options | 13.7–14.0 |
| TypeScript, changing name | 14.2 |
| TypeScript, changing address | 13.7 |
| TypeScript, header values that change on every call | about 17 |
| TypeScript, request inside a transaction | 15.6 |
| TypeScript, request inside a parallel block | 16.5 |
| TypeScript, response object used | 16.0 |

- Each value is a single back-to-back run on a noisy desktop. Differences of a few percent are noise.
- Peak memory in the plain TypeScript case: 76 MiB. For YAML it was 15 MiB.
- Work on the transaction, parallel, response and header cases is in progress.

## Verification

- `cargo test -p bt-engine -p bt-plan` passes.
- This includes a new test, `call_sites_send_each_calls_own_values`. It changes name, header, query and JSON body at one call site. It also covers an optional header and a fixed site with a changing address.

## Not measured

- Five-pair acceptance runs for the four-tool and Gatling comparisons.
- Linux x86-64 and ARM.
- Transaction, parallel, response and header cases in the full harness.
