> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# Rust performance testing tool (working name: `breaktest-rs`)

## Context

BreakTest today is a JMeter fork: Java, thread/heap heavy, XML plans that do not diff. The goal is a
new tool built for low memory and low CPU per request:

- **Engine** in Rust, headless, separate from the GUI. HTTP/1.1, HTTPS, HTTP/2, HTTP/3 (QUIC).
- **Studio** in Tauri (Mac, Linux desktop, Windows): modern, fluent, keyboard driven, with UI-mode and YAML-mode on the same plan.
- **Plans** in git-friendly YAML, plus a real scripting language for complex logic (the Groovy replacement).
- **Results** written to BreakTest DB with the same data as the JMeter fork: requests, transactions, virtual users, errors.

### Decisions from the interview

| Topic | Decision |
|---|---|
| Plan format | Declarative YAML, **evolved** from the YAML v1 on branch `claude/yaml-runner-engine` (profiles, scenarios/workloads, steps), freed from JMeter semantics |
| Scripting language | **JavaScript on V8** (decided 2026-11-10 after the Phase 0 benchmark, `benches/script-engines/REPORT.md`), TypeScript typings for the editor. JIT on by default, `--jitless` as a setting for memory-tight runs. QuickJS stays possible behind the same `ScriptEngine` trait as a lean build option. Extra reason: snippets can be copied from web pages |
| Repository | **New repo, Cargo workspace**, created now at `~/git/breakingit/breaktest-rs` (rename when a product name exists) |
| Results store | **BreakTest DB** (protocol `breaktest-db-v1`), not TimescaleDB/pg-proxy |
| Studio UI | Tauri 2 + **Svelte 5 + TypeScript** |
| v1 extras | **Recorder (proxy + HAR import)** and **live results inside Studio** |
| Distribution | **Platform only**: engine is single-process; the BreakTest platform's agents fan out. No controller/worker protocol in the engine |
| Not in v1 | JMX / YAML v1 import, platform load-generator agent support (designed for, built after v1) |
| Script isolation | **Shared script, state in `vars`** (benchmark model C, Gatling's architecture): one script engine instance per worker thread, compiled script shared by all users, no script engine or script globals per user. Not k6's runtime-per-user model |
| Per-user state | One lean **session** per virtual user (see "Virtual user session"); metrics are never kept per user |
| Connection memory | Target a few KB per idle connection through shared per-worker buffers; the default hyper + rustls stack is only the comparison row |

### What already exists and is reused

- `extras/http-cpu-bench/` (this repo): Rust stub (`bench-stub`), baseline load generator (`bench-loadgen`, hyper + rustls) and the `cpu_us_per_req` method in `run.sh`. The new engine is measured with the same stub and method, and `src/loadgen.rs` is the starting point for the HTTP hot path.
- `examples/yaml/shop.yaml` and `flows/home.yaml` in worktree `.claude/worktrees/yaml-runner-engine`: the YAML v1 vocabulary to evolve.
- `~/git/jgaalen/breaktest/loadgenerator/jmeter/jmeter-breaktest-db-writer/` (`JMeterBreakTestDBBackendListenerClient.java`): the writer contract to port.
- `~/git/jgaalen/breaktest/breaktest-db/service/` (Rust, `src/wire.rs`, `OPERATIONS.md`): the real server, used as the conformance target in tests.
- Settled product rules carried over: samples stream immediately and carry their parent transaction (no "parent mode"); a new user per iteration never reuses connections or TLS sessions; scenarios own the workload settings.

---

## Phase 0 — Repository bootstrap and scripting benchmark (first, decision gate)

Create the repo and one crate: `benches/script-engines`. Nothing else is built until you pick the language.

**Candidates** (each a separate binary so memory is attributable):

| Row | Engine | Crate |
|---|---|---|
| `quickjs` | QuickJS-NG, interpreter | `rquickjs` |
| `luau` / `luau-jit` | Luau interpreter and native codegen | `mlua` (`luau`, `luau-jit`) |
| `v8` | V8 with JIT | `v8` (rusty_v8) |
| `rust` | Native Rust port, the floor | — |
| `groovy` | Your script as-is on the JVM (compiled JSR223), the status quo | small Java harness, like `extras/http-cpu-bench/java` |

**Scripts**

1. Your IBAN generator, ported 1:1 (same random draws, mod-11 retry loop, mod-97 check, formatted output, `vars.put`, `log.info`). The Groovy version uses `BigInteger`; JS gets both a `BigInt` and a chunked mod-97 variant, Luau the chunked variant (it has no big integers), so the comparison is fair.
2. A glue script: parse a ~20 KB JSON response, pick a value, build a string, set a variable. This is the common case and is dominated by host functions, so the decision does not rest on pure compute only.

**Isolation models** (memory depends more on this than on the engine):

- A: one VM per virtual user (maximum isolation)
- B: one VM per worker thread, one context/sandbox per user (the intended engine design)
- C: one VM per worker thread, shared globals, per-user state object only (leanest)

**Measurements**, at 1000 and 5000 concurrent users:

| Metric | How |
|---|---|
| Startup | process start → first result; engine init; script compile; per-user context creation |
| Memory | RSS and engine heap after all users ran once, and peak after 60 s steady run; reported per user |
| Speed | max executions/s on 1 core and all cores; ns per execution (p50/p99) |
| CPU at fixed load | every user executes once per second for 30 s after 10 s warmup → `cpu_us_per_exec` (user+sys), same method as `http-cpu-bench` |
| Secondary | binary size, clean build time |

Run on this Mac (arm64) and on Linux arm64 in Docker (Docker here is arm64; emulated x86-64 numbers would be meaningless). An x86-64 run needs a real x86 machine and is still open.

**Status and findings so far** (repo `~/git/breakingit/breaktest-rs`, harness built, all engines pass the correctness check):

- "VM" in the benchmark means a script engine instance in the process (QuickJS runtime, Luau state, V8 isolate), not an OS virtual machine. The report says "engine instance".
- Memory is decided by the isolation model, not the language. Idle resident memory, 1000 → 5000 users, IBAN script: model B (own globals per user) V8 204 → 936 MB, QuickJS 67 → 321 MB, Luau 21–40 → 70–161 MB; model C (shared script, only `vars` per user) V8 23 → 33 MB, QuickJS 4.3 → 5.4 MB, Luau 8–9 → 10 MB. Model A (engine instance per user) costs 190 KB (QuickJS) to 1.1 MB (V8) per user.
- Model B memory is permanent for the life of the user, also while idle; in model C a script only uses memory while it runs.
- **Model C is the default for the engine**, so the language choice rests on CPU at realistic rates, start-up and familiarity. The fixed-load numbers decide that; report pending.

**Deliverable:** `benches/script-engines/results/<timestamp>/results.csv` and `REPORT.md` with a table per metric and a recommendation. **You decide the language from that report**; Phases 1–2 do not depend on it and can proceed meanwhile.

---

## Architecture

```
breaktest-rs/
  crates/
    bt-plan        YAML model, JSON Schema, validation, includes, variable templates
    bt-http        HTTP/1.1, HTTP/2, HTTP/3 client, TLS, cookies, DNS, timings
    bt-script      ScriptEngine trait + the chosen engine, host API
    bt-engine      scheduler, VU runtime, step executors, extract/assert, data sources
    bt-metrics     sample events, per-second aggregation, histograms, sinks
    bt-writer-db   BreakTest DB writer (breaktest-db-v1)
    bt-writer-csv  streaming request and transaction CSV writer
    bt-control     control protocol shared by engine, CLI and Studio
    bt-recorder    recording proxy, HAR import, correlation suggestions
    bt-cli         the `bt` binary: check / validate / run / record / fmt
  apps/studio      Tauri 2 shell (Rust) + Svelte 5 frontend
  benches/         script-engines, http (wraps the existing stub and method)
  schemas/         generated plan JSON Schema
  examples/
```

**Engine and Studio are separate processes.** Studio starts the standalone `bt` binary. The current protocol is newline-delimited JSON events on stdout, diagnostics on stderr, and a `stop` line on stdin with `--control`. CLI, CI and Studio execute the same binary. The processes have separate event loops but still share the machine’s CPU and memory. Studio's Rust side links `bt-plan` directly for parsing, validation and formatting, so editing feedback needs no process hop.

### Engine (`bt-engine`, `bt-http`)

- **Thread per core.** One single-threaded async runtime per core; a virtual user is an async task pinned to one worker, a few KB of state, never an OS thread. No work stealing, so no cross-thread wake-ups, which the existing benchmark showed to dominate CPU for small responses. Script VMs are per worker, which matches engines that are not thread-safe.
- **Compile once.** YAML → validated model → immutable compiled program shared by all users. `${var}` templates, regexes, JSONPath and scripts are compiled at load; per-request work is filling buffers.
- **HTTP stack:** `hyper` (HTTP/1.1, HTTP/2), `rustls`, `quinn` + `h3` (HTTP/3, by Alt-Svc upgrade or forced). Each user owns its connections like a browser; new user per iteration drops connections and TLS sessions. Bodies are streamed and discarded unless an extractor, assertion or script needs them; decompression only on demand; pooled buffers; bounded capture. Own lean cookie jar, cached DNS with host overrides, proxy and client-certificate support.
- **Timings per request:** connect, TLS, latency (first byte), response time, sent and received bytes, response code, success — exactly the columns of the sampler table.
- **Workloads:** closed model (users, ramp-up, duration, iterations, pacing) and open model (arrival-rate schedule, max users), per scenario workload, as in YAML v1.
- **Steps v1:** `request`, `transaction`, `parallel`, `repeat` / `while` / `if` / `forEach`, `include`, `think` (timers), `csv`, `extract` (regex, JSONPath, header, boundary, CSS/XPath), `assert` (status, contains, JSONPath, duration, size), `script`, `set`.
- **Limits:** runaway scripts are interrupted (time and memory limits per call).

### Virtual user session

Everything a user owns; all else (compiled plan, scripts, buffers) is shared per worker thread.

| Part | Contents | Notes |
|---|---|---|
| Identity | user number, workload, iteration counter, start time | names, reports, scripts |
| Variables | `vars`, like JMeter variables | names known from the YAML get a fixed slot at plan compile (array index, no hashing); names created by scripts go to a small overflow map |
| Cookies | cookie jar | separate from `vars`: domain, path and expiry rules |
| Connections | open HTTP/1.1 connections, HTTP/2 and HTTP/3 (QUIC) sessions, TLS session tickets | owned by the user, like a browser |
| Other HTTP state | Alt-Svc (hosts offering HTTP/3), auth state, optional HTTP cache and DNS cache | |
| Flow position | place in the flow, loop counters, parallel branches | the state of the user's async task, no separate structure |
| Open transactions | start time, byte totals, error flag per running transaction | so each sample carries its parent transaction |
| Data and timing | CSV cursor (when per user), random seed, pacing deadline | per-user seed makes runs reproducible |
| Last response | status, headers, body for extractors, assertions, scripts | lives until the next request; buffers come from the worker's pool |
| Metrics | nothing | each sample goes straight to the worker's queue for the writer |
| Script state | nothing | scripts are shared and read/write `vars` |

- **Lifecycle:** a new user each iteration drops cookies, connections and TLS tickets. There is no emulated browser cache: every request is sent as written.
- **Open:** whether `vars` reset each iteration. Proposal: keep for a continuing user, reset for a new user (JMeter always keeps them).

### Connection memory

The default stack keeps tens of KB per connection (rustls receive buffer up to a full 16 KB record, hyper's 8 KB HTTP/1.1 read buffer, HTTP/2 header tables). None of that is required for an idle connection:

- one read/decrypt scratch buffer per worker thread; a connection holds bytes only for a partially received record
- rustls's unbuffered API, so the engine owns all buffers and an idle connection keeps only its TLS state
- grown buffers return to the worker's pool when the response is complete
- smaller HTTP/2 header tables where it does not hurt

Both figures are estimates until measured. Phase 2 sets a measured budget per idle connection (target: a few KB) with default hyper + rustls as the comparison row.

### Plan format (`bt-plan`)

Evolution of YAML v1, version 2:

```yaml
version: 2
name: Shop
defaults: { http: { baseUrl: ${baseUrl}, responseTimeout: 60s } }
profiles:
  local: { default: true, variables: { baseUrl: http://localhost:8080 } }
flows:                       # was threadGroups
  checkout:
    steps:
      - csv: { file: data/customers.csv, variables: [email] }
      - include: flows/home.yaml
      - transaction:
          name: Checkout
          steps:
            - request:
                name: Pay
                method: POST
                path: /api/checkout
                before: [{ script: { file: scripts/iban.js } }]   # extension per Phase 0
                body: ${customerJson}
                extract: { orderId: { jsonpath: $.id } }
                assert: [{ status: 200 }]
scenarios:
  load:
    workloads:
      - { flow: checkout, users: 20, rampUp: 1m, duration: 10m, pacing: { fixed: 15s }, profile: local }
```

- Multi-file by design (`include`, script files, data files) so diffs stay small.
- JSON Schema generated from the Rust types; used by Studio and by any editor through `# yaml-language-server: $schema=`.
- `bt check` (static), `bt validate` (1 user, 1 iteration, full capture), `bt fmt`.
- `flows` is a proposed name; confirmed when the schema draft is reviewed.

### Scripting (`bt-script`)

One host API defined in Rust and exposed to whichever engine wins: `vars`, `log`, `request` (mutable before send), `response` (status, headers, lazy body/JSON), `vu`, `profile`, `fail()`, and helpers implemented natively (`crypto`, `base64`, `uuid`, `random`, `json`, `time`, ad-hoc `http.send`). Hooks: before/after request, standalone `script` step, custom extractor/assertion, setup/teardown. Scripts are precompiled at plan load, once per worker thread, and shared by all users: each script runs as a function in strict mode with the built-ins frozen, so it cannot leak globals to other users; per-user state goes through `vars`. Type definitions ship with the tool for editor completion. The `ScriptEngine` trait keeps a second engine possible later.

**Web-compatible globals.** V8 alone provides only the language (`JSON`, `Math`, `Date`, `RegExp`, `BigInt`), not what a browser adds. So that snippets copied from a page work, the engine supplies the common non-DOM browser APIs, implemented in Rust: `atob` / `btoa`, `TextEncoder` / `TextDecoder`, `URL` / `URLSearchParams`, `crypto.getRandomValues`, `crypto.randomUUID`, `crypto.subtle` (digest, HMAC, common sign/encrypt), `console`, `structuredClone`. There is no DOM (`window`, `document`): a snippet that reads the page must take its input from the response or from `vars` instead. `fetch` from a script maps to the engine's HTTP client so the request is measured like any other.

### Metrics and BreakTest DB writer (`bt-metrics`, `bt-writer-db`)

Workers push compact sample events (interned names, integer timings) into per-worker queues; one aggregator thread feeds the sinks:

1. **BreakTest DB writer**
2. **Live stream** to Studio/CLI: per-second aggregates with histograms, VU counts, errors, sampled request/response traces
3. **Console summary** and a local result file for CI

**Writer contract, ported from the Java plugin** (`breaktest-db-v1`):

- `POST /runs/{runId}/hello` with a run/source-scoped bearer token → `incarnation`, `accepted_sequence`, `checkpoint_sequence`, `sealed`.
- `POST /runs/{runId}/ingest/batch`: zstd-compressed `multipart/mixed`; each part has `X-Table: public.<table>`, `X-Format: binary` and PostgreSQL COPY binary rows. Headers `X-Sequence`, `X-Incarnation`, `X-Run-Id`, optional `X-Watermark-Us`. Then `/watermark` for idle sources and `/finish` as the final barrier.
- Rows (non-synthetic): requests `time, run_id, location, transaction_name, sampler_name, success, request_size, response_size, response_code, connect_time, latency, response_time`; transactions (8 columns); errors (16 columns incl. URL, assertion messages, request/response headers, bounded body, UUIDv7 id); virtual users `time, run_id, location, node_name, active, started, finished`; runtime metrics (9 columns, engine CPU/memory).
- Behaviour: flush every second, ≤ 20 000 request rows per part, ≤ 4 MiB decoded per batch, 1 lane by default (max 4), 64 MiB bounded outbox, retry the same bytes with the same sequence, `409` → re-hello and rebase, `429` → back off, any unrecoverable failure stops the run, ordered shutdown progress lines so the platform agent's drain watch works later.
- Watermarks are simpler than in Java: the engine owns the clock and tracks the earliest in-flight request start per worker.

**Tests:** golden-bytes comparison with the Java plugin for identical samples, and integration tests against the real `breaktest-db serve` built from `~/git/jgaalen/breaktest/breaktest-db/service`.

To verify while building: exact names and column lists of the transaction, error, VU and runtime-metric tables (Java source around the `requests_raw` definition), whether the service needs a new producer identifier or schema fingerprint for this engine, and how a standalone (non-platform) run obtains a run id and token.

### Studio (`apps/studio`)

- **Stack:** Tauri 2, Svelte 5 + TypeScript, Vite, CodeMirror 6 (YAML and script editing, schema-driven completion and inline diagnostics), uPlot (live charts), virtualized trees and tables.
- **One source of truth:** the YAML files on disk. UI-mode edits are applied as minimal patches that keep comments and formatting; YAML-mode edits re-render the UI. Undo/redo spans both modes. A short spike decides where the lossless YAML editing lives (the `yaml` JS library's Document API in the frontend, proven for comment-preserving edits, versus a Rust CST shared with `bt fmt`).
- **Layout:** project tree (plan, flows, scenarios, profiles, scripts, data) · step tree with forms · editor · results dock.
- **Run and debug:** Validate (1 user, full request/response inspector, variables per step), Run (live charts for response times, throughput, errors, VUs; transaction and request tables; error details).
- **Keyboard first:** command palette (`Cmd/Ctrl+K`), go to anything (`Cmd/Ctrl+P`), toggle UI/YAML (`Cmd/Ctrl+E`), validate (`Cmd/Ctrl+Enter`), run (`Cmd/Ctrl+R`), stop (`Cmd/Ctrl+.`), add / duplicate / move / disable step, shortcut cheat sheet (`?`), rebindable keymap.
- **Look:** design tokens, dark and light theme, 60 fps interactions as an acceptance criterion (measured on a 2 000-step plan).

### Recorder (`bt-recorder`)

Recording proxy (hyper + rustls, per-install CA via `rcgen`, HTTP/1.1 and HTTP/2) and HAR import. Host and static-asset filters, grouping into transactions by page and think-time gaps, recorded think times, and correlation suggestions (dynamic values in responses that reappear in later requests become `extract` + variable). Output is plan YAML; Studio has a recording view, the CLI has `bt record`.

---

## Phases

| # | Phase | Result |
|---|---|---|
| 0 | Repo + scripting benchmark | Report; **you choose the language** |
| 1 | Plan format v2 | Schema, parser, validator, `bt check`, `bt fmt`, example plans |
| 2 | Engine core | Scheduler, VU runtime and session, lean connection buffers with a measured per-connection budget, HTTP/1.1 + HTTP/2, steps, extract/assert, CSV, timers, transactions, parallel; `bt run` with console summary; measured with the `http-cpu-bench` stub |
| 3 | Scripting | Chosen engine behind `ScriptEngine`, host API, type definitions |
| 4 | Metrics + BreakTest DB writer | Live aggregates, writer with conformance tests against the real service |
| 5 | HTTP/3 | QUIC client, Alt-Svc upgrade, forced mode |
| 6 | Studio | Control protocol, shell, YAML-mode, UI-mode, two-way sync, validate/run, live results, shortcuts |
| 7 | Recorder | Proxy, HAR import, correlation suggestions, Studio recording view |
| 8 | Packaging | Signed installers (macOS universal + notarized, Windows, Linux AppImage/deb/rpm), static engine binaries, Docker image, auto-update, CI matrix |
| later | After v1 | Platform load-generator agent support, JMX / YAML v1 import, more protocols (WebSocket, gRPC) |

Phases 1–2 start right after the benchmark harness is running; 3 waits for your decision; 4 and 5 are independent of each other; 6 needs 1, 2 and 4.

**Performance targets** (set as budgets in CI after the Phase 2 baseline, not promises yet): CPU per request close to the raw `bench-loadgen` baseline, and memory per kept-alive user an order of magnitude below the Java fork.

---

## Verification

- **Phase 0:** `cargo run --release` per engine binary through the bench runner; `results.csv` and `REPORT.md` reproduce on a second run within the noise the report states.
- **Plan:** unit tests on parse/validate/format round-trips (comments preserved); schema checked against the examples.
- **Engine:** integration tests against a local stub for each protocol (HTTP/1.1, HTTPS, HTTP/2, HTTP/3); `extras/http-cpu-bench/run.sh`-style comparison with `bench-loadgen`, BreakTest, k6; memory per user at 1 000 / 5 000 / 20 000 users.
- **Writer:** golden bytes vs the Java plugin; end-to-end against `breaktest-db serve` (hello → batches → watermark → finish), then query the run and compare counts, errors and VU series with what the engine sent; retry, `409` and `429` paths with a fault-injecting proxy.
- **Studio:** component tests, WebDriver end-to-end (open plan, edit in UI-mode, confirm YAML diff is minimal, validate, run, see live results), frame-time check on a large plan, builds on macOS, Windows and Linux in CI.
- **Recorder:** record a scripted browser session against the stub, replay the generated plan, same requests in the same order.

## Notes for execution

- The new repo lives outside this session's folder; directory access to `~/git/breakingit/breaktest-rs` is requested at the start. The JMeter fork repo is not modified.
- Open points that do not block Phase 0: product/repo name, licence, and the standalone token flow for BreakTest DB.

## Implementation checkpoint — 2026-11-11

- Studio now has a collapsible plan explorer (including transactions and parallel groups),
  expand/collapse-all, arrow-key navigation, and automatic ancestor expansion when selecting
  through the command palette. Disclosure controls do not change the selected step.
- Explorer and results sizes can be changed by dragging dividers or using their arrow keys.
  The explorer can move to either side. Results can dock below/beside the editor, hide, or
  float in a movable, resizable in-app window. Dock position and panel sizes persist locally;
  Reset layout restores defaults. Separate OS pop-out windows remain future work.
- Studio stops launching a run when saving the edited plan fails.
- `examples/benchmark-rust` translates the supplied `BenchMark_Rust.jmx` purchase scenario
  into native YAML with JavaScript hooks and four protocol entry points. The initial live
  replay completed all 97 requests and 11 transactions without errors; forced HTTP/1.1,
  HTTP/2 and HTTP/3 replays also passed. See its README for
  the mapping, regression checks, and remaining parity boundaries.

### Studio editing follow-up

- Drag/drop reorders steps, moves steps between flows/controllers, and reorders flows,
  scenarios and profiles. Workloads can move between scenarios. The top/bottom of a row
  inserts before/after; its middle appends inside a group (the `then` branch for `if`).
  Moves operate on the open YAML document, preserve node comments, and reject cycles,
  incompatible lists and aliases moved ahead of their anchors. Included files remain
  separate editing surfaces; they are not rewritten by a drop on an include node.
- Request settings now have Parameters, Body, Headers, Assertions, Extractors, Scripts and
  Advanced tabs. Method, target and name stay visible; hooks can be edited inline or by
  script-file reference. Tabs support arrow-key navigation.
- YAML has Collapse all, Collapse requests and Expand all. Folded step bodies display their
  name (or method/path fallback), and explorer navigation reveals the selected folded step.
- Frontend regression checks: `cd apps/studio && pnpm test` (Node 22.6+ for type stripping),
  plus `pnpm check` and `pnpm build`. Browser interaction checks cover dropping a request
  inside a transaction, header edits, tab switching, named folds and fold navigation.

### Standalone execution and CSV follow-up

- Explorer dragging uses pointer capture and explicit before/after/inside targets, avoiding
  native webview drag interception. A selected nested sampler also has a Move out action.
  Verified dragging a sampler above its parallel parent updates both tree and YAML.
- Studio retains only parser/recorder dependencies; it does not link `bt-engine`.
  Validate and Run spawn `bt`, show its executable and PID, and stream events to results.
  Stop requests a graceful drain instead of killing the child and losing buffered output.
- `bt-writer-csv` runs alongside the DB sink, with `--csv` on both Validate and Run and a
  Studio output picker. CSV failures are visible and cause a failing exit status; existing
  files are preserved. See README for columns, units, queue bounds and stop semantics.
- Tests cover CSV escaping, concurrent producers, overflow, complete engine sample output,
  and standalone subprocess validation, overwrite refusal, live events and stop/drain.

### Element creation and validation feedback

- Explorer right-click / Add menu inserts all supported step types into the YAML AST,
  with before/after/inside placement, unique flow IDs, and a New test plan action.
  Existing comments are retained. CSV and include paths must be filled in by the user.
- Validation skips simulated think time while preserving load-run behaviour. Standalone
  events now include startup phase and requestStart, with ticks during validation too.
  Studio reveals hidden results, displays pending requests and elapsed time, and exposes
  engine diagnostics and the final exit status.
- Regression tests cover all insertion templates, sibling/conditional placement and unique
  flow keys, plus immediate streamed request-start and progress against a slow local server.

### BreakTest JMX parity fixture

- Added a reviewed conversion tool for the supplied `stl_sample.jmx` archive, with
  executable-element rejection, per-flow inventory and source mapping. Generated
  plans and account/recording data remain outside the repository. See `tools/README.md`.
- Current active fixture: 506 requests, 8 transactions, 47 parallel controllers,
  22 regex extractors, 8 assertions, 7 transaction delays, and one Groovy ticket
  logger translated to JavaScript. Disabled backup remains a disabled scenario.
- Runtime think-time templates preserve variable-based millisecond delays; validation
  skips waits. JavaScript `response.select` supports the source Jsoup ticket logger
  using parsed HTML, nested CSS selection and text extraction.
- Offline playback exercises all 506 requests, including the purchased-ticket log.
  Six original font responses have status 0 and remain visible replay failures.
  This is not a claim of live authentication or purchase parity.

### Header tables, search/flags and completion

- Request headers, default headers and reusable header profiles use Name/Value tables.
  Edits preserve comments/string values and reject case-insensitive duplicate names.
- HAR conversion extracts common and repeated header sets into reusable profiles. Each
  request applies only matching groups, preserving preflight headers. Requests list groups
  in order with add/remove/up/down controls. The engine applies defaults, each group in
  order, then request headers; matching names override case-insensitively.
- Plan search supports text/regex, case sensitivity, whole-plan/flow/subtree scopes,
  multiple field areas, header/parameter name/value filters, and element-type flagging.
  Matches have review checkboxes, previous/next navigation and before/after replacement
  previews. Users can replace selected/all fields, remove rows/elements, clean empty
  controllers and undo the latest search edit. Explorer flags auto-expand ancestors and
  can be toggled or cleared. Search waits for the edited outline to be checked.
- Schema-based YAML completion suggests applicable keys, enums, methods, flow/profile
  references and header group names. Variable hints index profile values and the selected
  flow's set/extract/CSV/loop/inline-script variables. Both YAML and UI fields complete
  `${...}`; UI inputs/textareas use an accessible keyboard popup. Escaped literals and
  editing inside an existing variable are covered by regression tests.
- Scope: search operates on the open native YAML plan. Separate include files and archived
  JMeter recorded responses are not part of that document; raw YAML Find/Replace remains
  available alongside structured plan search.
- Verification: frontend regression tests plus Svelte checks/build; HAR tests compare
  effective headers request-by-request including OPTIONS; a real HTTP engine test checks
  header override order/casing. Browser checks cover header tables/group ordering, UI and
  YAML completion, replacement preview/apply/undo, flags, multi-area search and cleanup.

### Native parity follow-up

- Transaction `delay` and `pacing` use the same fixed/random/Gaussian duration model as
  native `think` steps. Ranges accept variable templates. Delay is before measured work;
  pacing waits for a minimum cycle duration after recording. Validate skips waits.
- Native regex extraction can use `source: responseHeaders`; CSS extraction supports text
  or an attribute via `group`. The STL conversion now uses native extractors and timing,
  retaining JavaScript only for scripted logic, argument preparation and ticket logging.
- All HTTP transports decode gzip, Brotli, zlib/raw deflate, Zstandard and stacked
  encodings before extraction/inspection. Unsupported/damaged data fails explicitly.
- Studio and CLI offer an execution error-policy override, retaining workload settings
  when no override is selected. Validation samples carry source paths, so double-click
  navigation distinguishes duplicate sampler names and selects the current UI/YAML node.
- The YAML search panel uses themed controls and a two-row layout. Script references can
  be edited in UI, saved back with external-change detection, or moved inline. Inline
  scripts can be saved to a new reference file. "Inline all scripts" embeds all executable
  JavaScript references without altering arbitrary request JSON data or deleting files.

### Studio import and node controls follow-up

- HAR host selection now groups registrable domains, supports expansion and whole-group/partial selection, and keeps private suffix tenants separate.
- HAR pauses are emitted as transaction `delay`, retaining the recorded inter-transaction gap and leaving the first transaction without an artificial initial wait.
- Context-menu elements are grouped into Samplers, Controllers, Timers, and Data/configuration.
- Steps support an optional sibling `enabled: false`; Studio retains their editable outline, while the CLI checker/compiler skip disabled execution and external includes/scripts. Scenarios retain their existing enabled flag.
- Generated HAR/JMX plans and new UI elements omit optional runtime defaults. Required workload settings and deliberate overrides remain explicit.
- Covered by host grouping/selection, editor enable/move, native round-trip/outline, HAR timing, and standalone CLI check/validate/run tests.
