# Browser servers: the contract for load generators and containers

For whoever runs bt's browser flows on a load generator or a container platform. It says what
bt needs from the browser, what it does with it and what it writes. How to write a browser flow
is in [Browser flows](TYPESCRIPT.md#browser-flows); the engine's side is in the
[execution contract](typescript/EXECUTION-CONTRACT.md) ("Browser sessions").

A browser flow drives Chromium through Playwright: bt's flow isolate runs Playwright's client
(version 1.65.1, built into bt), and each virtual user opens one WebSocket to a Playwright
browser server and one browser context there. A run without a browser flow needs none of this.

## Two ways to supply the browser

**bt manages it.** Install once on the machine or in the image, then run as usual:

```sh
bt browser install                 # or --headless-only: no full Chromium, so no --headed
bt run my-test --test load
```

Before any user starts, the run starts `ceil(browser users / --users-per-browser)` browser
servers itself (a validation one), each a Node process running `chromium.launchServer` on
`127.0.0.1` with an ephemeral port, and stops them after the last user, setup and teardown.
None outlives bt (stdin, parent-pid watch, `PR_SET_PDEATHSIG` on Linux, a job object on
Windows). A server bt started that exits during the run stops the test in order, with a run
error naming it; it is not restarted. Use this when the browsers run where bt runs: one machine,
one container, one pod.

**An external server.** Run browser servers elsewhere and give bt their endpoints:

```sh
bt browser serve --host 0.0.0.0 --port 9300 --count 2     # on the browser machine
bt run my-test --test load --browser-endpoint ws://browsers:9300/<id>,ws://browsers:9301/<id>
```

`--browser-endpoint` (repeatable, or a comma list) and `BT_BROWSER_ENDPOINT` (a comma list)
take `ws://` or `wss://` URLs. With an endpoint, bt starts nothing: it needs no Node and no
`bt browser install`. The client options `--headed`, `--browser-low-memory` and
`--users-per-browser` have no effect. Use `--headed` or `--browser-low-memory` on
`bt browser serve` and choose the number of servers with `--count`.
The browser flows' `http.hosts` also require a setting when starting the external browser.
The run warns and prints the corresponding `--host-resolver-rules` switch
(`chromium.launchServer({ args: ["--host-resolver-rules=MAP shop.test 10.0.0.5"] })`). The
profile's `proxy` works with any server: it is a per-context option.
`bt browser serve` prints one endpoint per server (`--format json`: `{"playwright", "endpoints"}`)
and runs until Ctrl+C, SIGTERM or the end of its standard input when that is a terminal or a
pipe (a `/dev/null` stdin, as in a container without `-i`, is not watched); `--port` is the first
server's port, the next one up for each further one, default any; `--count` 1 to 256; `--headed`
full Chromium with a window. A server that dies makes `bt browser serve` stop the others and exit
with an error. Any other Playwright `launchServer` works as well. Use this when browsers and the
load generator are scaled or placed separately.

## What an external server must be

- **A Playwright browser server**: `chromium.launchServer()` (what `bt browser serve` runs). It
  holds one pre-launched browser shared by all connections; each connection gets its own
  contexts, closed when the connection closes. A server without a pre-launched browser
  (`playwright run-server`) fails the user's first browser call with "the browser server has no
  browser; start it with chromium.launchServer()".
- **The same Playwright major.minor as bt** (1.65). `bt browser status --format json` gives bt's
  version as `playwright` (printed also when nothing is installed, though the command then
  exits 1). bt names its version in the handshake's `User-Agent` (`Playwright/1.65.1
  (breaktest)`), and a Playwright server refuses another major.minor with a "Playwright version
  mismatch" message naming both.
- **Chromium only.** Request capture uses a Chrome DevTools session per page
  (`newCDPSession`, the Network domain). Firefox and WebKit servers are untested; capture cannot
  work there.
- **Identity.** A headless browser identifies as the regular Chrome it is (see [Browser
  identity](TYPESCRIPT.md#browser-identity)). bt sets this up itself over each page's DevTools
  session, so any Playwright server gets it, whoever started it; the server needs no argument
  or setting for it. The values are read from that server's browser once per bt worker.
- **Not a CDP endpoint.** A Chromium DevTools (CDP) URL, such as a k6 browser pool or
  `--remote-debugging-port` exposes, is not a Playwright server and cannot be used: bt speaks
  Playwright's protocol over the WebSocket, not CDP.

**At start**, before any user starts, bt opens one WebSocket upgrade to every endpoint, given or
started, with its `User-Agent`, and closes it; 10 s per endpoint. An unreachable endpoint, a
refusal or a version mismatch fails the run with `browser server <endpoint>: …` and what the
server answered (its status line and message).

**Spreading users.** Users take the endpoints in turn: user number `n` of the run (counted from 1
in the order users start, across workers) uses endpoint `n mod count`. With
`newUserEachIteration: true` (the default) each iteration is a new user and takes the next
endpoint; with `false` a user keeps its connection for all its iterations. bt does not balance by
load; give equal servers.

**A server that dies mid-run.** bt pings every 5 s; a connection that closes, or sends nothing for
15 s, ends that user's session: every pending and later browser call of that user fails with the
cause, and the flow's `onError` decides (by default the iteration ends). Later users given that
endpoint fail to connect (within 30 s) and fail the same way. bt does not reconnect, does not move
users to other endpoints and, for an external server, does not stop the run: watch the error
rate, or stop the run from the platform.

## Image and host requirements

Where bt manages the browser (or where `bt browser serve` runs):

- **Node**: `BT_NODE`, else the Node shipped beside `bt` (the installers' `runtime/node`, see
  [Installing](INSTALL.md)), else `node` on `PATH`; at least the version `playwright-core`'s
  `engines.node` names (`>=20` for 1.65.1). bt checks it before starting a browser. An image
  built from the Linux package (`.deb`, `.rpm`) has Node and the package in
  `/usr/lib/breaktest/runtime` and needs no Node of its own; one with a `bt` built from source
  needs Node installed.
- **Where the browsers are**: `BT_BROWSER_DIR`, else `~/.bt/browser` when it has an install,
  else the machine-wide folder (`/opt/breaktest/browser` on Linux) that `bt browser install
  --system` writes; in an image the machine-wide folder keeps the browsers independent of the
  user the container runs as. `BT_BROWSER_DIR` moves the install from `~/.bt/browser`: `playwright-1.65.1/package` (the
  package), `playwright-1.65.1/installed.json`, and `ms-playwright` (the browsers, given to
  Playwright as `PLAYWRIGHT_BROWSERS_PATH`). Read-only at run time; bake it into the image.
- **What `bt browser install` downloads**: `playwright-core` 1.65.1 from the npm registry
  (`registry.npmjs.org`), refused unless its SHA-512 matches the one bt carries (not with an
  installed `bt`, which ships it as `runtime/playwright-core`); then Playwright's
  own installer fetches Chromium's headless shell and full Chromium (and Playwright's ffmpeg)
  from Playwright's download hosts (`cdn.playwright.dev` and its mirrors, or
  `PLAYWRIGHT_DOWNLOAD_HOST`, as Playwright documents). Run it at image build time.
- **Size on disk**, measured on macOS arm64 for Chromium 159: headless shell about 206 MB, full
  Chromium about 377 MB, the package about 14 MB, ffmpeg about 3 MB. Other platforms differ.
  `--headless-only` leaves out full Chromium; headless runs need only the headless shell.
- **Linux: glibc, with Chromium's system libraries.** Playwright's Chromium builds are for glibc
  distributions; musl (Alpine) is not supported. bt installs no system packages: a missing
  library makes the browser fail to start, and bt reports Playwright's message before any user
  starts. Install them in the image: the `.deb` and `.rpm` packages declare them as
  dependencies, so installing the package with apt or dnf brings them; otherwise
  `npx playwright@1.65.1 install-deps chromium`, or Playwright's own images of the same
  version.
- **Shared memory.** Playwright starts Chromium with `--disable-dev-shm-usage`, so Chromium keeps
  its shared memory in the temporary directory rather than `/dev/shm`; Docker's 64 MB default
  `/dev/shm` is then no hard limit, but `/tmp` must have room. Playwright's Docker guidance
  recommends `--ipc=host` for Chromium.
- **Sandbox.** bt does not pass `chromiumSandbox`, so Playwright starts Chromium with
  `--no-sandbox`: no extra container privileges or seccomp profile are needed, and the browser
  process is only as isolated as its container.
- **Binding.** bt's own servers listen on `127.0.0.1` only. `bt browser serve` does the same by
  default; any other `--host` prints a warning that anyone who can reach the port can drive the
  browser, and through it the network. Other machines connect with this machine's address in
  the endpoint.
- **No authentication.** A Playwright server's WebSocket has no authentication beyond its random
  path (32 hex characters, new for each server start). Keep it on a private network, reachable
  only by the load generators. bt also connects over `wss://`, for a server behind a TLS proxy.

## Sizing

The browser count bt starts is `ceil(browser users / --users-per-browser)`, default 50 users per
browser, at least one. Browser users are the peak users of the workloads whose flow is a browser
flow: summed over the workloads, or the largest one for `order: "sequence"`, bounded by the
workload's and the test's `maxUsers`. An open workload without `maxUsers` counts as
`--users-per-browser` users, with a warning. A browser flow only in setup or teardown counts as
one user. With external servers, the platform sizes them itself.

What one case cost, as an indication only, not a guarantee: one machine, a demo web shop, 50
users with 3–5 s think time, Chromium 149 in a Linux arm64 container. On Playwright's headless
shell about 2.2–2.5 CPU cores and about 4 GB in total, of which bt itself about 0.03–0.07 cores
and 125–160 MB and the Node server about 0.2–0.3 cores; the rest is Chromium. Full Chromium
cost more (about 3.3 cores on Playwright's build). A smaller viewport and returning users
(`newUserEachIteration: false`) lower the cost; request capture adds about 5% to the browser's
CPU. Measure the site under test before setting capacity rules.

### Lower memory use in headless Chromium

By default, `bt run` passes
`--js-flags=--max-semi-space-size=4,--single-threaded-gc,--no-memory-pool`
to headless Chromium instances it starts. These settings limit the space used for
short-lived JavaScript objects, reduce parallel work during garbage collection
and return freed V8 pages to the OS instead of pooling them in each renderer.
They set no hard limit on the browser's footprint. Collection can pause page scripts
longer. To compare with Chromium's usual behavior, use `--browser-low-memory=false`
or `BT_BROWSER_LOW_MEMORY=0`.

If all browser workloads start a new user each iteration (the default), a managed
headless run also passes `--gc-memory-reducer-start-delay-ms=1500` and
`--memory-reducer-gc-count=1` in the same V8 flag list. V8 can look for idle
time sooner and schedule at most one collection per memory reduction cycle.
This can release discarded documents during think time, before the context closes.
V8 decides when to collect. The flow keeps its original waits and each fresh user
still gets a separate context by default. A run with any returning browser users
keeps the usual V8 idle settings because launch flags affect the entire browser.

After at least three main page loads on `vu.page()`, bt asks Playwright to collect
garbage at the end of the iteration. The counter advances on `DOMContentLoaded`,
so changes to the URL within a document do not count. This lets a returning user
release discarded documents while keeping cookies, storage and connections. The
request happens after transactions finish and can add up to one second to the iteration.
There is at most one request per iteration. A failure to collect does not fail the
flow. A one-iteration user that discards its context skips this step. If the context
is eligible for reuse with `newUserContext: "reset"`, collection remains enabled.

For `bt validate` and `bt browser serve`, use `--browser-low-memory` or
`BT_BROWSER_LOW_MEMORY=1` to opt in to the V8 settings alone. With `--browser-endpoint`,
configure the server. Headed launches ignore the option.

The table shows two rounds of the local shop benchmark on one macOS arm64 host
with Chromium 159. The first compared Chromium's usual GC with collection every
nine loads. The second compared that configuration with the current default.
Each case used returning users, a 1280×720 viewport, five new users per second and
60 seconds at full load. Values are mean physical footprint and CPU cores for
Chromium and Node, sampled once a second from two seconds after ramp-up.
They exclude the load generator and shop.

| Users | Settings | Memory | CPU cores | Transactions |
|---:|---|---:|---:|---:|
| 50 | Usual GC, first round | 7.28 GB | 3.54 | 2,961 |
| 50 | Every nine loads, first round | 3.72 GB | 3.65 | 2,931 |
| 100 | Usual GC, first round | 15.12 GB | 7.58 | 6,047 |
| 100 | Every nine loads, first round | 7.40 GB | 7.82 | 6,044 |
| 50 | Every nine loads, second round | 3.79 GB | 3.53 | 2,977 |
| 50 | Current default, second round | 3.12 GB | 3.62 | 2,971 |
| 100 | Every nine loads, second round | 7.57 GB | 7.88 | 6,282 |
| 100 | Current default, second round | 6.36 GB | 7.77 | 6,065 |

All listed runs finished with zero errors. The 100-user comparison uses a completed
run of the previous build. The table excludes attempts stopped by memory pressure.
The second round saved 16–18% of browser memory. Browser CPU per transaction
rose about 3% at full load. At 100 users, Products p95 rose from 260 to 522 ms.
Host load varied during these runs. Check latency on your own workload before
comparing runs with different GC settings.

Results vary with the site and session length. Fresh users that discard their context
after each iteration can see much smaller savings.

At 50 users the second round reduced the average renderer footprint from about
61 MB to 48 MB per user. The GPU process, browser process, network service and
Playwright server together accounted for another 14 MB per user. For a closer
look at renderer allocation, use the [Chromium memory probe](../tools/playwright-client/README.md).

#### Reproducing the comparison

Run `node tools/playwright-client/site.js 8080` from the repository root. In another
terminal, run the [benchmark](../tools/playwright-client/benchmark) one case at a time.
Each user browses the shop, searches for a product and adds it to the cart. The user
keeps the session between iterations and pauses for one second after each transaction.

```sh
for users in 50 100; do
    ramp=$((users / 5))
    for mode in false true; do
        bt run tools/playwright-client/benchmark --test load --no-db --events \
            --workers 8 --users "$users" --ramp-up "${ramp}s" --duration "$((ramp + 60))s" \
            --browser-low-memory="$mode" > "shop-$users-$mode.jsonl"
    done
done
```

Compare the [browser resource samples](#measuring-browser-resources) at full load.
Check transaction counts, error counts and latency percentiles in the final summary
as well. A low CPU reading can also mean the browser was waiting.

### Measuring browser resources

What bt measures of the browsers it starts: every second, the CPU (`browser_cpu_percent`, 100%
per logical CPU) and memory of the launchers and all processes below them, found again at each
sample, and their count (`browser_processes`). Memory is proportional set size on Linux
(`browser_pss_bytes`, re-read at most at 1% of one CPU, a new process at once), physical footprint
on macOS (`browser_footprint_bytes`) and summed resident memory elsewhere (`browser_rss_bytes`,
an overcount: Chromium's processes share many pages). Measured on macOS for one browser with 50
pages (56 processes): about 2 GB footprint against 4.8 GB summed resident memory, and 1–4 ms per
sample. What bt cannot measure: an external server (`--browser-endpoint`) — the platform must
watch its own containers, and bt marks such a run `"browserResources": "external"`; the CPU of a
process between bt's last sample and its exit; and machine-wide limits (a container's cgroup
memory, the page cache) that decide when a host runs out.

## Results

- **Requests.** Every request a page sends over the network is an ordinary request sample, named
  `METHOD path` on the origin of the page's main document and `METHOD host/path` elsewhere,
  without the query; one redirect hop is one sample. It is in the transaction open when it
  started, and lands in the same tables, CSV files and summaries as a `vu.get`. A failed one
  (status 400 or more, a network error) is a failed request there, with its true status, but
  fails neither its transaction nor the run's or a validation's verdict: a browser flow fails
  only by what it throws. One the browser cancelled is no row. A WebSocket's handshake is one
  (`resourceType: "websocket"`, status 101, `Network.webSocket*`); its messages are not.
- **Only wired requests.** A resource Chromium takes from its memory, disk or prefetch cache, or
  that a service worker answers, produces nothing, in runs and in validation alike. A
  revalidation the server answers `304 Not Modified` is a successful sample, with the headers
  of that exchange and the bytes that crossed the wire.
- **Transactions** are recorded as for any flow. A failed transaction that used the browser also
  writes, when the results store keeps error details (`--db-error-details`,
  `BT_DB_ERROR_DETAILS`, default true; the local store and BreakTest DB alike), one
  `requests_error` row: transaction name, the error message's first line (up to 64 bytes) as the
  sampler name, NULL code and times, the page URL, the message, and in `response_data` the
  `screenshot_hash`, or the text `null` without a screenshot.
- **Page metrics** are custom rows, one per metric per page load (INP: per transaction with
  interactions), under the transaction the navigation (or interaction) started in, and named
  after it: `<transaction> › <metric>` (`Log in › LCP`; the metrics are `FCP`, `LCP`, `CLS`,
  `INP`, `DOMContentLoaded` and `Load`), or outside any transaction after the page's path
  (`/checkout › FCP`, with no `transaction_name`). In `requests_raw`: `transaction_name` that
  transaction, `sampler_name` that name, `success` true, `response_code` `CUSTOM`, sizes
  0, `latency` 0, `response_time` the value in milliseconds, `time` when bt recorded it (FCP,
  DOMContentLoaded and Load as they happen, LCP, CLS and INP when the page load is final; the
  store's times only move forward, so it is not the navigation's start plus the value). **CLS is a score stored
  times 1000**: `response_time` 75 is a CLS of 0.075 (the integer millisecond column would round
  the score itself to 0). A CSV file has the same rows (`kind` `custom`, `elapsed_us`/`elapsed_ms`
  likewise scaled). They count toward no request count, rate or byte total. Which are recorded is
  `browser.metrics` (default `LCP` and `Load`; see [Page metrics](TYPESCRIPT.md#page-metrics)).
- **Playwright action timings** use `requests_raw` with code `CUSTOM`, the enclosing transaction
  when present and names such as `Action › click · Button "Login" · flows/login.ts:12`. Set `browser.actionTimings`
  to record them in a load test. See [Playwright action timings](TYPESCRIPT.md#playwright-action-timings).
- **Screenshots** go to `browser_screenshots` (`time, run_id, screenshot_hash, mime_type, data`),
  written ahead of their error row, with the same time. `data` is the image in base64;
  `screenshot_hash` is the lowercase hex SHA-256 of that base64 text. A screenshot over 7 MiB
  of base64 is dropped and the error row kept with `null`. A batch carrying a screenshot may
  exceed the store's usual 4 MiB decoded bound, up to 8 MiB.
- **Settings.** `browser.screenshots` in a profile or a flow's overrides: `onError` (default true;
  false takes none), `type` (`webp`, the default at quality 80, `jpeg` or `png`) and `quality` (WebP and JPEG, 1–100). A run
  takes a screenshot only when it has a place to store it. `browser.capture: false` disables
  request samples and page metrics. Action timings are independent. `browser.metrics`: a list of page
  metric names, `true` (the default set) or `false`.
- **Blocked and ignored requests** (`browser.block`, `browser.ignore`; see
  [Blocking and ignoring requests](TYPESCRIPT.md#blocking-and-ignoring-requests)) produce no
  row at all: no request sample, no error row, no bytes in the transaction. A blocked main
  document fails only through the flow: `page.goto` throws, naming the pattern.

## Validation-only features

An integration running load tests need not support these; they serve `bt validate` and Studio:

- `--headed` (full Chromium with a window; it needs a display, and with an endpoint the server
  decides).
- Holding a validation at a browser step with the `pause` control line. During a load run,
  `pause` freezes the workload schedule and active browser sessions continue.
- The per-transaction screenshot in each transaction's event, `browserMark` page-load events
  (DOMContentLoaded and load), `browserConsole` events (the page's console, uncaught errors
  and Chromium's log entries, from `Runtime.consoleAPICalled`, `Runtime.exceptionThrown` and
  `Log.entryAdded`, at most 200 per transaction), `pageMetric` in the events of page-metric samples, and
  `filtered` (counts per `block` and `ignore` pattern) in a browser transaction's event,
  `requestId`, `redirectedFrom`, `initiator` and `cookies` (those sent, without values) in a
  browser request's event, `webSocketFrame` and `webSocketClosed` events (a page's WebSocket
  messages, at most 64 KiB each and 2000 per socket), and `inputs` events (the flow's
  variables, data rows and secrets), on the `--format json` event stream.
- Response bodies and headers of successful requests (a run keeps them only for failed ones,
  with error details).

## Clocks

A browser request's start time, the page-load marks and a page metric's time come from Chromium's wall clock, on the
machine where the browser runs. With a server on another machine they shift by the difference
between the two clocks: keep the machines in NTP sync. A start that would place a request's end
in the future on bt's clock is moved back to end now. Durations and phases are Chromium's
monotonic times and are not affected.

## Open points for an integrator

These are for the integration to decide; bt does not:

- **Recognising a browser test.** The resolved plan marks each browser flow with
  `browser: true`: in a packed project (`bt pack`, `.btz`) under `plan.json` → `flows.<id>.browser`,
  and described in `bt schema` as `$defs/Flow/properties/browser`. A test is a browser test when
  a workload, setup or teardown names such a flow.
- **Which Chromium, and so which Playwright.** bt pins Playwright 1.65.1 (Chromium 159); a server
  must match its major.minor. A newer Chromium should be benchmarked for memory before adoption.
- **One image or two.** bt with its managed browser in one image, or bt and a separate browser
  image (`bt browser serve` or Playwright's) reached over the private network.
- **Capacity rules** for browser users per machine or pod, from measurements of the sites tested.

A generator image can set `BT_CHROMIUM_EXECUTABLE` to an absolute path to its own compatible Chromium executable. With this setting, `bt browser install --system` installs the pinned Playwright package and uses that Chromium for local launches. Run `bt browser status` to launch it and verify the protocol connection.
