# BreakTest

A performance testing tool built for low memory and low CPU per request: a headless Rust
engine (HTTP/1.1, HTTP/2, HTTP/3 and UDP) that runs TypeScript projects with native requests, checks and
extraction, results written to BreakTest DB and CSV, a Studio editor and a chat agent that
works on a project beside you.

The command is `bt`. BreakTest is the platform; this is its engine and Studio.

A test is a **TypeScript project**: a folder with `breaktest.config.ts`. That is the only
format. The engine strips the TypeScript itself, so Node is not
needed to run a project (only for the optional `--typecheck`).

BreakTest is open source under the [Apache License 2.0](LICENSE). You can use, modify,
and distribute it for personal and commercial purposes under that license.

Visit [breaktest.io](https://breaktest.io) for BreakTest. Read the full license in
Studio under **Help → Apache License 2.0** or run `bt license`.

Need help writing scripts, running load tests at scale or finding bottlenecks?
[Breaking IT](https://www.breakingit.nl) offers professional performance testing services.
[Contact the team](https://www.breakingit.nl/contact) or email [info@breakingit.nl](mailto:info@breakingit.nl).

## Upgrading existing workloads

Closed-model workloads now start a fresh virtual user on each iteration by default.
This resets cookies, connections and the per-user iteration counter and can change benchmark timings.
Set `newUserEachIteration: false` on the flow or workload to preserve returning-user behavior.

Managed headless `bt run` sessions now use less memory by default. Garbage collection can
change CPU use and page timings. To compare against earlier results, pass
`--browser-low-memory=false` or set `BT_BROWSER_LOW_MEMORY=0`.

## Install

Install the CLI on macOS or Linux with [Homebrew](https://github.com/Breaking-IT/homebrew-tap):

```sh
brew install breaking-it/tap/breaktest
bt --version
```

For Studio on macOS, use `brew install --cask breaking-it/tap/breaktest-studio`
instead. It includes the CLI. See [Homebrew installation and upgrades](docs/INSTALL.md#homebrew).

Installers for macOS (`.pkg`), Windows (setup `.exe`) and Linux (`.deb`, `.rpm`, Arch) put
Studio and `bt` on the machine together, with the Node and Playwright that browser flows run
on; Chromium is downloaded when browser support is chosen. See [Installing](docs/INSTALL.md)
(unsigned for now; Windows is untested until the release workflow has run).

## Quick start

```sh
cargo build --release -p bt-cli          # target/release/bt
bt init my-test                          # a starter project in my-test/, ready for the editor
bt check my-test
```

`bt init` writes the same starter as Studio's New Project; without a folder it uses the current
one, named after it, and asks first when that folder already holds files. A fuller
`my-test/breaktest.config.ts`:

```ts
import { defineProject, env } from "breaktest";
import browse from "./flows/browse";

export default defineProject({
  name: "Shop",
  profiles: {
    local: {
      default: true,
      http: { baseUrl: env("BASE_URL", "http://localhost:3000") },
      headers: { "User-Agent": "BreakTest" },
    },
  },
  tests: {
    smoke: { duration: "1m", flows: [{ flow: browse, loops: 1 }] },
    load: {
      duration: "10m",
      flows: [{ flow: browse, stages: [{ users: 50, ramp: "1m", hold: "8m" }], pacing: "5s" }],
    },
  },
});
```

`my-test/flows/browse.ts`:

```ts
import { flow } from "breaktest";

export default flow({ name: "Browse" }, async (vu) => {
  await vu.transaction("Home", async () => {
    await vu.get("/", { check: { status: 200 } });
  });
  await vu.sleep({ random: { min: "1s", max: "3s" } });
  const list = await vu.get("/api/products", {
    extract: { first: { jsonpath: "$[0].id" } },
    check: [{ status: 200 }, { maxDuration: "2s" }],
  });
  await vu.get(`/api/products/${list.extracted.first}`);
});
```

```sh
cd my-test
bt check
bt list                                    # flow IDs, display names and tests
bt validate                                # every flow once
bt validate --flow Browse
bt validate --test smoke                   # the flows of one test
bt run --test load                         # the load test
```

The [TypeScript guide](docs/TYPESCRIPT.md) explains the whole API. The reference is the
[execution contract](docs/typescript/EXECUTION-CONTRACT.md) and the declarations in
[`packages/breaktest/index.d.ts`](packages/breaktest/index.d.ts). Maintained examples:
[typescript](examples/typescript) (a purchase flow), [shop](examples/shop/README.md),
[uploads](examples/uploads/README.md), [browser](examples/browser/README.md) (a flow that drives
a real browser) and the
[Synthetic HTTP benchmark](examples/benchmark-rust/README.md) (97 requests).

A flow can also drive a real browser: `await vu.page()` returns the user's own Playwright page,
transactions time its steps, and every request the browser sends is a request sample in its
transaction. After `bt browser install` (the installers ship the Node it needs; a `bt` built
from source uses Node from `PATH`), bt starts and stops the browsers itself; `--browser-endpoint ws://…` uses browser servers elsewhere instead (see
[Browser flows](docs/TYPESCRIPT.md#browser-flows), and [Browser servers](docs/BROWSER-SERVERS.md)
for load generators and containers). Protocol flows, the `vu.get` kind, stay
browserless.

## Commands

| Command | What it does |
|---|---|
| `bt init [folder]` | Creates a starter project, as Studio's New Project: `breaktest.config.ts`, the example flow `flows/main.ts` and editor declarations. The folder (default: the current one) is made when missing; one that already holds files is used after you confirm (`--yes` skips the question, and is needed without a terminal); one that holds a project is refused. Named after the folder unless `--name` |
| `bt check [project]` | Static check without running: syntax, imports, references, files, values. `--format json` for tools, `--strict` fails on warnings, `--typecheck` also runs the project's `tsc --noEmit` |
| `bt list [project]` | Lists flow IDs, display names, tests, durations and the flows each test uses. Filter with `bt list flows [project]` or `bt list tests [project]`. Supports `--format json`, `--param` and `--param-file` |
| `bt validate [project]` | Runs every flow once (with `--flow <name-or-id>`, one flow, or with `--test <name>`, the flows of that test) and shows each request. `vu.sleep` pauses and `vu.retry` waits are skipped unless `--think-time`; pacing applies only to load runs |
| `bt load-generator` | Starts a [load generator for Studio or distributed `bt run`](docs/LOAD-GENERATORS.md). Use `--connect` for outbound-only connections. |
| `bt run [project] --test <name>` | Runs the test and prints the results. Use `--report FILE` for HTML, JSON or Markdown, `--github-summary` for GitHub Actions and `--export-result FILE.btresult` for Studio. Overrides: `--users`, `--ramp-up`, `--duration`, `--rate`, `--workload`, `--profile`, `--on-error`, `--workers` |
| `bt browser install` | Installs the browser of browser flows into `~/.bt/browser` (`--system`: the machine-wide folder, for all users): Chromium through Playwright's installer, and the pinned `playwright-core` (checksum verified) unless the installation ships it. Node is `BT_NODE`, else the one shipped beside `bt`, else `node` on `PATH`. `--headless-only` skips full Chromium. `bt browser status` shows the install and starts a browser once; `bt browser serve` runs browser servers for `--browser-endpoint` on another machine (`--host`, `--port`, `--count`, `--headed`). Delete the folder to remove it |
| `bt results [project]` | Lists the project's saved runs. `bt results show <run-id>` shows one run and its final statistics (`--from`/`--to` seconds for a time window), `export <run-id> <file.btresult>` and `import <file.btresult>` move a run between machines, `report <run-id> -o report.html` renders an offline report, `dashboard <run-id>` prints its dashboard as JSON. `--results-dir` reads another results directory |
| `bt import-har <file.har>` | Creates a TypeScript project (`breaktest.config.ts` and the flow `flows/<id>.ts`) from a browser or recorder HAR file. `--info` lists its hosts; `--into <project>` adds it as a new flow of an existing project |
| `bt import-curl '<curl …>'` | Creates a project from curl commands ("Copy as cURL"), laid out as a HAR import; `--into <project>` adds them as a new flow |
| `bt import-jmx <plan.jmx>` | Creates a project from a JMeter or BreakTest test plan; the report lists what needs review |
| `bt import-gatling <folder>` | Reads Scala, Java and Kotlin sources offline. Use `--dry-run --report` to preview the conversion. See the [BenchMart example](examples/gatling-benchmart/README.md) |
| `bt import-neoload <project>` | Creates a project from a NeoLoad project (its `.nlp`, its folder or a ZIP): each User Path becomes a flow. `--list` shows the User Paths, `--user-path <uid>` picks them, `--project-name` picks one project of a ZIP that holds several; the report lists what needs review |
| `bt import-k6 <script.js>` | Converts a bounded subset of k6, and k6 browser scripts into browser flows; unsupported semantics are diagnosed (TODOs in the output for browser scripts), not guessed |
| `bt import-playwright <spec or folder>` | Converts Playwright tests (a spec, a folder, or its `playwright.config.ts`) into browser flows: steps become transactions, `expect` stays (bt has Playwright's `expect`), the configuration's projects become profiles and tests; what is not converted is a TODO in the output and the report |
| `bt import-openapi <api.json or URL>` | Creates a project from an OpenAPI 3 or Swagger 2 JSON document (a file, or the URL it is served at), or adds to one with `--into <project>`: each operation becomes a request function with sample values, in a module per tag |
| `bt record` | Records through a local proxy (HTTP/1.1 and HTTP/2, local certificate authority) into a new project (`--out`) or an open one (`--into`); type a name and Enter to start a transaction |
| `bt pack [project]` | Packs a project and every file it reads into one `.btz` archive that `check`, `validate` and `run` open directly. `--include <glob>` adds project files (`recorded/*`), `--param-file file.json` evaluates the configuration with those values, `--include-secrets` allows key and certificate files, `--no-data` leaves the CSV data files out (a run reads them from beside the archive) |
| `bt unpack <file.btz>` | Unpacks a packed project into a project folder to edit: a new folder named after the archive, next to it, or `--output <folder>`. Only the project's own files come out (not the source maps and `breaktest.project.json` that `bt pack` adds); every file is checked against the archive's checksums first, and a path out of the folder or a link is refused. A folder that holds files is written into only with `--replace`. Data files the archive left out are copied from beside it when they are there, otherwise listed to copy by hand |
| `bt init-types [project]` | Writes editor declarations and `tsconfig.json` without overwriting files |
| `bt mcp`, `bt guide`, `bt init-agent` | The agent server over MCP stdio, the agent guide, and the agent files for a project (see Coding agents) |
| `bt schema` | JSON Schema of the data a project's configuration resolves to |

`<project>` is the folder, its `breaktest.config.ts`, or a `.btz` archive; where it is
optional (`[project]`) it defaults to the current folder.

Common options of `validate` and `run`: `--param NAME=VALUE` and `--param-file file.json`
(read by `env()` in the configuration; `check` takes them too), `--secret NAME=VALUE` and
`--secret-file file.json` (read by `vu.secret()`), `--verify-tls` (check server certificates,
browser flows too; see below),
`--headed` (browser flows show their window, with full Chromium), `--viewport WxH` (the page
size of every browser flow of the run, over its settings), `--users-per-browser N`
(users sharing one browser bt starts, default 50), `--browser-low-memory=false` (turn off
[headless memory savings](docs/TYPESCRIPT.md#resource-use) to compare page timings),
`--browser-endpoint ws://…` (Playwright
browser servers elsewhere instead, which bt does not start; repeat it or give a comma list, or
set `BT_BROWSER_ENDPOINT`),
`--csv`, `--events`, `--control`, `--db-url`.

`--format json` (before or after the command) prints JSON instead of text for programs:
`check` its diagnostics, `validate` and `run` JSON lines (as `--events`), `results` and
`results show` the runs and statistics, the importers and `pack` what they wrote. `schema`,
`results dashboard`, `import-har --info` and `--correlations` print JSON either way. Errors
and progress always go to standard error.

## Studio

In the project outline, select a request and press **Cmd+D** (Windows/Linux **Ctrl+D**)
to duplicate it. **Cmd+T** (**Ctrl+T**) toggles a request, transaction or flow.
The context menu also offers **Disable** and **Enable**. Studio keeps the source
and blocks edits that would leave later statements using a missing variable.

Studio edits a project: an outline of tests, flows, transactions and requests; the TypeScript
source with live checks; forms for the parts that have them (profiles, tests, requests,
headers, extractors, checks, delays, browser settings and a flow's browser overrides); Validate with a request inspector and Run with live
results; comparison of a validation run with the recording a request came from; import of HAR,
curl and JMX; the recording proxy with transaction markers; and the **Chat** with a
coding agent.

```bash
cd apps/studio && pnpm install && pnpm tauri dev    # the desktop app (needs Node and pnpm)
```

After a Gatling, JMeter, NeoLoad or k6 import with outstanding findings, choose
**Ask Chat to finish import** in the report or notes. Studio drafts a message with the source
path, generated project files, imported tests and outstanding work. Review it before sending.
The draft asks the agent to compare the migration with the original and check it offline.

A stand-alone app: `pnpm tauri build --bundles app` (a plain `cargo build` of the Studio
loads the interface from the dev server and shows a blank window without it). Studio has no
JavaScript engine of its own: it starts `bt` as a separate process for Validate and Run, and
keeps one `bt` running that evaluates the configuration for its live checks, so build that
first (`cargo build --release -p bt-cli`). In development it uses whichever of `target/release/bt`
and `target/debug/bt` was built last (release on a tie); `BT_BIN=/absolute/path/to/bt` chooses
one. `pnpm dev` alone serves the interface in a browser with stand-in data, for interface
work; it does not launch local chat CLIs.

Open **Engine log** in the validation window or Run view to follow engine messages and
`logs.info`, `logs.warn`, and `logs.error` output. The Info, Warning, and Error filters switch independently. Each view retains
the latest 500 lines for its run. Load results also show **Dropped arrivals**, the number of
scheduled iterations skipped because the test or open flow entry reached its `maxUsers` limit. JSON ticks and the
final summary report this cumulative count as `droppedArrivals`.

The validation window validates the flow you are on when it opens or comes to the front: the
flow selected in the explorer (or the flow of a selected transaction or request), or in the code
editor the flow the cursor is in. A target you pick in its dropdown stays until you go to another
flow; with a test, a profile or nothing selected the target stays as it was.

Find (⌘F) in the validation window searches its requests and responses: names, addresses,
headers and whole bodies (case-insensitive unless **Aa** is on). It lists each result that
matches with its number of hits and the text around the first; Enter, Shift+Enter and F3 step
through them and open the request with its hits marked. A body is shown whole however large:
only the lines in view are drawn, a long line is cut to the width of the view, **Copy all**
copies it, and Find inside the body searches all of it. Pretty print and JSON View are made
in the background while the body as received stays on screen.

In the validation window, a browser flow's transactions show a **Screenshot** tab with the page as
each ended (click it for full size; a failed one shows its error and URL), their requests show
their resource type on the waterfall, which marks DOMContentLoaded and load (only requests that
went over the network are shown: a cache hit is no request, a `304` revalidation is one), and
**All types** shows the requests of one type. **Show browser** opens the browser's window
(`--headed`; off by default), the page size picker beside it runs the browser flows of that
validation at another viewport (`--viewport`; **Page size as configured** by default) and **Pause** (F8) holds a running validation at its next step so
you can act in that window, until **Resume**. Studio passes the `node` of your login shell to
`bt` as `BT_NODE` unless you set one, so a Studio opened from Finder finds it.

Studio shows the engine's path and PID during a run. **Stop** cancels active validation requests and skips the remaining
steps, flushing completed results; load runs finish active iterations and flush the database writer.
A load run follows each flow's `onError`; `bt run --on-error continue|stop|stopUser|stopTest`
overrides it for one run. A validation has its own choice in the validation panel. Studio parses TypeScript without executing it;
evaluating the configuration and execution use the same `bt` as the command line and CI. Source it cannot show as a form stays
in the editor, untouched.

## Coding agents

The desktop **Chat** panel supports Codex, Claude Code, Pi, OpenCode, Cursor CLI,
Antigravity CLI and GitHub Copilot CLI. Choose an installed, signed-in agent
to read and edit project files and check and validate the project with BreakTest. The panel opens beside
the Run and Results tabs too, where the agent reads the run, the saved result or the comparison shown. See [agent chat setup and behavior](docs/AGENT-CHAT.md).

Outside Studio, `bt mcp --root /path/to/project` serves the same tools over stdio MCP,
`bt guide` prints the guide (layout, API how-to, repair recipe, declarations), and
`bt init-agent /path/to/project` creates the instruction files and a Claude-compatible MCP
entry without overwriting existing ones. Validation is bounded; load runs need `--allow-load`.

## Recording and importing

`bt import-har recording.har --out shop --host shop.example.com` writes the project folder `shop/`:
`breaktest.config.ts` with the recording's profile, importing the flow `flows/recording.ts`.
Every import of a recording (HAR, curl, `bt record`, Studio) has this layout, and `--into <project>`
adds the flow to an existing project the same way: imported in its configuration, no test. A
flow needs no test to be checked and validated; add it to a test to run it under load. Every
request gets an `id` and its recording is kept in `recorded/<id>.json` for comparison
([the store](docs/RECORDED-STORE.md)). Pauses between transactions follow the recording
(`--delay as-recorded`) or are fixed, random or gaussian; with `--think-variables` they refer
to profile variables (`thinkMin`, `thinkMax`, `thinkTime`) so the think time of the whole
script is changed in one place or per profile. The Studio wizard has the same checkbox.

Correlation rules turn values the server hands out (session tokens, ViewStates, CSRF tokens,
OAuth codes) into extractors and variables: `--correlations` lists them, `--no-correlate`
leaves them out, `--correlate-generic` adds the generic candidates, `--rules` reads custom
rule files. A curl command, or a recording made through the proxy, becomes a project the same
way:

```bash
bt import-curl 'curl https://shop.example.com/api/cart -H "accept: application/json"' --out cart
bt record --port 8888 --out shop --host .shop.example.com
```

The proxy reuses a valid recorder CA and its matching signing key from the configured folder. In desktop Studio, select **Proxy Record** and choose
**Open certificate folder**. Import the recording’s `.cer` file into the browser or system certificate settings and approve it for websites. Studio settings let you choose the certificate folder and lifetime
(defaults are `~/.bt/recorder-ca` and 365 days). Desktop Studio saves those preferences in `~/.bt/recorder-settings.json`
(macOS and Linux) or `%USERPROFILE%\.bt\recorder-settings.json` (Windows). The CLI equivalents are `--ca-dir` and
`--ca-days`. New signing keys are kept in the folder’s hidden `.breaktest-private` directory. Share only the public `.cer` file. A client already using the proxy can
download the same file from `http://bt.recorder/ca.cer`.
The proxy does not check the recorded servers' certificates (self-signed and private-CA test
servers record as they are); `bt record --verify-tls` checks them.

HAR transactions come from the BreakTest HAR recorder's markers, or else from idle gaps;
requests that overlapped in the recording run in `vu.parallel`.

For an unpacked TypeScript project, run `bt check . --migration-strict` after import.
It fails on remaining `TODO(bt import)` and `REVIEW(bt import)` comments, unsupported
report items and untranslated scripts. After fixing an item, remove its marker and
set `"resolved": true` on its entry in `import-report.json`. Merged imports keep reports
under `imports/<namespace>/`. Add `--strict` to fail on review warnings too.

### Limit iterations across users

Use `{ flow: checkout, stages: [{ users: 10 }], maxIterations: 101 }` to share
101 iterations across ten users. `loops` still limits each user individually.
Studio exposes **Max iterations** beside **Max users**. Multi-user k6 iteration
imports use the shared limit. See [Workloads](docs/TYPESCRIPT.md#profiles-variables-tests).

## Thresholds and CI

Set per-test `thresholds` in TypeScript or in Studio’s test editor. For example,
`{ scope: "request", metric: "errorPct", lt: 1 }` requires
fewer than 1% failed requests. Add
`{ scope: "test", metric: "droppedArrivals", lte: 0 }` to fail when the generator
cannot start every scheduled arrival. Studio can suggest a limit from a recent run of
the same test. At the end of `bt run`, the summary shows each threshold and the
command exits with code 1 if any failed. See [End-of-run thresholds](docs/TYPESCRIPT.md#end-of-run-thresholds).

### Reports and GitHub Actions

Use the same `bt` binary in your runner image for HTTP and Playwright tests. In a job
with the project checked out and `bt` on PATH, these steps append a summary to the
workflow and keep both reports even when a threshold fails. The Markdown
summary includes the saved run description, so keep secrets out of `--description`.

```yaml
- name: Run checkout test
  run: |
    bt run ./performance --test checkout \
      --report artifacts/checkout.html \
      --report artifacts/checkout.json \
      --github-summary

- name: Upload reports
  if: always()
  uses: actions/upload-artifact@043fb46d1a93c77aae656e7c1c64a875d1fc6a0a # v7.0.1
  with:
    name: checkout-reports
    path: artifacts/
```

Add `--export-result artifacts/checkout.btresult` if the artifact should also contain
the full saved run for Studio, including retained samples and potentially sensitive
diagnostics. See [report formats and CI behavior](docs/REPORTS.md).

### BreakTest Cloud

Run a native scenario from Cloud on your own runner with
`bt run cloud://webshop/checkout@12`. Add `--cloud` to stream results while
keeping local reports. [Cloud setup and CI examples](docs/CLOUD.md) cover
permissions, published scenario versions and the default capture of failed
request and response bodies and screenshots.

## Monitor systems during a run

In Studio, use **Run → Set up monitoring → Add machine** to set up Spring Boot applications or Linux hosts over SSH. Check the machines to include in a test. Import PerfMon logs from the Monitoring tab of a saved result.
Open **Monitoring** during the run, in a saved result or while comparing two runs.
See [System monitoring](docs/MONITORING.md) for project settings, pass/fail limits on server metrics, CI credentials, remote collection and portable results.
Reports and `bt results show` include the main server metrics.

## Results

The Studio dashboard warns about dropped arrivals, interrupted requests, script errors,
incomplete runs and generators reaching 90% of available CPU. Expand the test summary
to check the workload, controller and connection settings before comparing runs.

```bash
bt validate my-test --csv validation.csv
bt validate my-test --csv -                # CSV-only stdout; summary and diagnostics go to stderr
bt run my-test --test load --csv results.csv
# The launcher supplies BT_DB_TOKEN in the child process environment.
BT_DB_URL=http://localhost:8099 BT_DB_RUN_ID=RUN bt run my-test --test load --csv managed-results.csv
```

On Windows, macOS, and Linux, a standalone load run uses the embedded Enterprise storage engine.
Each load run gets a unique directory under the project's `results/`. Studio validation shows individual requests. CSV output is available from the CLI. To override the destination or run without local storage:

```bash
bt run my-test --test load --results-dir /tmp/load-results --run-name "Checkout baseline" --description "Warm cache"
bt results --results-dir /tmp/load-results          # the saved runs, the latest first
bt results show RUN_ID my-test                       # one run and its final statistics
bt results show RUN_ID my-test --from 60 --to 300    # statistics of that time window
bt results export RUN_ID baseline.btresult my-test   # one portable file
bt results import baseline.btresult --results-dir /tmp/other-results
bt results report RUN_ID my-test -o report.html     # standalone interactive report
bt results report baseline.btresult -o summary.md    # directly from a single-run archive
bt results dashboard RUN_ID my-test                  # the dashboard's time series, as JSON
bt run my-test --test load --no-db
```

In Studio, **Design** opens the script editor. **Run** lets you choose a test, edit its run
name and description, and start recording to BreakTest DB with live metrics. Return
to Run during execution to view the active test. Open a metric row to load earlier raw samples from the database and stream new ones. Studio keeps the latest 250,000 points for the selected live series and coarsens older chart
intervals. Open a stored run in **Results** to see the same dashboard with its saved time series, final statistics, and captured errors. Selecting a metric or zooming the table queries the sealed database for that series or time range.

The network chart shows request bytes sent and received in KiB/s. The process charts show memory in MiB (resident memory for bt and Studio) and CPU usage for the load generator and, for Studio runs, BreakTest Studio; for a browser flow, also for the browsers bt started (all their processes, with the memory measure the platform offers: PSS on Linux, physical footprint on macOS, summed resident memory elsewhere). A browser behind `--browser-endpoint` is not measured, and the charts say so. One fully occupied logical core is 100% CPU. The stacked error chart counts failed samples by type in each interval. Drag across a chart and select **Zoom All** to see the latest 20 recorded errors within that period.

In **Results → Edit**, in-place trimming keeps the run ID and recalculates statistics for the selected interval. Clearing raw samples or error details preserves aggregate charts and finalized statistics. Studio uses an atomic directory exchange where supported. On other volumes it journals the replacement and restores the previous run if publication is interrupted.

With a saved run open in **Results**, choose **Export → HTML report…** for the same
self-contained report the CLI generates. The export covers the whole saved run,
independent of the current zoom and filters. JSON and Markdown are available too.

To share a full run, choose **Export → BreakTest result…**
(or `bt results export`).
The single compressed `.btresult` file includes the saved dashboard, run metadata, and sealed database with its retained samples and errors. On another machine, choose **Import test result…** on Studio’s welcome screen (or run
`bt results import`). The run then appears under **Saved results**, even without the original test script or project. To keep it in an open project instead, use **Results → Import result…**.

**File › Save** (⌘S) saves the file in the editor, **Save All** (⌥⌘S) every changed file.
**File › Save As…** (⇧⌘S) saves the whole project as a new folder and continues there. You
give the folder its name and choose where it goes (it proposes `<project>-copy` beside the
project). Every file in the project folder goes along, with the unsaved changes in place of
the files they belong to, and the saved runs (`results/`) when **Include results** is ticked,
as it is by default. The folder the project was in is only read, so it stays as it was on
disk, unsaved changes not included. A folder that holds files is never written into: another
name or location is asked for. The copy is written beside its place and moved
there when it is complete, so a copy that fails leaves nothing and Studio stays in the open
project. Not copied, since they are made again where needed: Studio's own `.bt/` folder (chat
history included), `node_modules/` (the editor support is set up again), cache folders (those
with a `CACHEDIR.TAG`), the results store's locks, and a run the engine is still writing. For
a plan in one file, Save As saves that file under another name.

To share a project, choose **File › Export pack…**: one `.btz` archive (`bt pack`) that `bt check`,
`validate` and `run` open as it is, with or without its data files. Tick **Include results** to
pack the saved runs too: unpacking the archive then gives the project with its results. They
are left out by default, as a run loads the whole archive, and an archive holds at most 2 GiB;
**Save As** copies a project with results of any size. **File › Open…** opens a
`.btz` too (so does dropping one on the window, or passing it on the command line): Studio
unpacks it into a project folder, by default a new folder named after the archive next to it,
and opens that (`bt unpack` does the same). A folder that holds files is used only when you
tick that the pack may replace its files of the same name. To add a pack to the open project
instead, choose **Import → Packed project (.btz)**: its flow modules go into
`flows/<pack name>/`, its data files keep their paths, and its imports, tests and profiles are
added to `breaktest.config.ts`. A test or profile name the project already has is added under
another name (`shop-smoke`), a pack's profile is never the project's default, and a data file
the project already has with other contents stops the import before anything is written.
After either, Studio lists the data files a pack was exported without, to copy into the project.

To run part of a project on its own, choose **File › Export Single File…**: it asks which flows to
export, which one profile to embed (the project's default is proposed) and which of the tests
that run those flows to embed. The result is one `.ts` plan that holds the chosen flows with the
code they use from other files, that one profile and the chosen tests; it runs as it is with
`bt run`. The project stays as it is: the file is proposed beside the project's folder, since inside
it the project's check would report a flow module that nothing imports. A test loses the entries of
flows that are not chosen, and a test or flow that named another profile runs with the file's one.
Data files are not part of the file: Studio lists them, and they must be in the folder the file is
saved in, at those relative paths.

`results/index.json` holds the overview across runs. Each run's `run.json` holds its
metadata alongside the portable Enterprise bundle in `data/`. A graceful stop drains
the writers and seals completed samples. After an abrupt termination, Results marks the run as interrupted and allows deletion once the writer lock is free.
Zooming a historical chart in Auto mode targets about 500 intervals. At five seconds or less, latency charts use observed timestamps and rate charts use 100 ms buckets. After clearing raw requests, the table uses overlapping one-second aggregates and leaves request percentiles blank.

Reported per-series P50, P95 and P99 use successful timings at the database’s whole-millisecond resolution. Millisecond mode rounds elapsed times to the nearest millisecond. Microsecond mode truncates them to whole milliseconds for these percentiles. The CLI and Studio interpolate between adjacent samples at rank `p × (n − 1)` (zero-based). A series with only failures has no reported percentiles. Percentile thresholds and baseline suggestions use the same successful timings and interpolation. A percentile threshold fails if no samples succeeded. Pair it with an error limit to catch partial failures.
Newly calculated overall percentiles pool successful timings across sampler series or across transaction series and use the same interpolation. They are unavailable for aggregate-only imports without a latency distribution. Existing saved runs retain the overall percentiles recorded by the version that finalized them.
The catalog records peak VUs, counts, errors and peak
passed requests and transactions per rolling minute.

To move a run to Enterprise, pass `results/RUN_ID/data` to Enterprise's
`breaktest-db/tools/publish_run.py` with the destination store root. Enterprise manages
its own test registration and display metadata. To bring a sealed Enterprise run into RS,
publish it under its original storage ID into the project's `results/` and open Results
or run `bt results my-test`. A bundle without RS metadata uses its storage ID as its name.

Studio and the CLI embed [BreakTest DB](https://github.com/Breaking-IT/breaktest-db)
through `bt-local-db`. The [manifest](crates/bt-local-db/Cargo.toml) pins
[0.4.0](https://crates.io/crates/breaktest-db/0.4.0) with server features disabled for local runs.
The [writer](crates/bt-writer-db/Cargo.toml) and the store share the same
[`bt-ingest` codec](https://crates.io/crates/bt-ingest/0.1.0) for typed batches.
Cargo fetches the source during the first build. Running a local test or opening
a saved result works offline without a separate DB service.

The CLI compiles its [run profile](crates/bt-writer-db/src/run-profile.json) into the
binary. Both embedded runs and runs the CLI creates on a server submit the same
ordered tables and storage settings to `/profiles/create` once at startup. The
existing binary batches carry the samples. A legacy server's `404 route` response
allows the original profile to use `/runs/create`. Profile validation failures
stop provisioning. Enterprise provisions managed runs with its own profile.

To update the database, set `version` in the manifest to the BreakTest DB release
used by Enterprise and check the writer's `bt-ingest` pin against that release.
Run `cargo update -p breaktest-db`, verify that `cargo tree -i bt-ingest` shows
one shared version, and commit `Cargo.lock`.
Test archive import and rollback with the previous CLI. On Linux or macOS,
verify remote delivery with a temporary server built from the same release.
The `--server` check uses Git to fetch the matching test fixtures from GitHub.

```sh
cargo test --locked -p bt-results -p bt-writer-db
cargo build --locked --release -p bt-cli --bin bt
python3 tools/check_result_compatibility.py target/release/bt --previous /path/to/previous/bt
python3 tools/check_result_compatibility.py target/release/bt --server --server-path-file target/db-server
BREAKTEST_DB_BIN="$(cat target/db-server)" cargo test --locked -p bt-engine --test breaktest_db
```

For a managed run, the launcher sets `BT_DB_URL`, `BT_DB_RUN_ID`, and `BT_DB_TOKEN`.
Use the producer token assigned to this generator, or its comma-separated list of up to four
distinct lane tokens. Pass credentials in the process environment to keep them out of command
lines and test plans. The corresponding flags are `--db-url`, `--db-run-id`, and `--db-token`.
Optional settings are `BT_DB_LOCATION` (default `Local`), `BT_DB_NODE_NAME` (default hostname),
and `BT_DB_RESPONSE_BODIES` (`true` or `false`), which overrides the test's
`saveFailedResponseBodies` setting. By default the first 64 KiB of a failed response is stored as text.
A failed request's row holds its request line, headers and body (first 64 KiB, text only); they are
put together only when a request fails. With response bodies on, each response keeps at most its
first 64 KiB on the wire, undecoded, until the request passes or fails.
Set `BT_DB_ERROR_DETAILS=false` to omit the diagnostic rows and keep the failure counts. For a standalone run against a remote
service, set `BT_DB_URL` and `BREAKTEST_DB_ADMIN_TOKEN` and `bt` creates a run and prints its ID.

The embedded writer passes typed batches directly to the store. Over HTTP, the writer
uses native binary batches when all lanes advertise support. Older servers continue to
receive zstd-compressed PostgreSQL COPY batches. Native HTTP compression defaults to
Zstandard. Set `BT_DB_NATIVE_COMPRESSION=off` to request uncompressed batches when supported.

By default, `BT_DB_WRITER_LANES=auto` adjusts parallelism to available CPUs, queued data
and server pressure. Set it to 1, 2, 3 or 4 for a fixed limit. A managed run can only
use the lane tokens assigned to its generator.

The writer uses the `breaktest-db-v1` run profile.
It writes requests, transactions, error details, and VU counts. On Linux and macOS it also
writes process CPU time and peak resident memory to `runtime_metrics`. Each lane registers,
acknowledges its numbered batches, advances a watermark, and acknowledges a final barrier.
Undelivered results queue in memory (1 GiB by default; `--db-queue-mb` or `BT_DB_QUEUE_MB` sets it in MiB). A full writer queue or failed delivery makes the command exit unsuccessfully. Shutdown progress
is reported on stderr for remote stores using the Enterprise generator’s `BREAKTEST_DB_SHUTDOWN` format. Set `BT_DEBUG_DB_SHUTDOWN=1` to include those diagnostics for local runs.

With no thresholds configured and BreakTest DB as the only metrics destination (no `--events` or `--csv`), the CLI
reports run totals and the writer status. Per-request and per-transaction statistics and
percentiles are available in the database.

CSV has a header and one row per request or transaction. Load tests default to whole
milliseconds for completion timestamps (`end_time_unix_ms`), elapsed time (`elapsed_ms`),
latency (`latency_ms`), and connection time (`connect_ms`). Each row also includes kind, name,
parent transaction, success, response code, bytes sent and received, and any error.
Set `metricsPrecision: "microseconds"` in the test's TypeScript configuration to use
microseconds for aggregation and CSV timing columns. Validation CSV retains microsecond
timestamps and durations. BreakTest DB honors the sample timestamp precision and stores
durations in milliseconds in either mode. Absent values are
empty; commas, quotes and newlines are escaped. Existing files are never overwritten. A
dedicated writer thread flushes every second and at completion; its bounded queue holds at
most 1024 rows of 64 KiB each. Queue saturation or disk errors stop new iterations, mark the
CSV incomplete in the summary and cause a nonzero exit. `--events` prints JSON lines instead of
text and cannot be combined with `--csv -`. `--control` accepts a `stop` line on stdin:
cancel validation immediately, or drain active load-test iterations. Studio’s **Pause** and **Resume** buttons and the
`pause` and `resume` control lines hold and restart the workload clock. Open workloads stop
admitting arrivals. Closed workloads hold their ramp. Active users continue their work,
including paced iterations. Resuming continues from the same point in the schedule.
Validation holds at the next step (see [Pausing a validation](docs/TYPESCRIPT.md#pausing-a-validation)).

To control a running `bt run` from another terminal on the same machine, use its live control ID.
Discovery works for ordinary runs, including `--no-db` and runs started by Studio.

```sh
bt control list
bt control pause <id>
bt control status <id>
bt control resume <id>
bt control stop <id>
bt control follow <id>
```

`bt control follow` prints a run's events as JSON lines until the run ends: first one
`attached` line with the run so far, then the events that `bt run --events` prints. It takes the
control ID or the ID of the run's stored result, accepts the same lines on standard input as
`bt run --control`, and exits with the run's exit code. A run goes on when the program that
started it ends. Opening such a run in Studio's **Results** follows it on the live dashboard,
with **Pause** and **Stop**. This also works for a run started with `bt run`.

For a controller on the runner host, `bt control list --format json` returns an array of
objects with `id`, `pid`, `project`, `test`, `run` (the ID of its stored result) and `state`
(`running`, `paused` or `stopping`).
Each action accepts that ID and returns the updated object with `--format json`. The ID
identifies one process lifetime. Each runner listens on an authenticated loopback connection
and publishes its credentials in the user's `~/.bt/runs` directory. Set `BT_RUN_CONTROL_DIR`
to the same private absolute directory in the runner and controller to isolate a group of runs.

Response time runs from the first required network operation (DNS lookup, connection attempt,
or request send on a reused connection) through the last received response byte, as observed
at the client I/O layer. Request preparation, `after` code and response decoding are reported
separately as client overhead and excluded from response-time samples and checks. For
redirects, authentication and retries, samples sum the network exchanges; the inspector
separates earlier exchanges from the final response's phases. The engine supplies one
canonical sample duration to Studio events, CLI output, CSV and BreakTest DB. CSV keeps
microseconds. BreakTest DB stores whole milliseconds for response-time percentiles.

## Connections and caching

Connection settings live on a profile, under `http` (`baseUrl`, `keepAlive`, `version`,
`maxConnectionsPerHost`, `proxy`, `hosts` for fixed addresses instead of DNS, `auth`,
`clientCertificate`, timeouts, …); a flow can override them for itself (`overrides`), and a
request can override `keepAlive`, `connectTimeout` and `version`. The names and types are in
`packages/breaktest/native.d.ts`.

Server certificates are not checked by default, as in JMeter and NeoLoad: test environments
with self-signed or private-CA certificates work without a setting. To check them, set the
profile's `http.verifyCertificates: true` or pass `--verify-tls` to `bt run` / `bt validate`;
a certificate the public certificate authorities do not vouch for then fails the request (HTTP,
WebSocket, SSE and browser flows alike; a browser context's own `ignoreHTTPSErrors` wins for
that context). `--insecure` is still accepted and changes nothing. Without checks bt also skips
verifying the server's handshake signature, which saves a public-key operation per connection;
the server still signs, and the handshake on the wire is the same.

Like a browser, a virtual user resumes its own TLS sessions: its first connection to a server
is a full handshake, and a later one resumes once the server has sent a session ticket
(connections opened at the same moment as the first are full handshakes too). Sessions are kept
per host and port, and users never share them, so with `newUserEachIteration` every iteration
starts with a full handshake. This holds for HTTP/1.1,
HTTP/2 and HTTP/3 (QUIC); bt does not send early data (0-RTT).

The engine coalesces direct HTTPS HTTP/2 connections across hostnames within a virtual user
when their resolved destination IP and port match and the server certificate is valid for the
additional hostname. Connection routes and requested protocol versions must match; proxy and
client-certificate connections stay separate. Hostname coverage is checked even when
certificates are not verified. A `421 Misdirected Request` on a coalesced connection retries the request once
on a fresh connection for that hostname and keeps it dedicated for the rest of that user
session.

There is no browser cache: every request is sent as written, every time. Recorded headers
such as `If-None-Match`, `If-Modified-Since` and `Cache-Control` are sent as they are; the
engine adds, drops and interprets none of them. Embedded resources are not fetched. This holds for protocol flows; a browser flow gets a real browser, with its own cache and
embedded resources (see [Browser flows](docs/TYPESCRIPT.md#browser-flows)).

## Layout

```
crates/bt-plan           project loader: TypeScript parsing and checks, resolved configuration, archives
crates/bt-engine         the load engine: compiler, HTTP client, flow runtime, runner, results
crates/bt-writer-db      BreakTest DB writer (`breaktest-db-v1`)
crates/bt-writer-csv     streaming CSV request and transaction results
crates/bt-codegen        TypeScript output: the import representation and its emitter, editing breaktest.config.ts, the starter project
crates/bt-import         every conversion: HAR, curl, correlation, the store of recordings, JMX, k6
crates/bt-recorder       the recording proxy and its certificate authority (bt record)
crates/bt-agent          agent server (MCP) and guide for the chat and `bt mcp`
crates/bt-results        saved runs, dashboards and portable result archives
crates/bt-report         shared HTML reports, plus JSON and Markdown for the CLI
crates/bt-cli            the `bt` command
apps/studio              the Studio: Tauri 2 shell (Rust) and Svelte 5 interface
packages/breaktest       the `breaktest` declarations (index.d.ts, native.d.ts)
schemas/                 generated JSON Schema (`bt schema`)
examples/                typescript, shop, uploads, benchmark-rust
tools/                   JMX survey and conversion helpers
```

Use synthetic data and scripts in tests, examples, and benchmarks, including HAR and JMX fixtures.
Use reserved example names for hostnames and email addresses, and loopback addresses for mock servers.

## Try it

```bash
cargo run -p bt-cli -- check examples/shop
cargo run -p bt-engine --example shop_server    # a local service to validate against
cargo test
```

## Documentation

- [Installing](docs/INSTALL.md): the installers, browser support, removal
- [TypeScript guide](docs/TYPESCRIPT.md), [execution contract](docs/typescript/EXECUTION-CONTRACT.md)
- [Agent chat](docs/AGENT-CHAT.md), [the store of recordings](docs/RECORDED-STORE.md)
- Benchmarks: the harnesses and their results live on the `benchmarks` branch
- The plans, work-package results and reviews that recorded how the engine was built are in
  the git history (removed on 2026-11-21)
