# BreakTest Engine

A performance testing tool built for low memory and low CPU per request: a headless Rust
engine (HTTP/1.1, HTTP/2, HTTP/3), TypeScript-authored flows with native requests and checks,
results written to BreakTest DB and CSV, and a Studio editor. YAML remains available while
the TypeScript migration passes its correctness and performance gates.

The command is `bt`. BreakTest is the platform; this is its engine and Studio.

The plan and the decisions behind it are in [docs/PLAN.md](docs/PLAN.md); what comes next is in
[docs/PLAN-NEXT.md](docs/PLAN-NEXT.md).

## TypeScript authoring

A project uses `breaktest.config.ts` with profiles and tests, plus imported `flow()` modules.
See [the complete purchase example](examples/typescript) and
[the implementation status and limitations](docs/typescript/IMPLEMENTATION.md).

Migration performance gates have **not passed**. Five paired mixed-HTTPS runs measured
TypeScript at +26.9% CPU/request, +38.2% average RSS and +42.4% peak RSS against the YAML
path in the same binary. See [measured results and revision limits](benches/typescript/RESULTS.md);
cheap-request and sustained-memory measurements are still in progress.

```sh
cargo build -p bt-cli
bt check examples/typescript
bt check examples/typescript --typecheck  # requires the project's TypeScript compiler
bt studio examples/typescript           # browser Studio; assets must be built into bt
bt validate examples/typescript --test smoke
bt pack examples/typescript --output purchase.btz
```

Set the example's URL to a local test service before validation. `bt check` parses and
checks imports without executing configuration; `--typecheck` additionally runs `tsc`.
Resolved configuration is validated when running or packing. `bt init-types DIR` writes
editor declarations and a `tsconfig.json` without overwriting existing files. The engine
strips TypeScript itself; Node is not needed to execute a project.

Use `vu.parallel([() => vu.get(...), ...])` for engine-owned concurrency. `Promise.all()`
remains ordinary JavaScript composition. A synchronous `after(response, sample)` callback
can call `sample.fail("reason")` to fail the original request before its result is published.
Native-only requests need no response assignment; response data is accessed lazily. Body
reads require `response: "keep"` and explicit `response.text()` or `response.json()`.

`env(name, fallback)` sees explicit CLI configuration parameters, not ambient environment
variables. These are non-secret build inputs and are serialized. Declare runtime secrets
with `secrets: ["API_KEY"]` in the project, supply them with `--secrets runtime-secrets.json`,
and read them with `vu.secret("API_KEY")`. Config-only `secret("API_KEY")` creates a native
parameter reference for supported profile fields. Packed projects contain binding names,
not their runtime values. The maintained [shop](examples/shop/README.md) and
[uploads](examples/uploads/README.md) examples include TypeScript counterparts; historical
YAML inputs remain in place for comparison.

The status table below records the original YAML-engine work; the separate TypeScript
implementation report tracks migration acceptance and remaining gaps.

## Status

| Phase | State |
|---|---|
| 0. Scripting language | Done: JavaScript on V8. [Report](benches/script-engines/REPORT.md) |
| 1. Plan format | `bt check` and `bt schema` work; [WP5](docs/WP5-RESULTS.md) adds native template functions, conditions, CLI parameters, counters, random variables and CSV scope/order/EOF controls; WP4 adds extract sources and `which`/`required`, Java-style regexes, XPath namespaces and XPath 2 functions, and richer assertions (status classes, `not`, `size`, `duration`); `bt fmt` waits for the comment-preserving YAML editing needed by the Studio |
| 2. Engine core | [WP1](docs/WP1-RESULTS.md) adds connection limits, header casing, retention/reporting policies and scoped transport settings. [WP2](docs/WP2-RESULTS.md) adds shared transactions (`call`), native choices, loop actions, synthetic samples, lifecycle hooks and `background` branches (the fork controller). Runs: `bt run` and `bt validate` over HTTP/1.1 and HTTP/2, closed and open load models; WP3 adds staged ramp/hold schedules, flows of a test in sequence, `startAfter`, a `maxRate` limiter and run overrides. [Measurement](benches/http/README.md). HTTP/1.1 uses a lean connection: 1.5 KB per idle user over HTTP, 10 KB over HTTPS. HTTP/2 does too when a user never has two requests in flight (14 KB per idle user, CPU per request on par with HTTPS); plans with parallel steps or a connection limit keep hyper's multiplexing |
| 3. Scripting | JavaScript on V8 runs: `script` steps, `before`/`after` hooks, `if`, `while`. WP6 adds `result` for samples, response verdicts in `after` hooks, `crypto`, dates, `files`, `vu`, `cookies`, `xml`, `shared`, `stop`, browser-style globals (`atob`, `URL`, `TextEncoder`) and a script time limit (`scripts.timeout` on a profile); types in the Studio's `bt.d.ts` |
| 4. BreakTest DB writer | `bt run --db-url ...` writes requests, transactions, failed-request details and virtual users, verified by reading a run back from the real store. CSV samples can be written alongside the DB sink using `--csv`. Live aggregates stream to Studio. Not yet: generator CPU/memory metrics |
| 5. HTTP/3 | Works: `version: "3"` forces it, `auto` upgrades after a server advertises it (Alt-Svc). Uses quinn and h3 untuned: about 69 KB per user |
| 6. Studio | [WP9](docs/WP9-RESULTS.md) adds forms for WP1–WP5 settings, workload stages, nested assertions, extractors, native step menus and function hints. First version runs: outline, YAML-mode with live checks, UI-mode forms that write back to the YAML, Validate with a request inspector, Run with live results, shortcuts and a command palette. A Settings form for connections, proxy, fixed host addresses, authorization and client certificate; a light/dark/system theme switch; a HAR import wizard, collapsible outline branches, resizable panels and docked/floating results. Drag/drop reorders steps and moves them between groups; request forms use tabs and YAML folds keep step names visible. Right-click inserts supported steps and creates new test plans. Not yet: multi-file editing, installers |
| 7. Recorder | [WP8](docs/FEATURES.md#recording-curl-import-and-correlation-wp8): HAR import (`bt import-har`, and the wizard in the Studio), curl import (`bt import-curl`, Studio paste box), the recording proxy (`bt record`, HTTP/1.1 and HTTP/2, local CA, Studio Record tab with transaction markers), and correlation: 81 predefined rules applied by HAR, recording and BreakTest-archive JMX import, a review step in the wizard, custom rule files, generic candidates off by default. Not yet: WebSocket recording |

## Coding agents

`bt mcp --root /path/to/plan-folder` provides plan tools over stdio MCP. `bt guide` describes
the workflow; `bt init-agent /path/to/plan-folder` creates instructions and a Claude-compatible
MCP entry without overwriting existing configuration. Validation is bounded; trusted scripts
require `--allow-scripts` and load runs require `--allow-load`.
[Agent tools, Studio integration and current limits](docs/WP10-RESULTS.md).

## Try it

```bash
cargo run -p bt-cli -- check examples/shop
```

```bash
cargo run -p bt-engine --example shop_server
```

```bash
cargo test
```

Writing results to BreakTest DB:

```bash
bt run plan.yaml --db-url http://localhost:8099 --db-run-id RUN --db-token TOKEN
```

The platform supplies the run and its producer token. For a stand-alone run, give
`--db-admin-token` instead and `bt` creates the run itself. The test that writes to a real
store and reads it back needs the store's binary:

```bash
BREAKTEST_DB_BIN=/path/to/breaktest-db cargo test -p bt-engine --test breaktest_db
```

The Studio (needs Node and pnpm):

```bash
cd apps/studio && pnpm install && pnpm tauri dev
```

A stand-alone app: `pnpm tauri build --bundles app` (a plain `cargo build` of the Studio
loads the interface from the dev server and shows a blank window without it).

It starts the `bt` engine as a separate process for Validate and Run, so build that first
(`cargo build --release -p bt-cli`). In development, Studio uses whichever of
`target/release/bt` and `target/debug/bt` was built last (release on a tie), so rebuild
the engine after pulling; `BT_BIN` overrides both. `pnpm dev` alone serves the interface in a browser with
stand-in data, for interface work.

Studio shows the standalone engine path and PID during a run. Its **CSV results…** button
chooses a new results file for Validate or Run. **Stop** cancels active validation
requests and skips remaining steps and teardown, flushing completed results. A blocked
synchronous validation script is force-stopped by Studio after 200 ms. Load runs still
finish active iterations and flush both writers. Editing
checks use only the plan parser in Studio; execution uses the same `bt` as CLI/CI.
Set `BT_BIN=/absolute/path/to/bt` when launching Studio to choose a specific engine.

The engine coalesces direct HTTPS HTTP/2 connections across hostnames within a virtual
user when their resolved destination IP and port match and the server certificate is
valid for the additional hostname. Connection routes and requested protocol versions
must match; proxy and client-certificate connections stay separate. Hostname coverage
is checked even with `--insecure`. A `421 Misdirected Request` on a coalesced connection
retries the request once on a fresh connection for that hostname and keeps it dedicated
for the rest of that user session. The inspector shows the shared source port and marks
coalesced requests as reused.

Response time runs from the first required network operation (DNS lookup, connection
attempt, or request send on a reused connection) through the last received response
byte, as observed at the client I/O layer. Gaps between network setup phases remain
inside this interval. Request preparation, before scripts, and response decoding are
reported separately as client overhead and excluded from response-time samples and
assertions. For redirects/authentication/retries, samples sum the network exchanges;
the inspector separates earlier exchanges from the final response's phases.
The engine supplies one canonical sample duration to Studio events, CLI output, CSV,
and BreakTest DB. Live and final averages use the sample sum; percentile histograms
contain only those durations. CSV preserves microseconds; the existing DB protocol
stores whole milliseconds, and histogram percentiles have finite bucket precision.
Client overhead is separate inspector metadata and is never added by a writer.

CSV output also works without Studio:

```bash
bt validate plan.yaml --csv validation.csv
bt validate plan.yaml --csv -  # CSV-only stdout; summary and diagnostics go to stderr
bt run plan.yaml --test load --csv results.csv
# --csv can be combined with the existing --db-url / --db-run-id / --db-token options.
```

CSV includes a header and one row per request or transaction: completion timestamp
(`end_time_unix_us`), kind, name, parent transaction, success, response code, elapsed,
latency and connect time (integer microseconds), sent/received bytes and error text.
Absent values are empty; commas, quotes and newlines are escaped. Existing files are
never overwritten. A dedicated writer thread flushes every second and at completion;
its bounded queue holds at most 1024 rows of 64 KiB each. Queue saturation or disk errors
stop new iterations, mark the CSV incomplete in the summary and cause a nonzero exit.
`--events` emits JSON lines on stdout and cannot be combined with `--csv -`.
`--control` accepts a `stop` line on stdin: cancel validation immediately, or drain
active load-test iterations. CSV stdout is flushed after each row.

Importing a JMeter or BreakTest test plan (see [docs/FEATURES.md](docs/FEATURES.md) for what is
converted; the report lists what needs review):

```bash
bt import-jmx plan.jmx --out plan-folder
```

Importing a HAR recording as a plan (`--info` only lists its hosts):

```bash
bt import-har recording.har --out plan.yaml --host shop.example.com --delay as-recorded
```

The pause between transactions is written as numbers by default. With `--think-variables` it
refers to profile variables instead, so the think time of the whole script is changed in one
place, or per profile: `--delay random --min-ms 5000 --max-ms 25000 --think-variables` writes
`delay: {random: {min: "${thinkMin}", max: "${thinkMax}"}}` in every transaction and defines
`thinkMin: 5s` and `thinkMax: 25s` in the plan's profile (`fixed` uses `thinkTime`).
`--think-min-var`, `--think-max-var` and `--think-var` rename them (and imply the option). The
variables hold durations with a unit, such as `5s` or 1500ms. The option is not offered for
`as-recorded` and `none`. The Studio wizard has the same checkbox, "Use variables for think
time", and when a recording is added to a project the variables go into its default profile;
one the profile defines already keeps its value, and a manifest that cannot be edited safely is
left alone with a note saying what to add by hand.

Correlation rules turn values the server hands out (session tokens, ViewStates, CSRF tokens,
OAuth codes) into extractors and variables; `--correlations` lists them, `--no-correlate`
leaves them out. A curl command, or a recording made through the proxy, becomes a plan the
same way:

```bash
bt import-curl 'curl https://shop.example.com/api/cart -H "accept: application/json"' --out cart.yaml
bt record --port 8888 --out plan.yaml --host .shop.example.com
```

The Studio does the same with File, Hosts and Options steps (`Cmd/Ctrl+I`), and opens the
wizard directly when started with a `.har` file. Transactions come from the BreakTest HAR
recorder's markers, or else from idle gaps; requests that overlapped in the recording run in
parallel.

Plans are written in format version 3 ([what changed](docs/PLAN-FORMAT-V3.md)): tests and
profiles first, flows last. `bt run` always names the test: `bt run plan.yaml --test load`.

Connection settings live on a profile, under `http`; a flow can override them for itself
(`overrides`), and a request can override `keepAlive`, `connectTimeout` and `version`:

```yaml
profiles:
  local:
    default: true
    http:
      baseUrl: https://shop.example.com
      keepAlive: true
      sourceAddress: 10.0.0.12
      proxy: { url: http://proxy.example.com:3128, username: u, password: p, exclude: [localhost, .internal] }
      hosts: { shop.example.com: 10.0.0.5 }          # fixed address instead of DNS
      auth: [{ url: https://shop.example.com/admin, username: anna, password: secret, mechanism: digest }]
      clientCertificate: { cert: certs/client.pem, key: certs/client.key }
```

There is no browser cache: every request is sent as written, every time. Recorded headers
such as `If-None-Match`, `If-Modified-Since` and `Cache-Control` are sent as they are; the
engine adds, drops and interprets none of them. Embedded resources are not fetched.

`bt check` reads a plan and the files it includes and reports everything it can find wrong
without running it, each with file, line and column. `--format json` gives the same list to
tools; `--strict` fails on warnings too.

## Layout

```
crates/bt-plan           plan format: YAML model, loading with includes, static checks, JSON Schema
crates/bt-engine         the load engine: plan compiler, HTTP client, step executor, runner, results
crates/bt-writer-db      BreakTest DB writer (`breaktest-db-v1`)
crates/bt-writer-csv     streaming CSV request and transaction results
crates/bt-import         JMX to plan conversion (bt import-jmx)
crates/bt-cli            the `bt` command
apps/studio              the Studio: Tauri 2 shell (Rust) and Svelte 5 interface
schemas/                 generated JSON Schema for editors (`bt schema`)
examples/shop            example project: tests and profiles, flows, shared headers and a shared transaction, a CSV file and a script
benches/script-engines   scripting-language benchmark
benches/http             CPU and memory next to a raw hyper + rustls client
```

Planned crates: `bt-http` (split out of the engine with the lean buffers), `bt-script`, `bt-metrics`,
`bt-control`.

The [BenchMark Rust reference flow](examples/benchmark-rust/README.md) provides a native
97-request purchase scenario matching the supplied JMX, with automatic, HTTP/1.1, HTTP/2
and HTTP/3 entry points.

Studio’s explorer **Add…** button and right-click menu create new test plans, flows,
HTTP requests, transactions, controllers, inline JavaScript, variables, think times,
CSV data sources and includes. Choose inside/before/after to place a step; file-based
steps start with a placeholder path to edit before validation.

Validation skips think times (load runs still honour them), opens the results panel,
and streams request-start messages and one-second progress while responses are pending.
The Engine log in validation results shows diagnostics even when earlier requests ran.

### Converting the BreakTest parity fixture

The reviewed JMX conversion and offline playback tools are documented in
[tools/README.md](tools/README.md). They preserve the supplied `stl_sample.jmx`
flow and translate its known Groovy ticket logger to JavaScript. Unknown scripts
require a reviewed translation; this is not yet a general JMeter importer.

After-response JavaScript can call `response.select(cssSelector)` to get matching
HTML elements as `{text, html}` objects. Pass an element's `html` as the second
argument to select within it. Ticket logging uses nested selection to join letters
and digits while preserving leading zeroes. `log.info` is visible during Validate;
`log.warn` and `log.error` are also shown during load runs.

### Studio editing tools

Headers are editable tables. Under a request's **Headers** tab, add shared header sets
(`shared.headers`) and move them up/down to set precedence: profile → flow overrides → sets
in order → request headers. The last matching header wins, ignoring name casing. HAR import
creates reusable header sets without adding unrecorded headers to OPTIONS requests.

**Search / Replace** (`Cmd/Ctrl+Shift+F`) searches plan fields, offers regex and scope/field
filters, previews replacements, and flags matching nodes. Review checked matches before
replacing or removing rows/elements; Undo restores the latest search edit. Flags are
session-only and clear on edits. The YAML editor also has its own raw **Find / Replace**.

Type `${` in YAML or an Inspector text field for variable hints; use arrows and Enter to
accept, Escape to dismiss. YAML completion also offers schema keys, method/enum values,
and existing flow, profile and header-set names. Hints cover definitions in the open
plan; external script/include files are not indexed.

Transactions support `delay: 2s` and `pacing: 10s`, or a native range such as
`delay: {random: {min: '${ThinkTimeMin}ms', max: '${ThinkTimeMax}ms'}}`.
The same range works in a standalone `think` step. Delay precedes measured transaction
work; pacing waits until the minimum complete cycle has elapsed. Validation skips waits.

Use `extract: {state: {regex: '[?&]state=([^&]+)', source: responseHeaders}}` for header
correlation, or `extract: {state: {css: 'input[name="state"]', group: value}}` for HTML.
Responses are decoded before inspection/extraction (gzip, br, deflate, zstd, including
stacked encodings). The toolbar's **On error** selector overrides the flows' `onError` for
one execution; CLI equivalents use `--on-error continue|stop|nextIteration|stopUser|stopTest`.
Double-click a validation sample to select its source element in the current UI/YAML view.

Use **Chat** beside the editor to work with your installed, signed-in Codex or Claude
Code CLI. Follow-up messages retain the conversation. The agent can update the live
YAML through MCP and validate unsaved changes; the forms, outline and results panel
update alongside the conversation. **Undo edit** reverses the most recent agent edit.
See [agent chat setup and behavior](docs/AGENT-CHAT.md).

In **Scripts**, edit referenced JavaScript directly, **Store inline in YAML**, or
**Save as file reference…**. **Inline all scripts** embeds all JavaScript references into
one YAML document. Original script files are retained; CSV/upload files remain external.

Studio's HAR host picker groups related hosts under expandable domain rows. Each
row can select the whole group, with a partial checkbox when only some hosts are
selected. Grouping uses the public suffix list (including private suffixes), so
unrelated `co.uk` or hosted-site tenants are not combined.

New HAR imports put inter-transaction think time in the following transaction's
`delay` field. They omit every value that equals its default, such as HTTP timeouts,
parallel concurrency and a request name that equals its path. The test's required
`duration` and explicit behavior overrides remain in the YAML.

Right-click a step to enable/disable it or add an element from the Samplers,
Controllers, Timers, or Data and configuration groups. Disabled controllers skip
their entire subtree; disabled includes and script steps do not load their files.
The definition remains editable, and re-enabling removes the flag:

```yaml
- transaction:
    name: Browse
    delay: 2s
    steps:
      - request:
          path: /catalog
        enabled: false
```

`enabled` belongs beside the step kind, not inside its properties. It defaults to
true and is omitted for active steps. Syntax and field types must still be valid
for disabled nodes, but their execution-time references are not checked or run.
