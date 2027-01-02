# Writing tests in TypeScript

A BreakTest test is a TypeScript project: a folder with a `breaktest.config.ts` that declares the
profiles and tests, and modules with the flows each virtual user runs. This guide is the
short tour. The exact rules are in the [execution contract](typescript/EXECUTION-CONTRACT.md),
the exact types in [`packages/breaktest/index.d.ts`](../packages/breaktest/index.d.ts) (the API) and
[`native.d.ts`](../packages/breaktest/native.d.ts) (the settings; generated from the engine's schema).
`bt guide` prints the same material the [chat agent](AGENT-CHAT.md) gets. Every example below
passes `bt check`.

Studio’s **Import** dialog accepts HAR recordings, curl commands, JMeter plans, NeoLoad
projects, k6 scripts and OpenAPI documents. A NeoLoad project (its `.nlp` file, its folder, or a ZIP export)
converts like a JMeter plan: each User Path becomes a flow, containers transactions, page
resources parallel requests, shared containers functions the flows call, If/While/Switch
conditions, loops, forks and multipart uploads their TypeScript counterparts, WebSocket
channels and messages `vu.wsConnect`, `vu.wsSend` and `vu.wsClose` calls, and generated
variables (random numbers and strings, UUIDs, dates, counters, lists) values set each
iteration. A generated value NeoLoad renews at each use or request (as its current-date
variables do by default) is computed where it is used; dates keep their pattern, epoch
milliseconds and offsets in milliseconds up to years. JavaScript actions are kept as scripts
to translate, marked `TODO(bt import)`. A JMX or NeoLoad import writes each flow as a module
of its own in `flows/` (in `flows/<import>/` when added to an open project), what the flows
share (header sets, shared transactions, data sources) in `shared.ts` beside them, and the
tests and profiles in `breaktest.config.ts`. What NeoLoad recorded for a request (the request
as sent, the response's status, headers and body) becomes that request's recording, as a HAR
import's do; see [RECORDED-STORE.md](RECORDED-STORE.md).
The import report lists what has no place in the project, such as TCP custom actions and
catch containers, and what to check, such as encrypted password variables, which need their
value set in the profile. A JMX import converts the BreakTest WebSocket samplers (Connect,
Send/Wait and Close) the same way. In an open project, choose **k6 script** and **Import into project** to add the
converted flow and its workloads. Direct HTTP calls appear as request steps. The importer
drops unused response assignments and folds adjacent status and body-contains checks,
header extractions, and text-only JSON selectors into the request. JavaScript that uses
a typed JSON value can still read the response directly. A failed imported k6 check counts
as a failed request in BreakTest reports. An optional extraction can return no value. To create a standalone TypeScript project from the
command line, run `bt import-k6 shop.js`. It creates `shop-plan/breaktest.config.ts` with
the tests directly below the imports and `shop-plan/flows/shop.ts` with the flow. Use
`--out my-test` to choose the folder or `--out converted.ts` to name the configuration file.
Keep the adjacent `flows/` folder with the configuration. The importer leaves existing files intact.

For protocol scripts, literal VU counts, durations, single-user iterations and constant-VU
scenarios become native tests. Computed options keep their runtime checks. Simple requests,
pauses and literal batches use native calls. Reused functions and batches whose responses
the script reads keep the code needed for their behavior.

A k6 browser script (one that imports `k6/browser`) becomes
browser flows: see [Converting k6 browser scripts](#converting-k6-browser-scripts).

An OpenAPI 3.x or Swagger 2.0 document (JSON) imports as request functions, not as a flow:
each operation becomes `export async function <operationId>(vu: VU)` with one request, in a
module per tag in `api/<document>/`, and `breaktest.config.ts` imports each module
(`import "./api/shop/pets";`) so Studio lists the functions under Functions. Import a
function into a flow and call it with `await listPets(vu)`. Values are samples: the
document's examples, defaults and enums where it has them, and otherwise placeholders that
are the same for the same field in every request (`sample_petId_…`, a fixed number), so one
search finds every use to replace with real data. Path parameters are filled in, query
parameters are a `query` object (in the path when a name repeats), JSON, form and text
bodies are built from the schema, and the request's `name` is the operation
(`GET /pets/{petId}`). A file to upload or a body in another media type is left to do,
marked `TODO(bt import)` above the function. The requests are sent to the profile's
`http.baseUrl`; a new project (`bt import-openapi api.json`) takes the document's server,
and `bt import-openapi api.json --into <project>` adds the functions to a project without
changing its profiles. The document may be a file or the URL it is served at
(`bt import-openapi https://api.example.com/swagger/v1/swagger.json`; in Studio, the URL
field of the OpenAPI import): it is fetched once and only read, its folder is named after
the host, and a document that names no server sends to the host it came from. A document
in YAML has to be converted to JSON first.

## Project layout

```
my-test/
  breaktest.config.ts     defineProject: profiles and tests; imports the flows
  flows/checkout.ts       one flow per module (a module may export several)
  shared/headers.ts       any module: header sets, helpers, shared transactions
  data/customers.csv      data files, relative to the project folder
  recorded/api-login.json what was recorded for the request with id "api-login"
  tsconfig.json, *.d.ts   TypeScript editor support
```

Studio sets up editor support when it creates a project or imports HAR or JMX.
For an existing project, choose **Tools → Enable editor support** in desktop Studio,
use the same action in the command palette, or run `bt init-types` in the project folder.
Each uses the declarations bundled with BreakTest. Desktop Studio also refreshes existing
`breaktest.d.ts`, `native.d.ts`, `playwright.d.ts` and `expect.d.ts` files when you open
a project. Only files matching known BreakTest versions are upgraded. Studio adds any missing declarations referenced by a recognized `breaktest.d.ts`.
Custom declarations stay in place. If you supply a custom
`tsconfig.json`, the action preserves it and writes a local type entry in
`node_modules/breaktest`. Run the action again if a package manager removes that entry.


Only the `breaktest` module and relative imports (`"./shared/headers"`, no extension) work: no
npm packages, no Node APIs, no cyclic or dynamic imports, no top-level `await`. The engine strips
the types itself. `bt check` evaluates the configuration and reports problems before any flow runs. Supply configuration inputs with `--param NAME=VALUE` or `--param-file file.json`. Calls to `env()` use their fallback when no input is supplied; `bt check --typecheck` also
runs the project's `tsc`.

From the folder containing `breaktest.config.ts`, omit the project path with `bt check`,
`bt list`, `bt validate`, `bt run` and `bt pack`. You can also pass a folder or configuration
file explicitly. The first four commands also accept a packed `.btz` project.

`bt list` evaluates the configuration without running any flows. Use `bt list flows` to see
flow names and IDs. Pass the exact display name, for example `bt validate --flow "Add to cart"`.
If several flows share a name, use the ID to select one. IDs take precedence over names.
An exported flow usually
has the ID `<relative file>#<export>`, such as `flows/browse.ts#default` for a default export.
`bt list tests` shows the names accepted by `--test`, durations and flow names. JSON listings keep flow IDs for automation. Use the same
`--param` and `--param-file` inputs as the run when the configuration depends on them.
All three listings support `--format json`. Add `--folder "Checkout benchmark"` to list only what is
in a [folder](#folders) and the folders inside it.

`bt validate` runs every flow once and shows each request’s response time and received bytes.
The flows of a project are the flows of the modules `breaktest.config.ts` imports
(`import { browse } from "./flows/browse";`, read or not, or `import "./flows/browse";`): a flow
needs no test. It is checked and validated (`bt validate --flow Browse`)
like the others; a test is what runs it under load. A flow module nothing imports is not part
of the project, and `bt check` says so.
`bt run --test load` prints a progress row about every five seconds by default.
For shorter CI logs, use `bt run --test load --progress-interval 30s` or
`--quiet` to suppress progress rows. The interval accepts durations of at least
`1s` and controls console output for both local and [distributed runs](LOAD-GENERATORS.md).
Studio updates, JSON events and
stored metrics keep their usual timing. Average response
time, requests per second and current errors cover requests completed since the previous row.
Total errors and their percentage cover all completed requests since the run started.

```ts
// breaktest.config.ts
import { defineProject, env } from "breaktest";
import checkout from "./flows/checkout";

export default defineProject({
  name: "Shop",
  profiles: {
    acc: {
      default: true,
      http: { baseUrl: env("BASE_URL", "https://shop.acc.example"), followRedirects: false, responseTimeout: "30s" },
      headers: { "User-Agent": "BreakTest" },
      cookies: true,
      variables: { user: "demo", password: "demo", thinkMin: "2s", thinkMax: "5s" },
    },
  },
  tests: {
    smoke: { duration: "1m", flows: [{ flow: checkout, loops: 1 }] },
    peak: {
      duration: "10m",
      profile: "acc",
      flows: [{ flow: checkout, stages: [{ users: 10, ramp: "1m", hold: "5m" }], pacing: "5s" }],
    },
  },
});
```

```ts
// flows/checkout.ts
import { flow } from "breaktest";

export default flow({ name: "Checkout", onError: "stop" }, async (vu) => {
  await vu.get("/");
});
```

### Folders

Folders keep a project with many flows, tests and profiles tidy. They never change how a test
runs. Give a test or profile a `folder`, and put the flows in a directory below `flows/`:

```ts
import guest from "./flows/checkout-benchmark/guest";

export default defineProject({
  profiles: {
    staging: { folder: "Checkout benchmark", http: { baseUrl: "https://staging.example" } },
  },
  tests: {
    "checkout-peak": {
      folder: "Checkout benchmark/Peak",   // `/` puts a folder in another one
      duration: "10m",
      flows: [{ flow: guest, stages: [{ users: 50, ramp: "1m" }] }],
    },
  },
});
```

Names that differ only in case, spaces or punctuation are one folder, so the flows in
`flows/checkout-benchmark/` are in "Checkout benchmark". Names of tests and profiles stay unique
in the whole project: `bt run --test checkout-peak` needs no folder. A flow's ID holds its file,
so it changes when the flow moves to another folder.

Studio shows the folders under **Tests**, **Profiles** and **Flows**. Right-click a section for
**New folder…**, drag items into a folder or choose **Move to folder…**, and right-click a folder to
rename or delete it. Renaming and deleting a folder covers all three sections; moving a flow moves
its file, with the other flows in it, and updates the imports. **Results** filters the saved runs by
folder: a run is in the folder its test is in now, or was in when it ran once the test is deleted.

A `bt` from before folders refuses a configuration that uses `folder`. Distributed runs leave it
out of what they send, so older load generators keep working.

## Profiles, variables, tests

A **profile** holds how requests are sent (`http`: `baseUrl`, `version` `"auto" | "1.1" | "2" | "3"`,
timeouts, `maxConnectionsPerHost`, `proxy`, `hosts`, `auth`, `clientCertificate`, ...), default
`headers`, `cookies`, `variables` (text, numbers or booleans, read as `vu.vars.name`) and `files`.
DNS uses the system resolver by default. Set `http.dnsFamily` to `"ipv4"` or `"ipv6"` to restrict connection addresses. The default `"auto"` accepts both families. Set `http.dnsServer` to a resolver IP
(optionally with a port, such as `127.0.0.1:5353`) to direct queries there.
Set `http.dnsPerUser: true` to give each VU a separate DNS cache. Each VU resolves
a hostname on first use and can reuse the result for later requests. With the system resolver, the OS can answer from its own cache. A literal
IP in `http.hosts` bypasses DNS, while a hostname mapping resolves the mapped name.

One profile is `default: true`; a test names another with `profile`, and a flow's options can too
(for its validation runs). A flow entry of a test can name its own `profile`, for example
`{flow: caller, profile: 'sip', stages: [...]}`: that entry runs with it (base URL, headers,
variables and TLS settings: `verifyCertificates`, `clientCertificate`), the others with the
test's. `--profile` runs every flow with the profile it names.
`env(name, fallback)` reads a value given on the command line with `--param NAME=VALUE`
(`--param-file file.json`); it never sees the process environment and is for the configuration only.
`bt pack` evaluates the configuration once, with the values of `bt pack --param-file file.json` (or
the fallbacks): the archive runs with those, and `--param` on a run of the archive does not
change them.
Secrets are declared with `secrets: ["API_KEY"]` in `defineProject`, supplied at run time with
`--secret API_KEY=value` or `--secret-file file.json`, and read in a flow with `vu.secret("API_KEY")`;
packed projects hold the names, not the values.

For an NTLM-protected site, declare `TEST_PASSWORD` in the project’s `secrets`, import
`secret` from `breaktest`, and set `profiles.local.http.auth` to a URL-scoped rule:

```ts
auth: [{
  url: "https://intranet.example/reports/",
  mechanism: "ntlm",
  domain: "EXAMPLE",
  username: "tester",
  password: secret("TEST_PASSWORD"),
}]
```

Use HTTP version `"auto"` or `"1.1"`. Matching requests perform NTLMv2 authentication
on HTTP/1.1. Each virtual user reuses authenticated connections within the matching
credential scope. The rule applies to the destination server. Proxy authentication
is configured separately.

A **test** has a `duration` and a list of workloads, each a flow with a load model:

- closed (users): `stages: [{ users: 50, ramp: "1m", hold: "10m" }, ...]`, optionally `pacing: "5s"`
  (the shortest time of an iteration, so each user starts one every 5 s), or `loops: 1`;
- open (arrivals): `model: "open", stages: [{ rate: "6/min", ramp: "10m" }], arrivals: "random",
  maxUsers: 20`;
- optional `maxIterations` caps the total across all users of one flow entry. It works with
  both closed and open workloads. Each entry has its own cap, even when entries reuse a flow.
- optional `maxUsers` on the test caps concurrent users across all entries. Each entry can also
  set its own `maxUsers`. Closed users wait for capacity within their scheduled window. If the window ends first, the user never starts. Open
  arrivals are dropped and counted when either limit is full. Omit either limit for no cap at that scope;
- optional `saveFailedResponseBodies: false` on the test keeps the response bodies of failed
  requests out of the results (default: up to 64 KiB of text each);
- optional `thresholdWarmup: "1m"` on the test leaves the start of the load out of its
  [thresholds](#warm-up);
- also `name`; a test can run its flows `order: "sequence"` and has
  `setup` and `teardown` flows.

For example, ten users share up to 101 iterations of checkout. Faster users can take
more iterations. With `loops: 101` alone, each user could run 101 iterations.

```ts
flows: [{ flow: checkout, stages: [{ users: 10 }], maxIterations: 101 }]
```

A place is taken before user setup or the next returning-user iteration. Failures count.
Dropped arrivals do not. At the cap, waiting users leave and admitted work can finish
within the test deadline. Per-user `loops`, duration, stage limits and the test deadline
still apply, so fewer iterations can complete. In Studio, set **Max iterations** beside
**Max users** or clear it for unlimited iterations.

Each closed-model iteration starts with a fresh virtual user by default. Set
`newUserEachIteration: false` on the flow to reuse the user across iterations.
Each user runs setup and teardown and starts with its configured variables, fresh script state,
and new connections. A closed test entry can override the flow setting. Open arrivals already
create one user per arrival. A closed entry's `users` are slots: each counts as one active
virtual user from its start until it ends (its stage, `loops`, its own `duration` or the test's),
including the pacing waits between its new users; "users started/finished" count every new user.
A failed iteration under the default `onError: "stop"` goes on with the next iteration (a new
user). A stopped user (`onError: "stopUser"`, `vu.stop("user")` or a failed setup) ends only
itself when each iteration has a new user: its slot starts the next user after the pacing, and a
failed setup counts as that user's iteration. A data file's `onEnd: "stopUser"` that ran out ends
the slot for the rest of the run, as does any stopped returning user
(`newUserEachIteration: false`).
To delay a flow, start its stages with zero users (or zero arrivals)
and a `hold`. Use iteration pacing for closed workloads.

`bt run --test peak --users 100 --ramp-up 30s --duration 5m` replaces the closed flows'
stages and the duration for one run.

```ts
// breaktest.config.ts
import { defineProject, env } from "breaktest";
import browse from "./flows/browse";
import checkout from "./flows/checkout";

export default defineProject({
  name: "Mixed workload",
  profiles: {
    acc: {
      default: true,
      http: { baseUrl: env("BASE_URL", "http://localhost:3000"), version: "2" },
      variables: { user: "demo", password: "demo" },
      files: ["data/customers.csv"],
    },
  },
  tests: {
    load: {
      duration: "15m",
      flows: [
        { flow: browse, name: "Browsers", stages: [{ users: 20, ramp: "1m", hold: "10m" }], pacing: "15s" },
        { flow: checkout, name: "Buyers", model: "open", stages: [{ rate: "6/min", ramp: "10m" }], maxUsers: 20 },
      ],
    },
  },
});
```

```ts
// flows/browse.ts
import { flow } from "breaktest";
export default flow({ name: "Browse" }, async (vu) => {
  await vu.get("/api/products");
});
```

```ts
// flows/checkout.ts
import { flow } from "breaktest";
export default flow({ name: "Checkout" }, async (vu) => {
  await vu.get(`/api/customers/${vu.vars.email}`);
});
```

### Data files

In Studio, **Profile → Test Data** configures record sources. For example,
`files: [{ records: "data/accounts.yaml", sharing: "user", onEnd: "stopUser" }]`
gives each user an independent sequence and stops that user after the last record.
JSON and YAML accept a mapping or a list of mappings. In XML each child element of
the document root is a record. Nested fields are available as `vu.vars["address.city"]`.
Use `sharing: "all"` for a shared cursor or `"workload"` for one cursor per flow entry.
Existing plain JSON and XML paths still supply startup variables. Under **Files**,
add custom project assets to include in a packed test.

A CSV listed in a profile's `files` gives each user a row: its columns become `vu.vars` before
the flow's `setup`, and every later iteration reads the next row (`vu.vars.email` above); use `{ file, order, sharing, onEnd, advance, ... }` instead of a plain
path to choose the order, who shares a row and what happens at the end of the file. For explicit
control, `csv<Row>(path)` reads a file in a flow and `rows.next(vu)` returns the next row:

```ts
// flows/signup.ts
import { csv, flow } from "breaktest";

const people = csv<{ email: string; firstName: string }>("data/customers.csv");

export default flow({ name: "Signup" }, async (vu) => {
  const person = people.next(vu);
  await vu.post("/api/signup", { json: { email: person.email, name: person.firstName } });
});
```

Some data belongs to a user for its whole life rather than to one iteration: an account to log
in or register with, such as a SIP phone account (JMeter's CSV Data Set inside a Once Only
Controller). `advance: "user"` on a profile file gives the user its row as it starts and keeps
it for all its iterations; the row is still drawn by the file's `sharing`, `order` and `onEnd`.
A user does not hand its row back when it ends: the cursor only moves on, and with the default
`onEnd: "recycle"` it starts over at the first row. So users hold different rows only while no
more users have started, replacements in a ramp included, than the file has rows; after that two
users running at the same time can hold the same account. `onEnd: "stopUser"` stops a user
rather than reuse a row. For one row per user running at the same time, whatever came before,
pick the row by slot instead: `rows[vu.slot - 1]` (see `vu.slot` below). In a flow, `rows.user(vu)`
does the same: the user's first call takes the next row, every later call of that user, in any
iteration or background branch, returns that row (`advance: "user"` in `csv()`'s options makes
`next(vu)` behave the same way):

```ts
// flows/sip-caller.ts
import { csv, flow } from "breaktest";

const accounts = csv<{ user: string; password: string }>("data/sip-accounts.csv", { onEnd: "stopUser" });

export default flow({ name: "SIP caller", newUserEachIteration: false }, async (vu) => {
  const account = accounts.user(vu); // the same account in every iteration of this user
  // ... register and call as account.user
});
```

This only matters for a user that returns: with `newUserEachIteration: true` (the default)
every iteration is a new user, which takes a new row either way.

Rows are read like this, in `csv()` and in a profile's `files` alike: the first line names the
columns (unless `header: false` with `variables`), blank lines are skipped, and every column is
text. A row with fewer fields than columns gets `""` for the missing trailing ones (JMeter keeps
the previous value instead); a row with more fields has the extra ones ignored. Each problem is
reported once per file as `warning: CSV <file>: line N ...`, not per row. Declare the columns in
the type argument (`csv<{ email: string }>`) so TypeScript rejects a misspelt column. At run time
`bt validate` throws `CSV data/users.csv has no column "emial" (columns: id, email, ...)` for a
column the file does not have; a load run does not check, because the check would cost time on
every row, and reads `undefined`.

A file the code builds a path to at run time is declared with `assets: ["data/file.json"]`
in `defineProject` so `bt pack` includes it, or added when packing with
`bt pack --include 'data/*.json'` (a glob relative to the project folder; repeat for more).

Set `disabled: true` alongside `name` in a flow’s options to skip it during validation,
setup, load and teardown. Remove the flag or set it to `false` to restore the flow.
If all workload flows are disabled, BreakTest skips that test with a warning.

## Requests

`vu.get|post|put|patch|delete(url, options)` and `vu.request(method, url, options)` send a request
and resolve to a response. A path starts from the profile's `http.baseUrl`; a full URL is sent
as it is. Options:

| Option | |
|---|---|
| `name` | the name in the results; without it, the path (or URL) as written, so a request whose address changes per call (an id, a token, a value of `vu.vars` in the path) needs one: `bt check` warns (`request-name`) and suggests the name imports write, the path with placeholders (`/orders/{orderId}/items`, `/dash/{id}/audio-stream-1-{id}.m4s`) |
| `id` | a stable identity, unique in the project (letters, digits, `-`, `_`, at most 32): links the request to `recorded/<id>.json` and lets tools find it. It never changes what is sent |
| `headers`, `query` | objects; a value that is `undefined` fails the request with an error naming it |
| `json`, `body` | `json: {...}`; or `body` a string, `{ form }`, `{ json }`, `{ file }`, `{ multipart: { fields, files } }` |
| `extract` | values taken from the response, see below |
| `check` | one check or a list, see below |
| `after` | a synchronous function `(response, sample) => {...}` |
| `preflight: true` | Send a bodyless OPTIONS to the same URL and query first, with `Origin`, `Access-Control-Request-Method`, and the names of applicable headers in `Access-Control-Request-Headers`. Origin comes from the request’s Origin header, then its Referer, then the flow base URL, with `null` as the fallback. Cookies and HTTP authentication apply only to the main request. Each call sends a fresh OPTIONS using the flow’s transport settings, including its TLS client certificate if configured. Any 2xx proceeds. Other statuses and transport failures end the call with OPTIONS diagnostics. |
| `preflightCors` | HAR import preserves the recorded OPTIONS origin and requested header names here. For example, `{ origin: "https://app.example", requestHeaders: ["content-type"] }`. An empty list omits `Access-Control-Request-Headers`. Remove the option to derive the CORS fields from the main request. |
| `preflightSuffix` | With preflight enabled, OPTIONS gets its own sample named after the request plus `"_preflight"` by default. Set a custom suffix such as `"_options"`, or set `""` to include OPTIONS time in the main sample. |
| `report`, `timeout`, `followRedirects`, `encoding`, `version`, ... | as in the declarations |

HTTP/1.1 reuses connections by default. To close the connection after a request, set
`headers: { Connection: "close" }`. HTTP/2 and HTTP/3 multiplex requests and omit this header.

The response has `status`, `ok`, `latency`, `size`, `duration`, `extracted`, `header(name)`,
`text()` and `json()`. Native requests, checks and extraction do not copy the response into
JavaScript. Assigned results and `after` hooks can read the body on demand with `text()`,
`bytes()` or `json()`. Use `r.request` to inspect the final prepared request’s method, URL,
headers by name, or body with `text()` and `bytes()`. A standalone `await vu.get(...)`
discards the script result after checks and extraction. Validation and configured diagnostics
can still capture the body. A body over 16 MiB is not retained: reading it
throws `BodyUnavailableError`, while status and headers remain available.

```ts
// flows/login.ts
import { flow } from "breaktest";

// A header set is a plain constant, spread into the requests that send it.
const browserHeaders = { "user-agent": "Mozilla/5.0", "accept-language": "en" };
const apiHeaders = { ...browserHeaders, accept: "application/json" };

export default flow({ name: "Login", onError: "stop" }, async (vu) => {
  await vu.get("/login", {
    id: "login-page",
    headers: browserHeaders,
    extract: { csrf: { regex: 'name="csrf" value="([^"]+)"' } },
  });
  await vu.post("/api/login", {
    id: "api-login",
    headers: { ...apiHeaders, "x-csrf-token": vu.vars.csrf },
    json: { user: vu.vars.user, password: vu.vars.password },
    extract: { token: { jsonpath: "$.token" } },
    check: [{ status: [200, 201] }, { jsonpath: "$.ok", equals: true }, { maxDuration: "2s" }],
  });
  await vu.post("/api/orders", {
    query: { lang: "en" },
    headers: { ...apiHeaders, authorization: `Bearer ${vu.vars.token}` },
    body: { form: { product: "p1", qty: "1" } },
  });
});
```

### Trace headers

When Studio or the interactive CLI recognizes a `traceparent` request header during import,
choose **Generate unique IDs**, **Remove**, or **As recorded**. Non-interactive and JSON
imports keep the recorded values. The choice applies to replay. The recorded history stays intact.

With **Generate unique IDs**, requests from the same recorded trace share a fresh trace ID
for each virtual user and iteration. Studio and the CLI label distinct recorded traces `trace1`,
`trace2`, and so on. Each call gets a new span ID. You can also use a group
name in hand-written flows.

```ts
await vu.get("/cart", { headers: vu.traceHeaders("checkout") });
await vu.post("/orders", { headers: { ...apiHeaders, ...vu.traceHeaders("checkout", true) } });
```

The optional second argument adds a matching legacy `request-id` (`|traceId.spanId`).
Importers regenerate or remove this header only when it matches the recorded trace and span.

### Extract

`extract` maps a name to an extractor: `regex` (group 1), `jsonpath`, `header` (a whole response
header), `css` with `group` (an attribute), `xpath`, or `boundary: { left, right }`. `from`
chooses the input (`"body"` by default, `"headers"`, `"status"`, `"url"`), `required: false` and
`default` handle a miss, and `which` (or `match`) picks a match: a number, `"random"` or `"all"`.

The value is stored in `vu.vars.<name>` before the request resolves (even if its checks fail) and
is on `response.extracted.<name>`: text, or undefined when nothing matched and there is no default.
An extractor with `which: "all"` gives a list instead: `string[]` of every match in order, `[]` when
nothing matched (`[default]` with a default). Use it as a list; never split it.

```ts
// flows/orders.ts
import { flow } from "breaktest";

export default flow({ name: "Orders" }, async (vu) => {
  const list = await vu.get("/api/orders", {
    extract: {
      ids: { jsonpath: "$.orders[*].id", which: "all" },
      first: { jsonpath: "$.orders[0].id", required: false, default: "none" },
    },
  });
  const ids: string[] = list.extracted.ids;
  logs.info(`${ids.length} orders, first ${list.extracted.first}`);
  for (const id of ids) {
    await vu.get(`/api/orders/${id}`);
  }
  await vu.get(`/api/orders/${vu.vars.ids[0]}/items`);
});
```

`vu.vars.ids` is typed as a list when the project declares it. `bt init-types` writes the
declarations of the project's `which: "all"` extractors to `vars.d.ts` (`bt check --typecheck`
refreshes it); to declare one yourself, in a `.d.ts` file of your own:

```ts
// lists.d.ts
declare module "breaktest" {
  interface ListVars { ids: string[] }
}
```

### Check

`check` is a check or a list of them; a failed check fails the request (with `onError: "stop"`,
the iteration ends). Without a `status` check, a 4xx or 5xx response is a failure; a `status`
check (a number or a list) replaces that rule. Checks: `status`, `contains`, `notContains`,
`regex`, `jsonpath` with `equals`, `header: { name, contains | equals | regex }`, `maxDuration`,
`maxSize`, `size`, and `not: { ... }`.

```ts
// flows/health.ts
import { flow } from "breaktest";

export default flow({ name: "Health" }, async (vu) => {
  await vu.get("/health", {
    check: [
      { status: 200 },
      { contains: "ok" },
      { notContains: "error" },
      { header: { name: "content-type", contains: "json" } },
      { maxDuration: "500ms" },
      { not: { regex: "maintenance" } },
    ],
  });
});
```

### After

`after(response, sample)` runs once per response, synchronously, after the native extraction and
checks. It reads the response and `vu.vars` and can call `sample.fail("reason")`, which fails
this request. It must not send requests, sleep or return a promise; keep code that needs those in
the flow.

`sample.setDuration(ms)`, `sample.setLatency(ms)` and `sample.setStatus(code)` record the request
with other values than were measured, as JMeter's `SampleResult.setElapsed`, `setLatency` and
`setResponseCode` do. The sample, its validation event, the results store and the thresholds all
use them; a `sumSamples` transaction adds up the time set, a wall-clock transaction is unchanged.
Checks ran before `after`, so a status set there does not pass or fail the request.

```ts
await vu.get("/api/report", {
  after(response, sample) {
    // Record the server's processing time, without the queue in front of it.
    sample.setDuration(Number(response.header("x-processing-ms")));
  },
});
```

```ts
// flows/after.ts
import { flow } from "breaktest";

export default flow({ name: "After" }, async (vu) => {
  await vu.post("/api/orders", {
    json: { product: "p1" },
    extract: { orderId: { jsonpath: "$.id" } },
    after(response, sample) {
      if (!response.extracted.orderId) sample.fail("no order id");
      else if (response.json<{ total: number }>().total <= 0) sample.fail("empty order");
    },
  });
});
```

### UDP Send and UDP Receive

Both samplers record request samples under the current transaction by default. Set `report: "never"` to execute without recording a request sample, or `report: "onError"` to record failures only. Add them from **Samplers** in Studio or call them directly in a flow.

```ts
await vu.udpSend({
  name: "Subscribe", host: "127.0.0.1", port: 9000, socketId: "feed",
  payload: "subscribe", waitForResponse: false, bindAddress: "127.0.0.1",
});
// The peer can send this at any time after the subscription.
const update = await vu.udpReceive({
  name: "First update", socketId: "feed", match: new Uint8Array([0xab, 0x01]),
  timeout: "5s", failOnTimeout: true, closeSocket: true,
});
const packet = update.takeBytes();
```

#### Reserve a UDP port before sending

Use `vu.udpBind` when a protocol such as SIP needs a local port before the remote endpoint is known. Omitting `bindPort` or passing zero lets the OS allocate a free port. BreakTest holds the socket without sending a datagram. In this example, the script's `invite` helper sends the SDP offer and returns the peer's media endpoint.

```ts
const socketId = "sip-media";
const socket = await vu.udpBind({ socketId, bindPort: 0 });
try {
  const offer = sdp(phone.mediaIp(), socket.localPort);
  const peer = await invite(offer);
  await vu.udpSend({
    socketId, host: peer.host, port: peer.port,
    payload: firstRtpPacket, waitForResponse: false,
  });
  // Continue sending and receiving with the same socketId until hangup.
} finally {
  await vu.udpClose({ socketId });
}
```

The default `bindAddress` is `0.0.0.0`. Use `"::"` for IPv6 or specify a local interface address. The returned `localAddress` may be a wildcard, so advertise a reachable media IP in SDP. For a firewall restriction, pass `portRange: [20000, 29999]` with `bindPort` omitted or zero. Both endpoints are included. Binding fails if the range is full.

Supply the peer on the first `udpSend` before using `udpReceive`. BreakTest connects the reserved socket to the first matching address and disables address fallback for that socket to preserve the advertised port. A failed lookup leaves the reservation intact. Await outstanding operations before closing. Closing an idle socket works even if the call never connected, and closing an already released ID is harmless. Bind and close record no samples. An unavailable port, duplicate ID or busy close rejects the operation.

#### Receiving datagrams

Connected named UDP sockets read incoming datagrams continuously. By default an idle socket keeps only the **latest unread datagram**. To collect several replies later, set `receiveBufferSize` on the opening `udpSend`. It counts **datagrams** from 1 to 64. When full, the buffer drops the oldest unread datagram. Later sends on the same socket may omit the setting or repeat the same value.

```ts
await vu.udpSend({
  socketId: "conversation", host: "127.0.0.1", port: 9000,
  payload: "start", waitForResponse: false, receiveBufferSize: 64,
});
const first = await vu.udpReceive({ socketId: "conversation" });
const second = await vu.udpReceive({ socketId: "conversation", closeSocket: true });
```

`udpReceive` checks buffered datagrams in arrival order, discards nonmatches and consumes the first match once. If none match, it waits for the next match. A `udpSend` that waits for a reply skips previously buffered datagrams.

When importing JMeter scripts, BreakTest sets `receiveBufferSize: 64` on sends whose socket ID matches an enabled UDP Receiver in the same thread group. This preserves the order of up to 64 pending replies. JMeter’s `udp.receive_buffer_size` property controls an individual packet’s byte limit and is unrelated to this count.

To react to each matching datagram, right-click **UDP Send** in Studio and choose **Add UDP Match**. Register the handlers on a named socket when sending the subscription. Each handler receives matching packets in arrival order, including packets also matched by a foreground receive. Waiting for the next callback has no deadline and records no sample.

```ts
await vu.udpSend({
  socketId: "feed", host: "127.0.0.1", port: 9000, payload: "subscribe",
  waitForResponse: false, report: "never",
  on: [{
    match: { regex: "^update:" },
    handle: (vu, packet) => { vu.vars.lastUpdate = packet.text(); },
  }],
});
```

A string matches a UTF-8 byte sequence, a `Uint8Array` matches a byte sequence, `{ exact }` matches the entire datagram, and `{ regex }` matches UTF-8 text. An open socket keeps its original handlers when reused. Closing the socket stops delivery. Each socket accepts up to 16 handlers, each with room for 64 datagrams. A handler queue that overflows is cleared and reports an error to its handler. On sockets with handlers, the separate `udpReceive` buffer defaults to 64 datagrams. An explicit `receiveBufferSize` changes only that buffer. Each handler retains its own queue. If reading the socket fails, each handler receives the error once and stops. Later operations report socket errors individually, and a new `on` registers handlers again.

- **Sending** accepts a hostname or IP and port. For sockets opened by `udpSend`, a hostname with several addresses starts at the first. While that address refuses datagrams and has never answered, the next operation with exclusive use of the socket tries the next address. This includes a send-only operation on an idle socket. A send that retries on the new address counts the bytes written to both addresses. If switching addresses fails, an ephemeral-port socket keeps its original endpoint. A fixed-port socket must release its port before rebinding. If that rebind fails or is cancelled, supply the host and port again on the next send to reopen the ID. Datagrams sent before the move are lost, so prefer an IP address when only one address family is served. Strings encode as UTF-8. An `ArrayBuffer`, typed array, or `DataView` supplies the exact bytes of the buffer or view. Hex byte literals work directly, as in the matcher above.
- **Sockets** belong to one VU across setup, iterations and teardown. Later sends can reuse just the ID. Repeating endpoint or bind settings checks them against the open socket. Each socket serves one receive at a time. A send with `waitForResponse: false` can write to an already-open socket while a receiver waits. Unnamed sends use a fresh socket. Set `bindAddress` to a local IP and optionally `bindPort` to choose the source port. The default bind uses a wildcard address and an ephemeral port. A VU can have up to 64 named sockets open or opening at once. Closing a socket, or cancelling or failing an open, releases its slot.
- **Waiting** defaults to one reply within 60 seconds. One deadline covers waiting for the socket, opening or switching addresses, writing the datagram, and receiving the reply. Set `waitForResponse: false` to return after the send. Use `udpReceive` on an open ID to time a later response separately. Either sampler accepts `match` as text or bytes. Each nonmatching datagram is discarded and the same deadline continues. The returned body contains the entire matching datagram, readable with `.bytes()` or `.text()`.
- **Response bodies** default to `response: "keep"`. Use `response: "discard"` when you need only the match, size, status or duration. Both UDP samplers still match the full datagram and record its byte count. Studio and the CLI also skip retaining an unused body when the compiler can prove a direct call or local constant only uses metadata. An explicit `"keep"` overrides that optimization. For a local result with a single `const bytes = reply.bytes()` read in the same block, the compiler can transfer the buffer automatically when all other uses are metadata. To parse a kept packet once, use `const bytes = reply.takeBytes()`. This moves its storage into a mutable `Uint8Array` and releases the response body. Use `bytes()` for repeatable, independent copies.
- **Results** use status 200 for a received datagram, including an empty datagram. A send-only operation or optional receive timeout returns 204. A send awaiting a reply or a receiver with `failOnTimeout: true` records a timeout as a failed sample with status 408. A port, bind address or timeout that cannot be used fails the sample with the offending value. A send that waits for a reply fails at once when the peer refuses its datagram. A receive ignores the refusal of an earlier datagram and waits out its timeout. Failed samples follow the flow's retry and error policies. `closeSocket: true` releases the socket when the operation finishes, including on timeout. Remaining sockets close with the VU.
- **Fragmentation** is handled by IP. Each send produces one UDP datagram, up to 65,507 payload bytes over IPv4 or 65,527 over IPv6. Receiving preserves datagram boundaries and returns the reassembled payload. If a fragment is lost, the wait can time out.

### WebSocket connections and asynchronous messages

Each VU owns its named sockets across iterations. Opening the same ID again reconnects by default. Set `existingSessionAction: "reuse"` to retain an open connection or `"fail"` to reject a duplicate. In Studio, right-click **WebSocket Connect** and choose **Add WebSocket Match** to run samplers or TypeScript when a message arrives. Register the handler on connect so it can catch messages that arrive immediately.

```ts
const socketId = "orders";
await vu.wsConnect({
  socketId, url: "wss://example.test/market", compression: true,
  on: [{
    name: "Answer challenge",
    match: { regex: "^challenge:" },
    handle: async (vu, message) => {
      await vu.wsSend({ socketId, payload: message.text().replace("challenge:", "answer:") });
    },
  }],
});
const id = vu.id + "-" + vu.iteration;
const receipt = await vu.wsSend({
  socketId, payload: "order:" + id, match: { exact: "receipt:" + id }, timeout: "5s",
});
if (receipt.ok) vu.vars.lastReceipt = receipt.text();
await vu.wsClose({ socketId });
```

- Strings send UTF-8 text. An `ArrayBuffer` or view sends binary. A string matcher searches a text message, `{exact}` compares the whole text, `{regex}` uses Rust regular-expression syntax and a `Uint8Array` searches a binary message. Matching operates on complete, reassembled messages.
- `wsSend` normally completes on write. Supplying `match` enables a reply wait unless `waitForResponse: false` is explicit. With `waitForResponse: true` alone, the next data message completes the send. The socket checks pending sends in registration order before routing other data to the default receive queue. Use a correlation ID when requests overlap.
- `wsReceive` waits for a matching message and can consume messages already queued on the socket. Each WebSocket Match handler receives its own copy of matching messages, including replies matched by a send, and runs its callbacks in arrival order. Handlers share the VU's variables and state. Closing or replacing a connection stops its handlers from taking new messages. Reusing a connection keeps its original handlers and ignores any passed with the reusing connect, which returns 200 instead of 101. A connection supports up to 16 handlers. The socket and each handler can queue up to 64 messages or 4 MiB. Overflow empties the queue and fails the next receive or ends the affected handler with a diagnostic. Messages that arrive before that receive are not kept, so a queue the flow never reads holds no memory.
- Each incoming data message increments `<connect name> / message`. Studio shows the total received and messages per second. These arrivals are excluded from request counts, RPS, response times and percentiles. Validation keeps the individual payloads under **Custom samples**. Set `incomingSampleName` to group samples under a fixed name, or set `countIncoming: false` to turn them off. Explicit sends and receives still record their own samples.
- The connection answers incoming ping frames automatically. Ping and pong frames are excluded from sampler metrics.
- Every operation records a sampler. Connect succeeds with 101, a received message with 200, and a send-only operation with 204. Read upgrade response headers with `response.header()`. A rejected upgrade retains up to 64 KiB of its HTTP response body. The handshake uses the VU’s cookie jar. The default operation timeout is 10 seconds and produces a failed sample with status 408. The connection uses the profile's proxy, fixed host addresses and source address like an HTTP request. A proxy tunnels `ws://` as it does `wss://`. `wss://` uses the run’s TLS verification settings and client certificate. `compression: true` offers permessage-deflate to the peer.
- Use `await vu.sleep("250ms")` before a WebSocket operation to pause the flow. The pause is separate from the sampler duration and timeout. Validation skips pauses unless think time is enabled.
- The recording proxy saves the handshake and timestamped message trail in both directions, including control messages and binary payloads. Studio shows the trail under the recorded handshake. Replay uses `vu.sleep` for the recorded idle gaps before outgoing messages and closes. If there is already a transaction pause at that point, it supplies the delay. The engine handles protocol pongs automatically. When the capture ends with an open socket, the generated flow closes it at the end of the iteration. Add application matchers for the replies or pushes the flow depends on. The proxy marks a trail incomplete if it reaches 4,096 messages or 8 MiB of payload.

### Server-sent events

Choose **SSE Connect**, **SSE Receive** or **SSE Close** from Studio’s sampler menu. Connect returns as soon as the server accepts the stream with HTTP 200 and `Content-Type: text/event-stream`. The VU keeps reading while the rest of the flow runs. For example, a service can push a challenge and require an HTTP acknowledgement before publishing an order receipt.

```ts
const socketId = "orders";
const key = vu.id + "-" + vu.iteration;
await vu.sseConnect({
  socketId, url: "https://shop.example.test/events",
  on: [{
    match: { eventName: "challenge" },
    handle: async (vu, challenge) => {
      await vu.post("https://shop.example.test/answer", { body: challenge.text() });
    },
  }],
});
try {
  await vu.post("https://shop.example.test/orders", { body: key });
  const receipt = await vu.sseReceive({ socketId, match: { eventName: "receipt", exact: key } });
  if (receipt.ok) vu.vars.lastReceiptId = receipt.extracted.eventId ?? "";
} finally {
  await vu.sseClose({ socketId });
}
```

Right-click **SSE Connect** and choose **Add SSE Match** to add a handler in Studio. Each handler receives its own copy of matching events, including the event name and ID in `message.extracted`. It can run samplers or TypeScript without starting a timed receive. Set `countIncoming: false` on the connection to suppress the separate arrival metrics.

- **Connections.** Socket IDs belong to a VU and can span iterations. Connect defaults to GET and accepts a method, headers, and a text or binary request body. HTTP/1.1 and negotiated TLS HTTP/2 streams share the VU’s cookie jar with HTTP requests. Use the final stream URL. A redirect is returned as a failed connect with its status and headers.
- **Matching.** A string searches for a substring of the assembled UTF-8 data. An object can combine `eventName`, `eventId`, `exact`, `contains` and a Rust `regex`. The first matching event completes the receive. Earlier unrelated events remain available. Each named listener has its own queue starting at connect. Heartbeat comments never satisfy a wait. Use `.text()` or `.json()` to read event data. The default type is `message`, and the last event ID carries over until the server changes or clears it.
- **Metrics.** Connect measures time to headers. Receive measures time spent waiting, including an immediate hit in the queue. Each incoming event increments `<connect name> / <event type>`. Studio shows the total received and messages per second. These arrivals are excluded from request counts, RPS, response times and percentiles. Validation keeps the payload and opening request under **Custom samples**. The first 32 event types for a connect sampler name get their own name, shared across VUs and reconnects in the run. Later types are recorded as `<connect name> / other`. Set `incomingSampleName` to group arrivals or `countIncoming: false` to keep only the explicit sampler metrics.
- **Timeouts and disconnects.** Connect and receive default to 10 seconds. A required wait times out with status 408. Set `failOnTimeout: false` for a successful empty 204 on timeout. After the peer disconnects, complete queued events remain available and a wait with no matching event fails immediately. Reconnect explicitly with `sseConnect` and a `Last-Event-ID` header to resume from an ID. The server’s `retry:` field does not schedule a connection. Reopening an ID replaces the old stream by default. Use `existingSessionAction: "reuse"` to keep a live stream or `"fail"` to reject a duplicate.
- **Limits.** Each VU supports 64 named streams, with up to 16 named listeners and 16 match handlers per stream. Each queue retains up to 4,096 events or 8 MiB of event data and metadata. Overflow empties the queue and fails the next receive on it. Events that arrive before that receive are not kept, so a queue the flow never reads holds no memory. The parser’s default size limit is 1 MiB per event, configurable via `maxEventBytes`. Identity, gzip and deflate encodings support incremental delivery.
- **Recording.** The proxy streams the response to the browser and records complete events as they arrive. Studio shows arrival offsets, event types, IDs and data previews under the recorded connection. Generated flows wait for the captured event types in sequence. Add ID or data matchers where several events of the same type have different meanings. The recording marks a trail incomplete if it exceeds 4,096 events or 8 MiB, or if decoding fails.

### Custom sampler

Choose **Samplers → Custom sampler** in Studio, or call `vu.sample` in a flow.
Supply a name and a nonnegative response time in milliseconds. The call records one sample
immediately. Use `await vu.sleep("100ms")` separately when the flow needs a delay.
The optional third argument is a success flag that defaults to `true`.
Pass an options object after the flag, or directly after the response time when omitting
the flag. Completion time defaults to now.

```ts
await vu.transaction("Checkout", async () => {
  vu.sample("Decode payload", 12.5, false, {
    error: "Missing order ID",
    status: 422,
    receivedBytes: 128,
  });
});
```

Only an explicit `false` marks the sample failed, regardless of status or error text. A failure counts once
and marks its enclosing transaction failed. Recording the sample returns normally.
`latencyMs`, `sentBytes`, and `receivedBytes` default to zero. `connectMs` and `status`
default to unset. Use `timestamp` in the object to set the completion time.

Studio includes custom samples in the request count, RPS and average response time.
The per-request charts group HTTP requests and custom samples by name and weight response
times by sample count. Browser actions, page metrics and scores keep their own charts.
Samples appear under **Custom samples** in the CLI summary and as `custom` rows in CSV.
BreakTest DB writes a sampler row to `requests_raw` with the supplied status, or `CUSTOM` by default. Its
`transaction_name` is the innermost active transaction, or null outside a transaction.
These rows contribute to the database’s sampler totals. The CLI counts them separately.
At millisecond precision, elapsed time rounds to the nearest millisecond, so 12.5 ms becomes 13 ms. At microsecond precision, summaries
and CSV retain 12,500 µs. The database response-time column stores whole milliseconds
in both modes. DB timestamps must fall within the run.
For scripts referencing `sample`, the writer streams rows during the run and marks
time ranges complete at the end, so measurements can arrive out of order.

## Variables: `vu.vars`

`vu.vars` holds the user's variables as text: the profile's `variables` and files, the current
row of the profile's CSV files (the next one each iteration, or the user's own with
`advance: "user"`), the flow's `overrides.variables`, and each value a request
extracts. Read it anywhere (headers, query, path, `json`, sleep bounds); assign `vu.vars.x = "..."`
to set one. A header, query value or path that is `undefined` fails the request with an error
that names it, which usually means the extractor that should have set it found nothing.
`vu.state` is a mutable object of the user's own (give `state: () => ({...})` in the flow's options
for a typed one). `vu.id` and `vu.iteration` identify the user and the loop.

### Run data: `vu.slot` and the start times

A user also knows where it runs, read-only:

| Field | What it is |
|---|---|
| `vu.id` | The user, from 1, unique in the bt process. With `newUserEachIteration` (the default) each iteration is a new user with a new id. |
| `vu.iteration` | The iterations this user ran before, from 0; always 0 with `newUserEachIteration`. |
| `vu.slot` | The user's slot in its workload, from 1 (JMeter's `__threadNum`, k6's `__VU`). It stays the same for every user the slot runs, also with `newUserEachIteration`. Slots running at the same time never share a number, on any worker thread; a slot that ends (after its last user's teardown) frees its number for the next, so numbers stay low and dense. |
| `vu.slotIteration` | The iterations run under this slot number before, from 0, across its new users (k6's `__ITER`). `vu.slot` and `vu.slotIteration` together are unique per iteration of a workload. |
| `vu.testStartedAt` | When the run started, before the test's setup flows: epoch milliseconds, the same for every user. |
| `vu.userStartedAt` | When this user was made. |
| `vu.iterationStartedAt` | When the user's setup or current iteration began; teardown keeps the last iteration's. |
| `vu.flow` | The flow's name. |
| `vu.workload` | The test entry's name, or the flow's when it has none. |

A slot number picks something per concurrent user that must not clash, such as a data row or
a port:

```ts
const row = rows[vu.slot - 1];
const rtpPort = 40000 + 2 * vu.slot;
```

In an open workload each arrival is a slot of one iteration, numbered among the arrivals
running at the same time. The test's setup and teardown flows, and the users of a validation
(`bt validate`, Studio), are slot 1 at slot iteration 0; their `vu.workload` is the flow's name.
A `vu.background` branch sees its user's values from when it started.

A validation run that prints events (`bt validate --format json`, Studio's validation) shows a
flow's input data as `inputs` events, so a recording made from it can put the values back as
variables: `{"type": "inputs", "source", "flowId", "flowName", "transactionId"?, "startMs"}`,
`transactionId` being the transaction open where the flow read it and `startMs` on the clock of
the samples. `source: "variables"` comes as setup and as the iteration start (`phase: "setup" |
"iteration"`) with `values: { name: value }`, every variable the user has then, each cut at 4096
bytes (`truncated: [names]` lists those cut). `source: "data"` comes at each `vu.csv(file,
options)` with `file`, `options` as the flow passed them and `values`, the row. `source:
"secret"` comes the first time a run of the flow reads a secret with `vu.secret(name)`, with
its `name` only. Its `value` is printed only with `bt validate --secret-inputs`, which Studio
passes for its own validations (its "Save as HTTP flow" replaces the value and keeps the events
in memory); do not use it where output is logged or kept, as in CI. Each `vu.sleep` (also the wait between `vu.retry` attempts) shows as
`{"type": "pause", "ms", "waited", "startMs", "transactionId"?, "flowId", "flowName"}`: `ms` is
what the flow asked for (for a range, the value picked), `waited` whether the validation waited
for it (only with think time on). A load run shows none of it.

### Helpers

Besides `vu`, flows have these globals (declared in `packages/breaktest/index.d.ts`, so they
type-check). `atob`, `btoa`, `crypto`, `URL`, `URLSearchParams`, `TextEncoder`, `TextDecoder`,
`structuredClone` and `console` are the standard ones.

- `hash(algorithm, data, encoding?)` and `hmac(algorithm, key, data, encoding?)`: MD5, SHA-1,
  SHA-256, SHA-384, SHA-512; `data` is text or bytes; `encoding` is `"hex"` (default), `"base64"`
  or `"bytes"`.
- `format(date, pattern)` and `parseDate(text, pattern)`: Java pattern letters (`yyyy-MM-dd HH:mm`).
- `cookies` (also `vu.cookies`): `get(name, url?)`, `set({ name, value, domain, path?, secure? })`, `delete({ name, domain, path? })` (the cookie with that name, domain and path, host-only or not), `clear()`.
- `vu.auth`: credentials this user's requests carry, by URL prefix, as JMeter's HTTP Authorization Manager keeps them per thread: `add({ url, username, password, domain?, mechanism? })` (`basic` by default, `digest`, or `ntlm`, which needs the prefix's origin and HTTP/1.1; adding a `url` again replaces it), `remove(url)`, `clear()`. Register once, for example at the start of the flow with values from `vu.vars` or a CSV row; every later request of the user whose URL starts with `url` authenticates with them. A request's own `auth` option comes first, the profile's `http.auth` last. Values are taken when registered.
- `files`: `read(path)`, `lines(path)`, `append(path, text)`, relative to the project.
- `xml.parse(text)`: nodes with `find(xpath)`, `first(xpath)`, `attr(name)`, `text`, `xml`.
- `shared`: `get`, `set`, `remove` text values across all users.
- `fail(message)` stops the flow with an error; `vars` is the older spelling of `vu.vars`.

## Control flow

```ts
// flows/control.ts
import { flow, type VU } from "breaktest";

async function login(vu: VU) {
  await vu.transaction("Login", async () => {
    await vu.post("/api/login", { json: { user: vu.vars.user, password: vu.vars.password } });
  });
}

export default flow({ name: "Control" }, async (vu) => {
  await login(vu);

  // A transaction groups requests; its time and verdict are reported as one sample.
  const total = await vu.transaction("Browse", async () => {
    const page = await vu.get("/api/products", { extract: { n: { jsonpath: "$.total" } } });
    return Number(page.extracted.n ?? 0);
  });

  // vu.sleep pauses; during `bt validate` it is skipped, as are the waits of vu.retry
  // (unless --think-time). Pacing applies only to load runs.
  await vu.sleep("2s");
  await vu.sleep({ random: { min: vu.vars.thinkMin, max: vu.vars.thinkMax } });
  await vu.sleep({ gaussian: { min: "1s", max: "5s" } });

  // Requests written directly in the array run in parallel; the block starts them.
  const [home, cart] = await vu.parallel([
    vu.get("/api/home"),
    vu.get("/api/cart"),
  ], { concurrency: 6 });
  logs.info(`home ${home.status}, cart ${cart.status}, products ${total}`);

  // A branch with several steps is a callback.
  await vu.parallel([
    async () => {
      await vu.get("/api/a");
      await vu.get("/api/b");
    },
    () => vu.get("/api/c"),
  ]);

  // retry: extra attempts after a failed request or check.
  const result = await vu.retry({ times: 2, wait: "1s", backoff: 2 }, async () => {
    return vu.get("/api/flaky", { check: { status: 200 } });
  });
  if (!result.ok) logs.warn(result.error.message);

  if (total === 0) vu.stop("iteration");
});
```

- `vu.parallel(branches, { concurrency })` resolves to the results in input order. A branch is a
  callback, or a request written directly in the array literal (the loader turns that into the
  callback, so it is started by the block and counts against `concurrency`). A request made
  *before* and passed in has already started: it is awaited with the block, outside the limit.
- `vu.retry({ times, wait, backoff, report })` resolves to `{ ok: true, value }` or
  `{ ok: false, error }`; `times` is the number of extra attempts.
- `vu.stop("iteration" | "user" | "test")` ends the iteration, the user or the test.
- The flow's `onError` is `"stop"` (default: a failed check or a transport error ends the iteration),
  `"continue"`, `"stopUser"` or `"stopTest"`; `bt run --on-error` overrides it for one run.
- Plain `if`, `for`, `while`, `try` and helper functions work. `Promise.all()` is ordinary
  JavaScript composition: use `vu.parallel` for concurrency the engine owns. `logs.info(...)`, `logs.warn(...)`, and `logs.error(...)`
  write to the engine log from a flow.
- An error the flow throws (a `TypeError`, a Playwright `TimeoutError`, `throw new Error(...)`)
  fails the transactions it was thrown in and is written to the log with the place in the
  project's sources it was thrown at, as its last line: `TypeError: Cannot read properties of
  undefined (reading 'id')` and then `    at flows/checkout.ts:12`. The place is the first stack
  frame in the project's own modules, so an error inside `breaktest` or Playwright names the
  line of the flow that called it.

### Background work

`vu.background(options, body)` starts work that runs next to the flow and does not wait for it.
`key` identifies it within the flow (starting it again while it runs applies `ifRunning`:
`"skip" | "restart" | "wait"`), `onIterationEnd` says what happens when the iteration ends
(`"stop" | "cancel" | "wait" | "keep"`). The handle has `stop()` and `join()`.

```ts
// flows/background.ts
import { flow } from "breaktest";

export default flow({ name: "Background" }, async (vu) => {
  const heartbeat = await vu.background({ key: "heartbeat", onIterationEnd: "stop", ifRunning: "skip" }, async (bg) => {
    for (let i = 0; i < 3; i++) {
      await bg.get("/api/ping", { name: "Ping" });
      await bg.sleep("5s");
    }
  });
  await vu.get("/api/work");
  await heartbeat.join();
});
```

### Setup, teardown and shared flows

A flow's options accept `setup` and `teardown` functions run once per user, and `state`. A test's
`setup` and `teardown` list flows that run before and after its workloads. Code shared by flows is
any module; a helper that takes the `VU` (typed with `type VU` from `breaktest`) is a shared
transaction, like `login` above.

## Browser flows

Requests sent with `vu.get` and its relatives have no browser behind them: no cache, no
JavaScript, no embedded resources. A **browser flow** drives a real browser instead. `await vu.page()`
returns the user's own Playwright `Page` (the Playwright 1.65.1 API), and the flow uses it as it
would in a Playwright script: `goto`, locators, `fill`, `click`, `waitForURL`. Around it,
`vu.transaction` times a step and `vu.sleep` is the think time. Playwright's own waits are
never skipped in a validation; `vu.sleep` is.

```ts
// flows/browse-shop.ts
import { flow } from "breaktest";

export default flow({ name: "Browse shop" }, async (vu) => {
  const page = await vu.page();

  await vu.transaction("Open shop", async () => {
    await page.goto("/");
    await page.getByRole("heading", { name: "Products" }).waitFor();
  });
  await vu.sleep({ random: { min: "1s", max: "3s" } });

  await vu.transaction("Search", async () => {
    await page.getByPlaceholder("Search").fill("coffee");
    await page.getByRole("button", { name: "Search" }).click();
    await page.waitForURL("**/search?q=coffee");
  });
  await vu.sleep("2s");

  await vu.transaction("Product page", async () => {
    await page.getByRole("link", { name: "Coffee beans" }).first().click();
    await page.getByRole("button", { name: "Add to cart" }).waitFor();
  });
});
```

```ts
// breaktest.config.ts
import { defineProject, env } from "breaktest";
import browseShop from "./flows/browse-shop";

export default defineProject({
  name: "Shop in a browser",
  profiles: {
    acc: {
      default: true,
      http: { baseUrl: env("BASE_URL", "https://shop.acc.example") },
      browser: {
        viewport: { width: 1280, height: 720 },
        navigationTimeout: "30s",
        screenshots: { type: "webp", quality: 85 },
        context: { locale: "en-US" },
      },
    },
  },
  tests: {
    smoke: { duration: "5m", flows: [{ flow: browseShop, loops: 1 }] },
    load: {
      duration: "10m",
      flows: [{ flow: browseShop, stages: [{ users: 5, ramp: "1m", hold: "5m" }], pacing: "30s" }],
    },
  },
});
```

An error thrown inside a transaction fails it, like a failed request; a failed transaction that
used the browser keeps its error, the page's URL and a screenshot of the page (see [Failed
transactions and screenshots](#failed-transactions-and-screenshots)). Every request the browser
sends over the network is a request sample in the transaction it started in (see [Browser requests](#browser-requests)).
The maintained example is [`examples/browser`](../examples/browser).

### Converting k6 browser scripts

`bt import-k6 script.js --out my-test` (or **k6 script** in Studio's import) converts a k6
browser script into a project whose flows drive the browser as the script did. The conversion
is source to source: the script's constants, helper functions, values (URLs, user names,
passwords, headers) and comments stay as written, and only what differs is rewritten. k6's
browser API is modelled on Playwright's, so page, locator, frame, keyboard, mouse and context
calls pass through to the user's Playwright `Page`.

| k6 | bt |
|---|---|
| `export default async function` / a scenario's `exec` function | `flow({ name, onError: "continue" }, async (vu) => …)` |
| `browser.newContext(options)` + `context.newPage()`, `browser.newPage()` (the first, once per iteration) | `await vu.browserContext()`, `await vu.page()`; literal options in the flow's `overrides.browser` (`viewport`; `locale`, `timezoneID` → `timezoneId`, `userAgent`, `extraHTTPHeaders`, … under `context`); computed `extraHTTPHeaders`, `geolocation`, `permissions`, `offline`, `httpCredentials` set on the context in code (`context.setExtraHTTPHeaders(…)`), a computed `viewport` with `page.setViewportSize` |
| more contexts, or options bt's settings cannot hold (a computed `locale`, `screen`) | `(await vu.browser()).newContext(options)`, kept with its `close()` |
| `page.close()`, `context.close()` of those | left out; a `try { … } finally { }` that only closed them becomes its block |
| `page.setDefaultTimeout(ms)` / `setDefaultNavigationTimeout(ms)` before the page is used | `overrides.browser.timeout` / `navigationTimeout` |
| `group(name, fn)` | `await vu.transaction(name, async () => …)` |
| `sleep(2)`, `sleep(Math.random() * 3)` | `await vu.sleep("2s")`, ``await vu.sleep(`${Math.random() * 3}s`)`` |
| `check(value, { name: fn })` (k6 or k6-utils) | `await check(vu, value, …)`, a helper in the file: each condition is a sample named after it, a false one fails its transaction and the flow goes on |
| `fail(message)` | `throw new Error(message)` |
| `http.get/post/put/patch/del/request` | `await vu.get/post/put/patch/delete/request(url, { body, headers, name, timeout })`: recorded requests; `res.body` → `res.text()`, `res.json('a.b')` → `res.json<any>()?.a?.b`, `res.headers[n]` → `res.header(n)`, `res.url` → `res.request.url` |
| response cookies collected and given to `context.addCookies(…)`, also into a `Map` passed through helpers to one that fills it, with an emptiness check | `await vu.cookiesToBrowser()` (see [Signing in over HTTP](#signing-in-over-http)): the collecting helper and its calls go, the collection is no longer passed through the helpers, and `if (cookies.size === 0)` tests the number copied; any other read of a response's `cookies` (or another k6-only response field) is a TODO and a warning |
| `page.waitForFunction(fn, options, arg)` | `page.waitForFunction(fn, arg, options)` |
| `screenshot({ path })` | `screenshot()`: bt writes no files (reported) |
| `context.cookies(a, b)` | `context.cookies([a, b])` |
| `options.scenarios` | one test in `breaktest.config.ts` with a workload per scenario: `per-vu-iterations` → `loops` and users, `constant-vus` → users for the duration, `ramping-vus` → stages, `shared-iterations` → `maxIterations` across multiple users (or `loops` for one user), `constant-arrival-rate` / `ramping-arrival-rate` → open model; `startTime` → a first stage without users |
| `page.throttleNetwork({ latency, download, upload })`, `page.throttleNetwork(networkProfiles['Slow 3G' \| 'Fast 3G' \| 'No Throttling'])` | `await vu.browserNetwork(…)` (see [Network throttling](#network-throttling)): `{ latency: "<ms>ms", downloadKbps, uploadKbps }` with bytes/s × 8 / 1000, a 0 or -1 left out; the profiles as `"3g"`, `"slow4g"` (k6's "Fast 3G" is DevTools' Slow 4G) and `"none"`. It throttles all the user's pages, not one; a computed argument is a TODO |
| `options.blockHostnames` | `overrides.browser.block`: `*.name` as it is; a name without `*`, which k6 matches as that host only, as the URL globs `*://name/**` and `*://name:*/**` (a bt host pattern would match its subdomains too) |
| `thresholds` on `http_req_duration`, `browser_http_req_duration`, `*_req_failed`, `group_duration{group:::name}` | the test's `thresholds` (they cover every request sample, the browser's too) |
| `__ENV.NAME \|\| 'x'`, `__VU`, `__ITER` | `env("NAME", 'x')`, `vu.slot`, `vu.slotIteration` |
| `randomIntBetween`, `randomItem` (k6-utils) | the same functions, written in the file |

What has no faithful equivalent is left in the output as a `TODO(bt import)` comment with the
original code and reported: `expect` from k6-testing, `page.throttleCPU`,
`emulateVisionDeficiency`, `page.on('metric')`, `browser.userAgent()`, other k6 modules
(`k6/execution`, `k6/metrics`, `k6/data`), executors and options without a bt counterpart, and a
cookie hand-over in a shape the converter does not recognise. The report (stderr, or `report`
in `--format json`; Studio lists it after the import) gives each construct with its line in the
script: `info` for what converted with a note, `warning` for what is a TODO or behaves
differently (a screenshot no longer saved, an async condition the k6 check did not wait for,
module state that bt's users share). Helpers that send
requests or sleep take the user as their first parameter (`vu: VU`), and the few annotations
TypeScript needs (`: any` on parameters, `json<any>()`) are counted in the report; a script
with no TODOs passes `bt check` and `bt check --typecheck`.

### Converting Playwright tests

`bt import-playwright <spec|folder> --out my-test` converts Playwright tests
(`@playwright/test`) into a project of browser flows: a spec file, a folder of them, or its
`playwright.config.ts`. In Studio, **Playwright test** in the import adds the tests of a spec,
chosen as a file or pasted, to the open project. The conversion is source to source, as for k6:
the script's code, values (URLs, user names, passwords) and comments stay as written, and page,
locator, frame, keyboard and mouse calls are Playwright's on the user's own page.

| Playwright | bt |
|---|---|
| `test(title, async ({ page, context, browser }) => …)` | `export const <name> = flow({ name }, async (vu) => …)` in `flows/<spec>.ts`, with `const page = await vu.page()` (`vu.browserContext()`, `vu.browser()`); the name is the title after those of its `describe` blocks (`Shop › checkout`) |
| `test.describe(…)`, `.serial`, `.parallel` | flattened into the flows' names; code of the block moves to the module |
| `test.beforeEach` / `afterEach` | the start / end of each flow in their scope |
| `test.beforeAll` / `afterAll` | the flow's `setup` / `teardown` (once per user, not per worker) |
| `test.use({ … })`, the configuration's `use` | the flows' `overrides.browser` / the profile: `viewport`, `actionTimeout` → `timeout`, `navigationTimeout`, `baseURL` (`http.baseUrl` in a profile), `locale`, `userAgent`, `extraHTTPHeaders`, … under `context` |
| `test.step(name, fn)` | `await vu.transaction(name, fn)` |
| `expect(…)` from `@playwright/test` | the same `expect(…)`, imported from `breaktest` (see [Assertions with expect](#assertions-with-expect)); `expect.soft` fails like any assertion |
| `request.post(url, { data })`, `page.request` / `context.request` | `await vu.post(url, { json })` (recorded); after a request of the page's or context's client, `await vu.cookiesToBrowser()`, as that client shares the context's cookies; `params` → `query`, `form` → `body: { form }`, `response.ok()` / `status()` → `response.ok` / `status` |
| `page.close()`, `context.close()` of the fixtures | left out: bt closes them |
| `process.env.NAME ?? 'x'` | `env("NAME", 'x')` |
| `import { type Page } from '@playwright/test'` in page objects | `type Page = Playwright.Page`, with `import type { Playwright } from "breaktest"` |
| `projects` | a profile and a test per project; a project others depend on (a setup project) runs as their test's `setup` |
| `workers`, `retries`, `reporter`, `trace`, `video`, `headless` | left out: each test runs every flow once with one user; set users, loops and duration for a load test |

A folder is converted whole, with the modules its specs import (page objects, helpers) under
`flows/` at the same relative paths. What has no counterpart is left as a `TODO(bt import)`
comment with the original code and reported: snapshot assertions (`toHaveScreenshot`, `toMatchAriaSnapshot`),
`expect.poll` and `toPass`, `test.extend` fixtures, tests made in a loop, `TestInfo`,
`storageState` and `screenshot({ path })`, and npm or Node imports. The report (stderr, or
`report` in `--format json`) gives each with its file and line.

### Assertions with expect

`import { expect } from "breaktest"` is Playwright's `expect`. Its web-first assertions on a
locator or a page are Playwright's own: bt sends them to the browser as Playwright does, which
retries each until it holds or its timeout ends (5 s; `{ timeout }` per assertion, or
`expect.configure({ timeout })`), with Playwright's text matching (whitespace normalised,
`ignoreCase`, an array of texts for a list of elements). Assertions on any other value check once.
A failed assertion throws an error that says what was expected and what the page had, and fails
its transaction as any thrown error does (`onError` decides what follows).

```ts
await expect(page.getByTestId("todo-title")).toHaveText(["Buy milk", "Write tests"]);
await expect(page.getByRole("heading", { name: "Your account" })).toBeVisible();
await expect(page.locator(".spinner")).not.toBeVisible();
await expect(page).toHaveURL(/\/account/);
expect(response.status).toBe(200);
```

Locators: `toBeAttached`, `toBeChecked`, `toBeDisabled`, `toBeEditable`, `toBeEmpty`,
`toBeEnabled`, `toBeFocused`, `toBeHidden`, `toBeVisible`, `toBeInViewport`, `toContainText`,
`toHaveText`, `toHaveAttribute`, `toHaveClass`, `toContainClass`, `toHaveCount`, `toHaveCSS`,
`toHaveId`, `toHaveJSProperty`, `toHaveRole`, `toHaveAccessibleName`,
`toHaveAccessibleDescription`, `toHaveAccessibleErrorMessage`, `toHaveValue`, `toHaveValues`.
Pages: `toHaveTitle`, `toHaveURL` (a relative URL against the context's `baseURL`). Values:
`toBe`, `toEqual`, `toStrictEqual`, `toMatchObject`, `toBeTruthy`, `toBeFalsy`, `toBeNull`,
`toBeUndefined`, `toBeDefined`, `toBeNaN`, `toBeGreaterThan(OrEqual)`, `toBeLessThan(OrEqual)`,
`toBeCloseTo`, `toBeInstanceOf`, `toContain`, `toContainEqual`, `toHaveLength`,
`toHaveProperty`, `toMatch`, `toThrow`, and `toBeOK` on a response (Playwright's API client's
or bt's own); `.not`, `.resolves` and `.rejects` as in Playwright. Not in bt: screenshot and
snapshot comparisons, `expect.poll` and `toPass`; `expect.soft` fails like any assertion, as bt
has no soft assertions.

### Running a browser flow

Install the browser once, then validate and run as any other project:

```sh
bt browser install
bt validate my-test
bt run my-test --test load
```

With the installers ([Installing](INSTALL.md)) browser support is a choice during
installation (on Linux, `sudo bt browser install --system` or Studio's **Install browser
support** afterwards), and everything but Chromium ships with `bt`: Node.js and the pinned
`playwright-core`, so `bt browser install` downloads only the browsers. `--system` installs
them for all users of the machine (`/Library/Application Support/BreakTest/browser`,
`%ProgramData%\BreakTest\browser`, `/opt/breaktest/browser`; needs `sudo` or an administrator
terminal); bt looks in `BT_BROWSER_DIR`, else `~/.bt/browser` when it has an install, else the
machine-wide folder.

A `bt` built from source has no runtime beside it. Its `bt browser install` needs
[Node.js](https://nodejs.org) (the version `playwright-core` asks for, 18 or later): bt finds
it through `BT_NODE`, else as `node` on `PATH` (an installed `bt` prefers the Node beside it
to `PATH`). It downloads
`playwright-core` 1.65.1 from the npm registry, checks it against the checksum bt carries, and
runs Playwright's own installer for Chromium's headless shell and full Chromium. Everything goes
into `~/.bt/browser` (`BT_BROWSER_DIR` points elsewhere): `playwright-1.65.1/package` with
`installed.json`, and the browsers in `ms-playwright`, about 600 MB on macOS.
`--headless-only` leaves out full Chromium, which is about 380 MB of that. Running it again repairs a
partial install; to remove it, delete the folder. `bt browser status` shows what is installed,
the Node found and where each part comes from (`bundled`, `user`, `system`), and starts a
browser once to check that a run would work.

For a run or a validation with a browser flow, bt starts the browsers itself before any user
starts, and stops them when the run ends. Each browser is a Node process running Playwright's
`launchServer` on the loopback address. Headless runs use Chromium's headless shell; `--headed`
shows the browser's window, with full Chromium. A run starts one browser for every
`--users-per-browser` users (default 50) at the peak of its browser workloads, and users take
the browsers in turn; a validation starts one. An open workload without `maxUsers` gets one
browser, with a warning. What is missing is reported before any user starts, with the fix:
Node not found, the browser not installed, full Chromium missing for `--headed`, or the
browser failing to start, with Playwright's own message (on Linux, often missing system
libraries, which bt does not install). `bt check` runs nothing and needs no install.

A browser server elsewhere, on another machine or in a container, is given with
`--browser-endpoint` or `BT_BROWSER_ENDPOINT`; bt then starts nothing. `bt browser serve`
runs the same browser servers there and prints their endpoints (`--count`, `--headed`,
`--host 0.0.0.0` to accept other machines, `--port`), until Ctrl+C or the end of its standard
input. Any Playwright browser server of the same major and minor version (1.65) works too.

```sh
bt browser serve --host 0.0.0.0 --port 9300 --count 2     # on the browser machine
bt run my-test --test load --browser-endpoint ws://browsers:9300/ID1,ws://browsers:9301/ID2
```

Repeat the option or give a comma list for several servers: users take the endpoints in turn.
Before any user starts, bt connects to every endpoint and reports one that cannot be reached
or whose Playwright version differs. The browser accepts any certificate, like bt's own
requests, unless `--verify-tls` or the profile's `http.verifyCertificates` asks for checks (a
context's own `ignoreHTTPSErrors` wins). What a browser server must be, what a load generator or container image needs, how
many browsers to plan for and what a browser run writes are in
[Browser servers](BROWSER-SERVERS.md).

A flow is a browser flow when its module, or a module it imports, calls `page`, `browserContext`,
`browser`, `cookiesToBrowser`, `cookiesFromBrowser` or `browserNetwork` on its `vu`. The flow option `browser: true` or `false` overrides what is found, for
code the check cannot see through. In a run without any browser flow, `vu.page()` rejects with a
`TypeError` that names the option.

### Pausing a validation

`bt validate --control` reads control lines on its standard input: `stop`, `pause` and `resume`. Studio's **Pause** button (F8) sends them; with
**Show browser** (`--headed`) you can then look at the page or act in the browser window by hand,
and **Resume** goes on from there.

- **Where it holds.** A paused flow goes on to its next step and holds there: the start of a
  `vu.transaction`, a `vu.sleep`, or the next message its Playwright client would send to the
  browser (bt's own DevTools calls, such as fetching a response body, included). What was
  already under way completes: a request in flight finishes and is recorded, a Playwright call
  already sent (a `goto` loading its page) runs to its end in the browser, and the flow holds
  at its next call. Nothing is cancelled, and Playwright's timeouts, which run in the browser
  server once a call is sent, never see the pause.
- **Time.** The time a flow held is no part of the transactions open around it, and the
  client's own clock stands still meanwhile, so its timers (waits for an event, the 2 s a body
  may take) do not run out during a pause. A transaction's bar on Studio's waterfall can show
  the gap; its duration does not include it.
- **Events.** `{"type": "paused"}` and `{"type": "resumed"}` say that the validation took the
  line; `{"type": "held", "at": "transaction" | "sleep" | "browser", "name", "flowId",
  "flowName"}` says where a flow holds: before the named transaction, before a sleep, or before
  the named browser call (Playwright's method, or the DevTools method).
- **Stop** while paused stops the validation as at any other time.

### Filmstrip

`bt validate --filmstrip` (Studio's **Filmstrip** option in the validation toolbar, off by
default) also captures what each page of a browser flow shows as the flow runs. Studio draws it
as a filmstrip along each transaction's waterfall, on the same time axis as its requests:
pointing at the strip, or at any request's bar, shows the page as it was at that moment, with a
line across the waterfall at that time. Expand a transaction to see its strip.

- **What is captured.** Chromium's screencast of the page (`Page.startScreencast` on the page's
  own DevTools session) sends a frame each time the page presents a new one, and nothing while
  it shows the same. Frames are JPEGs (quality 60) scaled to fit 480 × 480 pixels. At most one is
  kept per 100 ms: the first that comes, then the last of those that came meanwhile, so what a
  page settles on is always there. A frame identical to the one before is left out. A flow's
  pages give at most 600 frames in all; after that one marker says the rest are not shown.
- **Time.** Each frame carries when the browser presented it, on the browser's wall clock, the
  clock its requests' times are taken on: it is placed on the waterfall where it happened, not
  where bt received it. The capture does not pause the flow; the browser does the work
  between its other tasks. The flow's end waits 250 ms for the frames its last step made the
  pages present, which are still on their way.
- **Pages.** Every page bt records the requests of has its frames: the flow's page, pages of
  contexts the flow makes, and pages a page opens itself (a popup), from when Playwright reports
  them. A page's screencast follows it across navigations, also to another site's process.
  Pointing at the strip shows the frame the flow's pages presented last at that time; one of a
  popup says so (`page 2`).
- **Events.** With `--format json` each frame is `{"type": "filmstripFrame", "page": "p1",
  "image", "width", "height", "startMs", "transactionId", "flowId", "flowName"}` (`image` the JPEG
  in base64), or `{"type": "filmstripFrame", "page", "dropped": true, …}` past the limit. A load
  run never captures frames, and `--filmstrip` has no effect without a browser flow.
- **Studio.** The validation window keeps at most 3000 frames (about 30 MB) of a validation,
  and says so on a strip that was cut. The frames are images of the pages, as each transaction's
  screenshot is: the detached validation window gets them too.
- **Cost.** A frame costs about 15 ms of CPU in all (the browser encodes it, the browser server
  and bt pass it on). Validating a Wikipedia article, a search and a scroll (about 15 frames, 190
  KB in all) used 0.2 s more CPU, bt, Node and Chromium together (+16%), and took 0.2 s longer,
  mostly the wait at the flow's end. The transactions' own times did not change measurably.

### Users and state

bt opens one connection and one browser context per virtual user, with a page in it on the
first `vu.page()`. With the default `newUserEachIteration: true` each iteration is a new user, so
it starts with empty cookies, cache and storage. With `false` the user keeps its context and
page across iterations.

Every new user gets its own context, as a browser that starts fresh, with its own connections
to the site (the browser setting `newUserContext: "new"`, the default). With
`newUserContext: "reset"` a new user instead takes over the connection, context and page of a
user that ended before it on the same worker, reset to a new user's state before its first
browser call. That costs the browser less (measured on a shop journey of five pages: about 11%
less CPU per journey), but the site sees far fewer connections: the reset cannot close the
context's connections to the site, so a new user reuses them (measured: 0.25 instead of 1.2
new connections and TLS handshakes per journey). Use it when the browser's cost matters more
than the server's connection and TLS load. The reset closes the other pages of the context, takes the page to
`about:blank` with an empty history, and clears the context's cookies, its HTTP cache and the
storage of every origin a frame of its pages visited: local and session storage, IndexedDB,
Cache Storage, service workers and file systems. Default timeouts and event listeners the
previous user set on the page and context are gone, and none of that user's requests, page
loads or console messages count for the new user. What the reset does not clear:

- **Connections.** The browser keeps its connections to the site open (and its TLS sessions,
  DNS answers and HTTP/3 discoveries): the new user's first requests can reuse them instead of
  connecting, so connect and TLS times, and the connections the site sees, differ from those of a
  browser that starts fresh.
- **Storage of embedded sites.** A third-party frame's storage that the browser partitions by
  the top-level site is cleared only where it is the frame's own origin's.

Only a user that ended normally (its iteration and teardown ran to their end, not stopped by
the test's end) hands its context on, only to a user whose flow has the same browser settings
(context options, timeouts, `block`, `ignore`, capture and metrics), and only when the reset
can restore it: its connection, context and page are open, the page did not crash, no browser
call is still under way, and the flow did nothing to the context or page that persists past a
reset. That is: `route`, `routeFromHAR`, `routeWebSocket`, `addInitScript`, `exposeBinding`,
`exposeFunction`, `grantPermissions`, `setGeolocation`, `setExtraHTTPHeaders`, `setOffline`,
`setHTTPCredentials` and `newCDPSession` on the context; `addInitScript`, `addLocatorHandler`,
`exposeBinding`, `exposeFunction`, the routes, `setExtraHTTPHeaders`, `setViewportSize`,
`emulateMedia` and `pickLocator` on the page; `clock.*`, `credentials.*`, `tracing.start`,
`debugger.*`, `coverage.*`, `screencast.*` and `request.dispose()`; a `setStorageState` with
credentials; and on `vu.browser()` a context of the flow's own (`newContext`, `newPage`),
`newBrowserCDPSession` or `startTracing`. Such a user's connection closes with it, and the next
user gets a new connection and context. A context that nobody takes over closes when the user
slot, open workload or setup sequence it could go to ends, and at the end of the run: a worker
keeps at most one per such slot. `vu.browserContext()` returns the user's context and `vu.browser()`
the browser it runs in, for more pages (`context.newPage()`) or contexts
(`browser.newContext()`); a context the flow makes itself is the flow's to close.

`vu.page()`, `vu.browserContext()` and `vu.browser()` can be called in the flow body, in the
branches of `vu.parallel` (they share the page), and in setup and teardown. In `vu.background`
they throw a `TypeError`.

### Signing in over HTTP

A user's HTTP client (`vu.get`, `vu.post` and the other requests) and its browser context each
have their own cookies. To sign in with requests and go on in the page, send the login with
`vu.post` and copy the cookies it got into the browser with `await vu.cookiesToBrowser()`: the
login is then an ordinary request sample, with its headers and bodies in a validation, and the
page loads signed in.

```ts
// flows/account.ts
import { flow } from "breaktest";

export default flow({ name: "Account" }, async (vu) => {
  await vu.transaction("Login", async () => {
    await vu.post("/api/login", { json: { user: vu.vars.user, password: vu.vars.password }, check: { status: 200 } });
    await vu.cookiesToBrowser();
  });
  const page = await vu.page();
  await vu.transaction("Account", async () => {
    await page.goto("/account");
    await page.getByRole("heading", { name: "Your account" }).waitFor();
  });
});
```

- **When.** Only when the flow calls it, and each call copies what the HTTP client has at that
  moment. A protocol-only flow never touches the browser. It creates the user's context when
  there is none yet, as `vu.browserContext()` does, and resolves to the number of cookies copied.
- **What.** Every cookie of the user's HTTP client that has not expired, with its attributes as
  the server set them: a cookie with a `Domain` attribute is a domain cookie in the browser too
  (bt writes the domain with the leading dot Playwright needs, so a cookie for `example.com`
  reaches `www.example.com`); one without is host-only, for the host that set it. Path, `Secure`,
  `HttpOnly`, the expiry (`Max-Age` before `Expires`) and `SameSite` go with it (`SameSite=None`
  without `Secure`, which Chromium refuses, goes without its `SameSite`). A cookie set with
  `cookies.set()` is a domain cookie. A cookie already in the context with the same name, domain
  and path is replaced.
- **Users.** Per virtual user. A new user has an empty client and a new or reset context (see
  [Users and state](#users-and-state)); a returning user (`newUserEachIteration: false`) keeps
  both, and a call in a later iteration copies again.

`await vu.cookiesFromBrowser()` copies the other way: the cookies of the user's context (all its
pages) into its HTTP client, for requests after a sign-in in the page. A domain cookie stays one,
a host-only cookie stays host-only, and each replaces the client's cookie of the same name, domain
and path. Both calls make a flow a browser flow, as `vu.page()` does.

Playwright's own API client (`context.request`, `page.request`) is not recorded: the browser
server sends its requests, not the page, so they appear in no result and no validation, and its
cookies are the context's. Use `vu.get` and its relatives for requests that should be measured.

### Browser identity

A headless browser identifies as the regular Chrome it is, as other load tools' browsers do:
pages send the user agent and client hints that the same Chromium build sends headed
(`Chrome/145.0.0.0`, `Sec-CH-UA: "Chromium";v="145", "Not:A-Brand";v="99"`), without the
`HeadlessChrome` marker of the headless shell, and `navigator.userAgent`, `navigator.appVersion`
and `navigator.userAgentData` (with `getHighEntropyValues`) agree. Version, platform and
architecture are the browser's own, read from it once per browser; nothing is fixed in bt. It
holds for every page of the user's context and of contexts from `vu.browser().newContext()`,
from a page's first request, with or without `capture`, and for frames from other sites and
workers. Two exceptions: a page the page opens itself (a popup) has it from when bt attaches to
the page (it reaches the flow only then), so its own document and what loads before that go out
with the headless identity; and a service worker's script is fetched with the headless user
agent, and reads it as its own `navigator.userAgent` (its requests and its
`navigator.userAgentData` are regular Chrome's). `context.request`, Playwright's API client,
sends the same user agent as the pages, and no client hints. `browser: { headlessIdentity:
"headless" }` in a profile or a flow's overrides keeps the browser's own headless identity. A
`context.userAgent` setting, or a `userAgent` given to `newContext()`, replaces both: pages and
`context.request` send that string, and the client hints are what Playwright gives it (headless,
their brands still name `HeadlessChrome`). `--headed` changes nothing: full Chromium reports
regular Chrome by itself. It costs two DevTools calls per page, and the first page of each
browser in a bt worker waits some tens of milliseconds while the values are read.

### Network throttling

`browser: { network }` in a profile (or a flow's overrides) throttles the users' pages as Chrome
DevTools does: one of DevTools' own presets, `"3g"` (2000 ms latency, 400 kbit/s down and up),
`"slow4g"` (562.5 ms, 1440 kbit/s down, 675 kbit/s up) or `"fast4g"` (165 ms, 8100 kbit/s
down, 1350 kbit/s up), `"none"`, or `{ latency, downloadKbps, uploadKbps }` with a duration and
kbit/s as DevTools' custom profiles take them; what the object leaves out is not throttled. A
flow's override replaces the profile's whole, and `"none"` turns it off. A flow sets other
conditions for one user with `vu.browserNetwork()`, which takes the same values:

```ts
await vu.browserNetwork("slow4g"); // may come before vu.page()
const page = await vu.page();
await vu.transaction("Home", () => page.goto("/"));
await vu.browserNetwork({ latency: "150ms", downloadKbps: 1600, uploadKbps: 750 });
await vu.transaction("Search", () => page.goto("/search?q=shoes"));
await vu.browserNetwork("none");
```

It applies at once to every open page of the user, in its own context and in contexts it made
with `vu.browser().newContext()`, and to every page it opens later. A returning user
(`newUserEachIteration: false`) keeps it across its iterations; a new user starts from the
setting again, also one that takes over a context (`newUserContext: "reset"`). A value the
setting would not take rejects with the same message `bt check` gives.

Each page is throttled through its own DevTools session, so users sharing a browser are
throttled apart (`Network.emulateNetworkConditionsByRule`, and `navigator.connection` and
`navigator.onLine` agree; an older Chromium at `--browser-endpoint` gets the deprecated
`Network.emulateNetworkConditions`). A popup is throttled from when bt attaches to it, as for
the identity, and so are the service workers, shared workers and out-of-process frames of a page,
which Chromium does not throttle with the page. `context.setOffline()` and the context's
`offline` option still work on a throttled page: bt sends them with its own conditions.

The latency delays each response at the browser: the server receives the request at once and
the page sees the answer later. The upload limit slows what reaches the server; the download
limit reaches the server only as TCP backpressure on large responses. Request samples, page
metrics and transactions show the times the throttled page sees (a request takes at least the
latency), not what the server spent. It does not throttle `context.request` or `vu.get` and its
relatives, which do not go through the page.

### Browser requests

Every request a page of the user sends over the network is an ordinary request sample, so
summaries, CSV, the results store, thresholds and Studio treat it like one sent with `vu.get`.
Only such requests are samples, in a run and in a validation alike:

- **Name.** `METHOD path` for the origin of the page's main document (`GET /shop.css`),
  `METHOD host/path` for another origin (`GET cdn.example.com/app.js`), never with the query.
  The page's origin is its main document's, from the moment that document is requested; a
  request sent with `vu.get` is named after its path alone. One redirect hop is one sample.
- **Timing.** From the moment Chromium's network stack takes the request (time the page queued
  it before that is not part of it) to its last byte, with DNS, connect, TLS, send/wait and
  receive as Studio's phase bar shows them, whether the connection was reused, the HTTP version
  (`HTTP/1.1`, `HTTP/2`, `HTTP/3`), the TLS version and the server's address. Received bytes are
  what came over the wire; sent bytes are an estimate (request line, headers and body as
  HTTP/1.1 would send them).
- **Transaction.** The transaction open when the request started: with transactions open in
  several `vu.parallel` branches, the one that encloses them all; outside any transaction, none.
  A request that finishes after its transaction ended (an image still loading when `goto`
  returned) is still that transaction's, by name; it adds nothing to the transaction's time.
- **Not samples.** A resource Chromium takes from its memory, disk or prefetch cache, or that a
  service worker answers, without sending a request: it is no request, so it appears nowhere,
  in a run or in a validation. Nor are `data:` and `blob:` URLs, requests cancelled, aborted
  or blocked by DevTools before any response, and what the flow blocks or ignores (see
  [Blocking and ignoring requests](#blocking-and-ignoring-requests)). A service worker's own requests run in the worker, which bt does
  not follow, so they are not seen either.
- **Revalidations are samples.** A cached resource the browser revalidates (`If-None-Match`,
  `If-Modified-Since`) went over the wire: the server's `304 Not Modified` is a successful
  sample with its own timing, the bytes that crossed the wire (headers only) and the request
  and response headers of that exchange, also where Chromium presents the cached response with
  status 200. A 304 has no body, and the inspector says so instead of showing the cached copy.
  The background request of `stale-while-revalidate` is one too, in the transaction open when
  it starts; the copy the page used meanwhile is not. A range Chromium completes over the
  network from a partly cached resource is a sample with what it fetched.
- **Failures.** A status of 400 or more, or a network error (`net::ERR_FAILED`, a refused
  connection), fails the sample: it keeps its true status and error, counts as a failed request
  in request statistics and error charts, and shows as such on the validation's waterfall. A
  request the browser cancelled (`net::ERR_ABORTED`, the page navigated away) or bt blocked is
  no sample and no error. A failed request of the browser, the page's main document included,
  never fails its transaction, its `vu.retry` attempt, the iteration or a validation, and the
  flow's `onError` does not apply to it: a browser flow fails only by what it throws (a locator,
  `waitFor`, navigation or check that times out or fails, an explicit `throw`). Error-rate
  thresholds count failed browser requests.

  **Navigation timeouts.** If Playwright times out waiting for a navigation, bt records the
  outstanding main document as a failed request, including when Chromium just cancelled it.
  This covers the calls that navigate (`goto`, `reload`, a click) and those that wait for a
  navigation (`waitForURL`, `waitForLoadState`, `waitForNavigation`), also in parallel branches.
  A URL-filtered wait only fails a matching main document. Other requests keep their own
  network results. For a predicate, bt only attributes a timeout to a URL the predicate
  already accepted. It never calls the predicate again for diagnostics.
  After a redirect the failed request is the destination. Its duration starts at that hop.
  The request keeps available headers and any response status, headers and byte counts
  already received. A timeout before the response has no HTTP status or response body.
  A completed document is never counted again if the page is still waiting for a resource.

  **Fail a transaction on HTTP errors.** If the homepage returns HTTP 503, `page.goto`
  can still complete successfully. To fail the transaction on a 4xx or 5xx response,
  check the final response after redirects and throw inside the transaction.

  ```ts
  const page = await vu.page();
  await vu.transaction("Homepage", async () => {
    const response = await page.goto("/");
    if (response && response.status() >= 400) {
      throw new Error(`Homepage returned HTTP ${response.status()}`);
    }
  });
  ```

  This checks only the main document. A 503 from an image or script still counts as a
  failed request without failing this transaction.
- **Expected HTTP errors.** Register a URL, or a URL pattern, and a status on the virtual user.
  Omit the method to match any HTTP method, or supply one to narrow the rule. The rule applies across its browser pages, transactions and iterations
  until removed or the user ends.

  ```ts
  const refresh401 = { method: "POST", url: "https://api.example.com/auth/refresh", status: 401 };
  vu.allowedBrowserErrors.add(refresh401);
  try {
    await vu.transaction("Homepage", () => page.goto("/"));
  } finally {
    vu.allowedBrowserErrors.remove(refresh401);
  }
  ```

  The `url` is an exact URL when it is an absolute HTTP(S) URL without `*`: it matches that
  URL only, query included. Anything else is a URL pattern of the same language as
  `browser.block` and `browser.ignore`, checked when the rule is added:

  | `url` | Matches |
  |---|---|
  | `"https://api.example.com/auth/refresh"` | that URL, without a query |
  | `"api.example.com"` | every request to that host and its subdomains, any scheme and port |
  | `"*.example.com"` | only the subdomains of `example.com` |
  | `"api.example.com/v1/**"` | everything under `/v1/` on that host, over HTTP or HTTPS |
  | `"https://api.example.com/auth/*"` | one path segment under `/auth/`, without a query |
  | `"api.example.com/search?**"` | `/search` with any query |
  | `"**/collect?**"` | `/collect` with a query, on any host |

  `*` matches any characters but `/`, `**` any characters, and `?` is itself. An invalid
  pattern throws a `TypeError` that says why.

  Each request uses the rules in effect when it starts. A matching response keeps its status,
  timing and bytes and counts as successful. For transport failures, supply the exact Chromium
  error code, for example `{ url, networkError: "net::ERR_CONNECTION_RESET" }`. An optional
  `method` narrows a network rule. The browser still reports the failed fetch to the page
  and console. To allow every request error at a URL, or at every URL a pattern matches, use
  `vu.allowedBrowserErrors.add({ url })`. Studio also skips network error console entries
  for those URLs while the URL-only rule is active. Rules whose URLs both match a request
  all apply to it. Remove a rule with
  `vu.allowedBrowserErrors.remove({ url })`. Adding a duplicate or
  removing an absent rule returns `false`.

  In **Design → UI**, right-click a flow or step and open **Browser errors**. Choose **Allow browser errors** to register a rule or **Remove browser allowance** to stop applying it at that point. Set the URL or URL pattern and, optionally, the method and either an HTTP status or a Chromium network error.

  In Studio validation, right-click a browser request or a network entry in the browser console
  to add a rule to the flow. Choose the HTTP status on a request to allow only that status, or
  allow all errors for the exact URL, for its domain (`api.example.com`) or for its path
  (`api.example.com/v1/items`, with `?**` when the request had a query). Studio inserts the registration before the owning
  transaction. If it cannot identify the transaction, choose the step to insert it before.
  The editor supports Undo, and the next validation uses the edited flow.

  The same menu blocks a request from the next validation: **Block domain** adds its host and
  **Block request path** its path (as above) to `browser.block`: to the flow's
  `overrides.browser.block` when the flow has one (it replaces the profile's list), else to the
  list of the profile the flow validates with, in `breaktest.config.ts`.
- **Why it failed.** The error is Chromium's code, then after ` · ` what explains it, in a
  line that is the same for every request it hits (so a run groups them; the URL is the
  sample's, not part of the error):
  - a response CORS refused: `net::ERR_FAILED · CORS: MissingAllowOriginHeader: the response
    has no Access-Control-Allow-Origin header`; with the parameter that failed and the
    preflight's answer when one was sent: `net::ERR_FAILED · CORS:
    HeaderDisallowedByPreflightResponse (x-custom): the preflight does not allow this request
    header (Access-Control-Allow-Headers) · preflight OPTIONS 204`. A response that arrived
    and was refused keeps its status and headers (a `403` without CORS headers shows as
    `403`); the browser keeps no body of it. Chromium reports such a refusal to the page only
    as `net::ERR_FAILED` ("Failed to fetch"): its explanation is in the browser console,
    which a validation shows;
  - a request the page's own policies blocked (CSP, mixed content, CORP, COEP): `… · blocked:
    csp, by the page's Content-Security-Policy`. It is a failed sample, unlike what bt blocks;
  - no connection: `net::ERR_CONNECTION_REFUSED · no connection to 127.0.0.1:8080 (IPv4)`
    (also `ERR_ADDRESS_UNREACHABLE`, `ERR_CONNECTION_TIMED_OUT`, `ERR_CONNECTION_FAILED`); a
    name that did not resolve: `net::ERR_NAME_NOT_RESOLVED · shop.test did not resolve`.
    Chromium gives a specific code for these, never a bare `net::ERR_FAILED`. It reports the
    server's address only with a response: Studio shows it under Source → destination with
    its family (`203.0.113.5:443 (IPv4)`, `[2001:db8::1]:443 (IPv6)`), and says when there is
    none.

  A run's error charts group these as `CORS`, `Blocked`, `DNS`, `Connection timeout`, `TLS`
  and `Transport error`, or by the status a refused response had (`HTTP 403`).
- **Inspection.** A validation run shows each request's headers, its request body and its
  response body (text whole, an image as an image, other binaries noted with their size).
  In a local Studio run, click **Failed requests** to inspect the latest 20 errors.
  Saved results keep failure headers by default. They also keep up to 64 KiB of text
  per failed response. Bodies can contain sensitive data: to leave them out, clear
  **Save failed response bodies** in the test's settings (`saveFailedResponseBodies: false`),
  or pass `--db-response-bodies=false` to `bt run` for one run.
  A body is fetched from Chromium after the request finished: it never counts toward a
  transaction's time, and a transaction (and the flow) waits at most 2 s for the bodies of its
  requests before it is recorded. A body Chromium no longer has (the page navigated away) is
  shown as unavailable. A successful request in a run fetches nothing.
- **Identity.** In a validation run's events each browser request also says which request it
  is: `requestId`, unique per hop within the run (`p<page>:<Chromium's id>` for the first hop,
  `…:<n>` for the nth hop after a redirect), `redirectedFrom` (the `requestId` of the hop it
  followed, on a redirect's later hop), and `initiator`, when the page sent it:
  `{ type: "parser", url }` (the document or stylesheet that referenced it),
  `{ type: "script", url }` (the script at the top of the stack that sent it, through async
  parents), `{ type: "preflight", requestId }` (a CORS preflight, with the hop it is for), or
  Chromium's other types (`preload`, `SignedExchange`) with their `url`; `url` is left out when
  Chromium names none. A navigation the flow makes has no `initiator`. `cookies` lists the
  cookies Chromium sent with it (`requestWillBeSentExtraInfo`, those it did not leave out):
  `[{ name, domain, path, httpOnly, secure, sameSite?, session }]`, without values (the
  `Cookie` header has them); `[]` when Chromium reported sending none, absent when it did not
  report. `cookiesBlocked` lists those it had for the request but withheld:
  `[{ name, domain, path, reasons }]` (Chromium's `blockedReasons`, such as `SameSiteStrict`),
  no values; `[]` for none. A run adds none of this.
- **WebSockets.** A WebSocket a page opens is a request sample for its handshake, in a run and
  in a validation: `resourceType: "websocket"`, `GET` and the `ws://`/`wss://` URL, named as
  other requests, in the transaction open when the page created it, from the handshake's
  request to its response (status 101). A handshake answered otherwise, or ended by an error or
  a close first, is a failed sample with that status or Chromium's message. Chromium reports no
  HTTP version, address or phases for it. `ignore` patterns leave a socket out; `block`
  patterns do not stop one. A validation run's events also show its messages, in the
  transaction open when each came: `{"type": "webSocketFrame", "requestId", "direction":
  "sent" | "received", "opcode": 1 | 2, "data", "size", "truncated"?, "startMs",
  "transactionId"?, "flowId", "flowName"}`, `data` the text of a text message or the base64 of
  a binary one, cut at 64 KiB (`truncated: true`; `size` is the message's bytes); ping, pong
  and close frames are left out. After 2000 messages a socket shows one more event with
  `dropped: true` and no data, then none. `{"type": "webSocketClosed", "requestId", …}` comes
  when the socket or its page closes. A run follows no message.
- **Console.** A validation also shows the browser console of each transaction: what its
  pages logged (`console.*`, with its level, text and source line), their uncaught errors, and
  what Chromium logged about them (`Access to fetch at … has been blocked by CORS policy: …`,
  `Failed to load resource: net::ERR_…`), each in the transaction open when it came, with its
  time. A line is cut at 2,000 characters; a transaction shows its first 200 lines and then
  how many more there were. Studio marks a transaction whose pages logged errors or warnings
  with their count, lists the lines in its Console tab, shows the errors of a failed
  transaction under its error, and beside a failed request of the browser the lines that name
  its URL or came while it ran. The chat agent's validation report lists them too, errors
  first. A load run does not follow the console: it costs nothing there.

Capture uses a Chrome DevTools session per page with the Network domain on, so it needs
Chromium. Pages from `newPage()` (and `vu.page()`) are followed from their first request, in
the user's context and in contexts from `vu.browser().newContext()`. A page the page opens
itself (a popup, `target=_blank`) is followed from when Playwright reports it, so its first
requests can be missed. Requests of out-of-process iframes and of workers, which Chromium runs
as their own targets, are not seen. A request still under way when its iteration ends is
recorded, without a transaction, if it finishes in a later iteration of the same user.
`browser: { capture: false }` disables request capture and page metrics. Transactions and action timings remain available.

### Blocking and ignoring requests

Third-party analytics, ads, tag managers, fonts and chat widgets are usually not what a load
test is about. Two browser settings, each a list of patterns, keep them out:

- `block`: the browser does not send these requests at all. The page sees each one fail
  (`net::ERR_BLOCKED_BY_CLIENT`), as with an ad blocker.
- `ignore`: the browser sends them and the page gets its response, but bt records nothing of
  them.

**Patterns.** The same language for both:

1. A pattern without `/` is a **host pattern**: `google-analytics.com` matches that host and
   every subdomain of it (`www.google-analytics.com`), `*.doubleclick.net` only its subdomains.
   It may end in a port (`localhost:8080`); without one it matches any port. Any scheme.
2. Any other pattern is a **URL glob**, matched against the whole URL without its fragment: `*`
   matches any characters except `/`, `**` any characters, every other character only itself
   (`?` and `.` too). A glob that starts with neither `http://`, `https://`, `*://` nor `**`
   starts with a host and matches either scheme: `cdn.example.com/fonts/**` is
   `*://cdn.example.com/fonts/**`.
3. Scheme and host match whatever their case (the browser sends them in lower case); path and
   query match as written. A port is the URL's own, or its scheme's default (80 for http, 443
   for https) when the URL names none, so `example.com:443` matches `https://example.com/`.

| Pattern | Matches | Does not match |
|---|---|---|
| `google-analytics.com` | `https://www.google-analytics.com/g/collect?v=2` | `https://notgoogle-analytics.com/`, `https://example.com/?u=google-analytics.com` |
| `*.doubleclick.net` | `https://ad.doubleclick.net/x` | `https://doubleclick.net/x` |
| `https://cdn.example.com/**/*.woff2` | `https://cdn.example.com/fonts/v2/a.woff2` | `https://cdn.example.com/a.woff2` (`/**/` needs a folder), `…/a.woff2?v=1` (the query is part of the URL) |
| `**/collect?*` | `https://www.google-analytics.com/collect?v=1&tid=UA-1` | `https://example.com/collect`, `https://example.com/collect?a=b/c` |
| `cdn.example.com/Fonts/*` | `https://cdn.example.com/Fonts/a.woff` | `https://cdn.example.com/fonts/a.woff`, `https://www.cdn.example.com/Fonts/a.woff` |

Compared with Playwright's `page.route` globs: `*` and `**` mean the same; `{a,b}` is not
supported (write one pattern per alternative), a glob is never relative to the base URL, and a
pattern without `/` is a host, not a glob. `bt check` rejects a pattern that is malformed or
can never match: empty, with whitespace or a character the browser percent-encodes (`"`, `<`,
`>`, `` ` ``, `\`), with `#` (URLs are matched without their fragment), `{` or `}`, three `*` in a
row, a host pattern with a `*` other than a leading `*.`, an empty label or a port outside 1 to
65535, an IPv6 host pattern (write a glob such as `http://[::1]:8080/**`), a glob that starts
with `/` (a path names no host: `**/api/**`), one for another scheme than http or https, one
without a host after `://`, and one that names its scheme's default port
(`https://example.com:443/**`, which the browser leaves out of URLs). It warns about a pattern
in both lists (block wins), a pattern listed twice, and a `block` pattern that matches the base
URL the settings run against (the profile's `http.baseUrl`, or the flow's override of it): the
test's own site would be blocked.

```ts
// breaktest.config.ts (part)
profiles: {
  local: {
    http: { baseUrl: "https://shop.example.com" },
    browser: {
      // Not sent: analytics, ads and the tag manager.
      block: ["google-analytics.com", "*.doubleclick.net", "www.googletagmanager.com"],
      // Sent, as the page needs them, but not in the results: the font CDN and any beacon.
      ignore: ["fonts.gstatic.com", "**/collect?*"],
    },
  },
},
```

```ts
// flows/checkout-with-chat.ts
import { flow } from "breaktest";

// This flow tests the chat widget's own host: it replaces the profile's `block` list.
export default flow(
  {
    name: "Checkout with chat",
    overrides: { browser: { block: ["google-analytics.com"], ignore: ["https://cdn.example.com/**/*.woff2"] } },
  },
  async (vu) => {
    const page = await vu.page();
    await vu.transaction("Open", () => page.goto("/"));
  },
);
```

**Blocked requests.** bt blocks a request on the page's DevTools session before the page is
used, so a page from `newPage()` (and `vu.page()`) is covered from its first request, its first
navigation included, also with `capture: false`. A blocked request is no sample and fails
nothing by itself. When a page's **main document** is blocked, the navigation fails:
`page.goto` throws ``net::ERR_BLOCKED_BY_CLIENT at <url> (blocked by the browser.block pattern
`…`)``, which fails its transaction as any error the flow throws. A redirect is judged by its
target: a request redirected to a blocked URL is blocked there (a navigation fails as above,
naming the pattern). Frames, also from other sites, are blocked like the page, their
documents included. What can slip through:

- the first requests of a page the page opens itself (a popup, `target=_blank`), which bt
  attaches to only when Playwright reports the page;
- requests of dedicated and shared workers and of service workers, which Chromium runs as
  targets of their own: they are neither blocked nor recorded;
- WebSocket connections: they are not blocked; their handshakes are recorded (see
  [Browser requests](#browser-requests)), and an `ignore` pattern leaves one out.

Mechanism and cost: a host pattern without a port, or with one that is no default, is handed to
Chromium (`Network.setBlockedURLs`), which blocks matching subresources by itself, with no round
trip to bt; documents and every other pattern are paused by the browser (`Fetch.enable`, with a
pattern at least as wide as bt's) and checked by bt with the exact pattern: one round trip per
paused request, which costs that request about 0.06 ms of latency and the machine about 0.5 ms of
CPU (bt and the browser together), measured against a local site. With `capture: false`, every
pattern takes the second way, as Chromium blocks by itself only with the Network domain on.
Without patterns nothing of this is switched on.

**Ignored requests.** An ignored request is no sample, adds no bytes, has no row in a
validation and on its waterfall, and fails nothing when it fails. Each hop of a redirect is
judged by its own URL, the page's main document's too. Page metrics and page-load marks of an
ignored main document are recorded as usual. Ignoring costs almost nothing per request: the
match is one regular expression per pattern on the URL as the request starts; an ignored
request gets no headers, body or sample. With `capture: false` nothing is recorded, so `ignore`
has nothing to do.

**What a validation shows.** Not one row per blocked or ignored request, but counts on the
transaction the requests started in, per pattern, block patterns first:
`filtered: [{ "pattern": "*.doubleclick.net", "blocked": 2, "ignored": 0 }, …]` in the
transaction's event. Studio shows the totals in the transaction's heading (`2 blocked · 1
ignored`), each pattern in its tooltip, and a table in the inspector's *Page* tab. What was
blocked or ignored outside any transaction is one line in the log as the iteration ends. Counts
need `capture` (the requests are seen on its DevTools session). A run counts nothing.

`block` and `ignore` in a flow's `overrides.browser` replace the profile's lists whole, as
`metrics` and `extraHTTPHeaders` do; `[]` turns them off for that flow.

### Failed transactions and screenshots

A transaction that used the browser and fails (a Playwright call threw in it, or the flow threw
after looking at the page) is an ordinary failed transaction:
summaries, CSV files, thresholds and Studio count it as any other, and a CSV file gets no extra
row. It also keeps one error, with the error's message (its first line is the short reason),
the URL of the page and a screenshot of the page:

- **Once per failure.** The transaction the error was thrown in reports it; the transactions
  around it fail with it and report nothing more. A transaction that catches a nested failure
  and then throws its own error reports its own. A transaction that never used the browser
  fails as before, without an error of this kind.
- **Which page.** The user's page from `vu.page()` when it is open; otherwise the most recently
  opened page of the user's context that is still open, then of the contexts the flow made.
- **Where it goes.** A run keeps the error where error details are kept: the local results store
  and BreakTest DB store it as an error row of the transaction, whose screenshot is stored beside
  it. The screenshot is taken only when it has a place to go: a run without such a store, or
  with `screenshots: { onError: false }`, takes none and keeps the error without one. A
  screenshot larger than 7 MiB (as base64) is left out; the error is kept. It is a lossy WebP
  (quality 80) unless `screenshots.type` says otherwise: text stays readable at about an eighth
  of the size of a PNG, and the store keeps its `image/webp` MIME type.
- **Time.** The screenshot is taken after the transaction's end: it is no part of the
  transaction's duration, nor of the transactions around it. Playwright has 5 seconds to
  capture the viewport. If that fails, bt retries through Chromium DevTools for up to
  1.5 seconds when a session is available. If both attempts fail, a validation's error explains
  why. A run only logs a warning and keeps the error's message as it is, so that equal errors
  stay one group.
- **Validation.** `bt validate --format json` (Studio's validation) takes a screenshot of every
  transaction that used the browser as it ends, failed or not, nested ones each their own: a
  JPEG of the viewport (quality 70) in the transaction's event as
  `screenshot: { mimeType: "image/jpeg", width, height, size, base64, source, capturedAt }`.
  The source is `playwright` or `cdp`. If both attempts fail on a failed transaction, bt can
  reuse the last image captured on the same tab in this flow iteration. The error labels it
  as a previous screenshot, `source` is `previous`, and `capturedAt` keeps the original
  capture time in Unix milliseconds. The event omits `base64` when
  the image is larger than 1 MiB. A transaction that did not use the browser has none. The event
  of a failed one also has its `error` and `url`, and `page: { title, text }`: the page's title
  and the first 2000 characters of its visible text (`document.body.innerText`), each read
  within 1 s after the screenshot, so a login, error or firewall page can be recognised without
  the image. A run reads neither.

- **Page loads.** A validation run also reports, for each main document a page loads, when its
  DOMContentLoaded and load fired: `{"type": "browserMark", "transactionId", "name":
  "domContentLoaded" | "load", "startMs"}`, on the clock of the samples' `startMs`, for the
  transaction the document started in. Studio draws them as lines on that transaction's
  waterfall. A run reports none, and only a validation turns on the page events it needs. Page
  metrics (below) add FCP and LCP lines and the values of each page load.

Playwright colours its messages for a terminal; bt removes the colour codes from them, from the
errors the flow catches to the results and the diagnostics. `page.screenshot()` in the flow
still works as in Playwright and returns the image's bytes; it is a call of the flow like any
other and counts toward its transaction's time.

### Playwright action timings

Validation records action timings by default. To include them in a load test, turn on
**Record Playwright action timings** in Studio’s browser settings or set
`browser: { actionTimings: true }` on a profile. A flow can override the profile with
`overrides: { browser: { actionTimings: false } }`. An explicit setting applies to both modes.

Each supported Playwright call produces a custom sample, even outside a transaction.
For example, `await page.getByText("Login").click()` on line 12 of `flows/login.ts` produces
`Action › click · Text "Login" · flows/login.ts:12`. Studio shows `click · Text "Login"`
in the chart and table. Hover to see the file and line. The engine reads the selector
from the script, so a dynamic selector keeps the same name across iterations. Input
values and URL query strings stay out of the label. Use a static description to override
the selector, for example `await page.locator("#cart").describe("Add to cart").click()`.
When the selector is unknown, the file and line remain visible.
Use separate lines for repeated calls to the same method if you want distinct series.
Studio shows the samples in the validation waterfall and the **Browser action timings**
chart during a run. Select an action in validation to see the original TypeScript call.
Double-click the row to open the source file at that line. Reserve the `Action › ` prefix for these samples.

Timing starts when the call begins and ends when its promise settles, including automatic
waits. It covers navigations, clicks, form input, keyboard, mouse and touch actions,
explicit waits such as `waitForURL` and locator `waitFor`, and web assertions on pages and
locators. Creating locators, ordinary JavaScript, `vu.sleep` and `page.waitForTimeout`
produce no action samples. A click can finish before the page is ready. To measure
readiness, follow it with a wait or assertion and wrap both calls in a transaction.

An action belongs to the transaction active at invocation. It contributes no request
count, bytes or time to a `sumSamples` transaction. A rejected call or failed assertion
marks its sample failed. The script can still catch the error as usual.

### Page metrics

Each full page load (a navigation of the main frame to a new document, its redirects included)
of a page bt captures gives the usual DevTools numbers, recorded as **custom samples** under the
transaction that was open when the navigation started (the rule its document's request sample
follows), also when a value arrives after that transaction ended (LCP and CLS when the page
load is final). Each is **named after that transaction**: `<transaction> › <metric>`, such as
`Log in › LCP`, so it keeps its context in every result store and is told apart from the flow's
own custom samples. One measured outside any transaction is named after the path of its page
instead (`/checkout › FCP`, without the query). They never count as requests, add nothing to
request counts, rates or bytes, add nothing to a `sumSamples` transaction's time, and never
fail. Studio's run view shows them in their own *Page metrics* charts, one per transaction (or
page) with its times and one with the CLS of each, and never in the custom-sample charts. A
threshold on one names it whole (`Log in › LCP`).

| Metric | What it is | Unit |
|---|---|---|
| `FCP` | first contentful paint: the first text or image painted | ms from the navigation's start |
| `LCP` | largest contentful paint: the largest text block or image in view painted | ms from the navigation's start |
| `DOMContentLoaded` | the HTML parsed and its deferred scripts run | ms from the navigation's start |
| `Load` | the page's load event: its images, styles and scripts loaded | ms from the navigation's start |
| `CLS` | cumulative layout shift: the largest burst (session window) of unexpected shifts | a score, **stored times 1000** |
| `INP` | interaction to next paint of the flow's clicks and key presses | ms |

- **Time to first byte** is not a sample of its own: it is the document request's wait phase
  (and `latency`), already in its request sample.
- **CLS is a score.** The results hold durations in milliseconds, so a CLS sample's duration is
  the score times 1000 (0.075 is stored as 75). bt's summary, Studio's tables, charts and
  inspector show it as the score (`0.075`, labelled *score*); the summary's JSON rows of it carry
  `"unit": "score×1000"`. A CSV file and BreakTest DB hold the stored number (see
  [Browser servers](BROWSER-SERVERS.md#results)).
- **When a value is final.** FCP, DOMContentLoaded and Load are final when they happen and are
  recorded then. LCP and CLS go on changing while the page is shown: they are recorded once,
  when the page load is finalised, which is the first of: the next document committing in that
  page, the page closing, and the end of the iteration (also when the run stops the user, so
  they are never lost; what had not arrived by then is). A page load is never recorded twice; a
  returning user's page that stays open into the next iteration has its page-load metrics
  recorded at the end of the first.
- **INP** is recorded per transaction: for each transaction in which the flow interacted with
  the page, the INP of those interactions (the longest; one of the longest is left out per 50
  interactions), under that transaction, when the page load is finalised. So a single-page-app
  step (a click that changes the page without a navigation) has an INP but no page-load
  metrics. Chromium reports an interaction only once it takes 16 ms or more (the page's first
  one always): a transaction whose interactions were all faster has no INP. A transaction that
  ends right after an interaction waits up to 150 ms (outside its time) for its entry, and the
  iteration's end waits up to 500 ms for the selected FCP, DOMContentLoaded and Load of a page
  that committed and has not reported them yet (Playwright's `goto` can return before its load
  event reached bt's own DevTools session).
- **No page load without a document request.** `page.setContent()`, `about:blank` and a page
  restored from the back-forward cache give no page-load metrics.
- **What they say.** The numbers come from a headless Chromium on a load machine shared with
  other virtual users. They are comparable between runs on the same setup, and show how the
  application's pages behave under load; they are not a statement about real users' devices
  and networks.

`browser.metrics` chooses them: a list of names (`["FCP", "LCP", "CLS"]`), `true` for the default
set, `false` or `[]` for none. Unknown names are rejected by `bt check`, with the valid ones. A
flow's override replaces the profile's list whole. The default set is `LCP` and `Load`; the
others are opt-in, `INP` above all, as the only one that runs a script in the page
(in an isolated world the page's own scripts cannot see) and turns on the DevTools `Runtime`
domain. Only what the selected metrics need is switched on: FCP, DOMContentLoaded and Load come
from the same lifecycle events (one costs the same as all three), LCP and CLS each from their
own performance-timeline entries, INP from that script. Page metrics use request capture's
DevTools session: with `capture: false` there are none.

In a validation the page metrics are custom samples too, and Studio shows them on their
transaction rather than as rows: FCP, LCP, DOMContentLoaded and Load as lines on its waterfall
(their values in the lines' tooltips and the heading), CLS and INP in the heading, all of them in
the *Page metrics* of the transaction inspector's *Page* tab, with LCP's element and image URL. A
validation also shows the lifecycle times the selection did not name when one of them is
selected (they come for nothing); it switches on nothing the selection does not need. The event
of a page metric's sample has `pageMetric: { metric, page, value, unit: "ms" | "score", url?, element?, navigationStartMs? }` (`metric` the metric's own name, `page` its page's path, the last for a time from the navigation's start, on the clock of the events' `startMs`).

```ts
// breaktest.config.ts (part)
profiles: { local: { browser: { metrics: ["FCP", "LCP", "CLS", "INP"] } } },
```

### Page stats

A validation also shows what the pages cost the browser: per transaction, the work of the
page's main thread while it ran and the state of each page at its end, and each long animation
frame as it happens. They are validation events only, shown with the transaction as page-load
marks and console messages are. A load run reads none of them and installs nothing for them,
and there is no setting: they cost a run nothing. They use request capture's DevTools session:
with `capture: false` there are none.

Each transaction that used the browser (its own body or a transaction inside it) gets one
`browserStats` event as it ends, after its end time is taken, so reading them is no part of its
duration:

```json
{"type": "browserStats", "transactionId": "…", "transaction": "Checkout", "flowId": "…", "flowName": "shop",
 "cpu": {"taskMs": 355.7, "scriptMs": 269.4, "layoutMs": 10.9, "styleMs": 2.2},
 "layouts": 1, "styleRecalcs": 3,
 "pages": [{"page": "/checkout", "elements": 5006, "nodes": 10017, "listeners": 14, "documents": 2,
   "frames": 1, "heapUsed": 25737720, "heapTotal": 28819456}]}
```

- `cpu`, `layouts` and `styleRecalcs` are what the main thread of the user's pages did between
  the transaction's start and its end, summed over its pages (usually one), from Chromium's
  `Performance.getMetrics`: `taskMs` all its task time, of which `scriptMs` running JavaScript,
  `layoutMs` layout and `styleMs` style recalculation (the rest is other work: parsing, paint
  preparation, garbage collection, …); `layouts` and `styleRecalcs` how many of each. A nested
  transaction has its own numbers, which its outer transaction's include.
- `pages` holds one entry per open page bt follows at the transaction's end, its state at that
  moment rather than a change: `page` its path (as page metrics name it), `elements` the exact
  number of elements of its main document (left out when the page could not be asked),
  `nodes`, `listeners`, `documents` and `frames` Chromium's counts of DOM nodes, JavaScript event
  listeners, documents and frames, and `heapUsed` and `heapTotal` the JavaScript heap in bytes.
- **Main thread only.** Workers, and frames of another site that Chromium runs in a process of
  their own, are not included.
- **`nodes`, `listeners`, `documents` and `frames` are the renderer process's live objects**:
  text and comment nodes, frames' documents, and what garbage collection has not freed yet
  count too, so a page without iframes can show several documents and frames, and a page just
  navigated to still counts the one before. `elements` is what the main document holds now.
- **Across navigations.** Chromium's counters start again from zero when a navigation moves the
  page to a new renderer process (every cross-site one). bt reads them at each main-frame
  navigation's request and commit and adds up what each process did, so a transaction that
  navigates still shows all of it; what the old process did between bt's last reading and its
  end is lost, which is little but not nothing. A page closed before the transaction ends is not
  in it.

Each long animation frame of a page whose main thread was blocked (a task over 50 ms in it) gets
a `browserLongFrame` event as Chromium reports it, which is after the frame was shown:

```json
{"type": "browserLongFrame", "transactionId": "…", "transaction": "Checkout", "flowId": "…", "flowName": "shop",
 "page": "/checkout", "startMs": 1234.5, "durationMs": 319, "blockingMs": 263.8,
 "scripts": [{"invoker": "BUTTON#b.onclick", "invokerType": "event-listener", "url": "https://…/app.js",
   "function": "onClick", "durationMs": 280}]}
```

- `startMs` is when the frame started, on the clock of the events' `startMs` (as page-load
  marks); `durationMs` the frame's length; `blockingMs` its blocking time, what its tasks took
  past 50 ms each. `scripts` names the longest scripts that ran in it, at most five, longest
  first (`invoker` what called them, such as an event listener or a timer, `url` and `function`
  where they are); a field Chromium left empty is left out, and so is `scripts` when there are
  none.
- It belongs to the innermost transaction that was open when the frame started, also when it
  arrives up to about 2 s after that transaction ended; one that started outside any transaction
  has no `transactionId`. Its `page` is the page's path when it was reported. A flow's end
  waits for those of its last transaction: until each page has shown its next frame, at most
  300 ms.
- They come from a small script bt runs in each page, in an isolated world the page's own
  scripts cannot see (as INP's), observing `long-animation-frame` entries; a browser without
  them reports long tasks instead, with blocking time the task's length past 50 ms and no
  scripts. Only the page's main frame (not its iframes) reports them.
- A validation shows at most 500 per iteration; past that a warning says the rest are not shown.

### Settings

`profiles.<name>.browser` sets how the page looks and how long its calls may take; a flow's
`overrides.browser` replaces them for that flow.

| Setting | |
|---|---|
| `viewport` | `{ width, height }` in pixels (Playwright's 1280×720 when unset) |
| `timeout` | default limit of page actions such as `click` and `fill` (Playwright's 30 s) |
| `navigationTimeout` | default limit of `goto`, `reload` and similar (`timeout` when unset) |
| `capture` | record every request the browser sends as a request sample (default `true`; see [Browser requests](#browser-requests)) |
| `actionTimings` | record [Playwright action timings](#playwright-action-timings) as custom samples (default on for validation, off for load tests) |
| `metrics` | page metrics to record: a list of `FCP`, `LCP`, `CLS`, `INP`, `DOMContentLoaded`, `Load`, `true` for the default set (`LCP` and `Load`) or `false` (see [Page metrics](#page-metrics)) |
| `screenshots` | `{ onError, type, quality }`: the screenshot of a failed transaction (see [Failed transactions and screenshots](#failed-transactions-and-screenshots)). `onError` (default `true`) takes it, `type` is `"webp"` (default, lossy at quality 80), `"jpeg"` or `"png"`, `quality` (1 to 100) is for `"webp"` and `"jpeg"` only (`"webp"` at 100 is lossless: about three times the size of 80 and slow to take) |
| `block` | patterns of requests the browser does not send (see [Blocking and ignoring requests](#blocking-and-ignoring-requests)) |
| `ignore` | patterns of requests sent but not recorded (see [Blocking and ignoring requests](#blocking-and-ignoring-requests)) |
| `headlessIdentity` | `"chrome"` (default): a headless browser identifies as the regular Chrome it is; `"headless"`: its own headless identity (see [Browser identity](#browser-identity)) |
| `network` | throttling of the pages: `"3g"`, `"slow4g"`, `"fast4g"` (Chrome DevTools' presets), `"none"` (default), or `{ latency, downloadKbps, uploadKbps }`; `vu.browserNetwork()` sets it per user (see [Network throttling](#network-throttling)) |
| `newUserContext` | `"new"` (default): a new connection and context for every new user; `"reset"`: a new user takes over the context and page of a user that ended before it, reset to a new user's state, at less browser CPU, but its connections to the site stay open (see [Users and state](#users-and-state)) |
| `context` | options of the user's context, named as in Playwright's `newContext`: `locale`, `timezoneId`, `userAgent`, `extraHTTPHeaders`, `ignoreHTTPSErrors`, `javaScriptEnabled`, `deviceScaleFactor`, `isMobile`, `hasTouch`, `colorScheme`, `reducedMotion`, `geolocation`, `permissions`, `offline`, `httpCredentials`, `bypassCSP`, `serviceWorkers`, `baseURL` |

Of the profile's connection settings (`http`), browser flows follow `proxy` (Playwright's
per-context proxy, credentials and `exclude` included) and `hosts` (Chromium's
`--host-resolver-rules` in the browser bt starts, for pages, subresources and `fetch` alike,
with the TLS name and `Host` header unchanged; the run's browser flows share that browser, so a
name they map differently gets the first mapping and a warning; a browser at
`--browser-endpoint` is started elsewhere and gets a warning with the switch to start it with).
They do not follow `dnsFamily` (Chromium has no switch for the address family: it tries IPv6
and IPv4 as the system offers and falls back between them by itself), `dnsServer` (it resolves
with the system's DNS servers), `sourceAddress` or `dnsPerUser`; `bt check` says so once per
setting a browser flow runs with.

A flow's override wins field by field; `context` and `screenshots` merge per field (`metrics`, `block`, `ignore` and `network` are replaced whole), except that
`extraHTTPHeaders` and `permissions` are replaced whole. The context's `baseURL` is the profile's
`http.baseUrl` unless set (not when that is templated). Values in browser settings are not
templated. A setting is taken from the flow the user is running when its context is created.
`bt check` rejects unknown names, a zero `viewport` size, a zero `timeout` or
`navigationTimeout`, a `deviceScaleFactor` that is not above 0, a `geolocation` outside
its range, a screenshot `quality` outside 1 to 100 or beside `type: "png"`, a malformed
`block` or `ignore` pattern, and a `network` that is no preset, has a malformed `latency`, or a
`downloadKbps` or `uploadKbps` that is not above 0.

```ts
// flows/mobile-shop.ts
import { flow } from "breaktest";

export default flow(
  {
    name: "Mobile shop",
    overrides: {
      browser: { viewport: { width: 390, height: 844 }, context: { isMobile: true, hasTouch: true } },
    },
  },
  async (vu) => {
    const page = await vu.page();
    await vu.transaction("Open", () => page.goto("/"));
  },
);
```

In Studio's UI mode these settings are forms. A profile's **Browser** tab (shown when the
project has a browser flow, or when the profile has browser settings) has the resolution with
presets (1920×1080, 1440×900, 1366×768, 1280×720, a 768×1024 tablet and a 390×844 phone, which
offer the matching `isMobile`, `hasTouch` and `deviceScaleFactor`) or a custom size, the
timeouts and recording settings, and behind **Device and locale**, **Requests** and **Security
and network** the rest. Each control shows what applies when it is unset, and **Clear** takes
its key out of the source. A flow's **Browser** tab edits `overrides.browser` with the same
controls, over the flow's validation profile: a control says whether the value is the
profile's, the default or this flow's, and **Use the profile's value** removes the override; a
list there replaces the profile's whole, and can start from it. A flow's **General** tab has
**Browser flow** for the `browser` option. Block and ignore patterns are checked as they are
typed, by the same parser as `bt check`. A value the form cannot show (an `env(…)` call, a
variable, a spread) is shown as set in code, with its source, and left as it is; **Show code**
opens it. `httpCredentials` typed in the form is saved as plain text in the config: browser
settings are not templated, so `secret()` does not work there; write `password: env("NAME")`
and pass `--param NAME=…` to keep it out of the file.

To try a validation at another page size without editing the project, `bt validate
--viewport 390x844` (or `bt run --viewport …`) sets the viewport of every browser flow of that
run, over its settings; a size is `WIDTHxHEIGHT`, each at least 1. Contexts a flow makes itself
with `newContext` keep their own. Studio's validation toolbar has the same choice beside
**Show browser**; it is kept between sessions, never written to the project and never used for a
load run, and the results say when a validation ran at a chosen size.

### Uploads, types and timeouts

`setInputFiles` takes a path relative to the project folder (inside it, up to 50 MB), or
`{ name, mimeType?, buffer }` with a `Uint8Array` or `ArrayBuffer`. `vu.page()` is typed without
an import. To name a type, import it: `import type { Playwright } from "breaktest"` gives
`Playwright.Page`, `Playwright.Locator` and the rest of Playwright 1.65.1's types, without
launching, Electron and Android. A timeout is an error whose `name` is `"TimeoutError"`.

```ts
// flows/browser-account.ts
import { flow } from "breaktest";
import type { Playwright } from "breaktest";

async function signIn(page: Playwright.Page, user: string, password: string) {
  await page.goto("/login");
  await page.getByLabel("User").fill(user);
  await page.getByLabel("Password").fill(password);
  await page.getByRole("button", { name: "Sign in" }).click();
  await page.waitForURL("**/account");
}

export default flow({ name: "Account", onError: "continue" }, async (vu) => {
  const page = await vu.page();
  await vu.transaction("Sign in", () => signIn(page, vu.vars.user, vu.vars.password));
  await vu.transaction("Upload avatar", async () => {
    const png = new Uint8Array([0x89, 0x50, 0x4e, 0x47]);
    await page.getByLabel("Avatar").setInputFiles({ name: "avatar.png", mimeType: "image/png", buffer: png });
    try {
      await page.getByText("Saved").waitFor({ timeout: 5000 });
    } catch (error) {
      if (error instanceof Error && error.name === "TimeoutError") logs.warn("no confirmation");
      else throw error;
    }
  });
});
```

If an older project lacks `playwright.d.ts` or `expect.d.ts`, run `bt init-types` or choose
**Tools → Enable editor support** to install missing declarations. If the command reports
a custom declaration, compare it with a fresh copy from `bt init-types` in an empty folder
and merge your edits. Inside a `page.evaluate` callback, `document` and `window` are typed only where the DOM
library is loaded (plain `tsc`), not in Studio's editor.

### When the browser or the server fails

A page that crashes fails only its iteration. A browser that bt started and that exits during
the run (it crashed, or was killed) stops the test in order, with a run error that says so; it
is not restarted. A browser server that sends nothing for 15 s (bt pings every 5 s) is taken
as gone. Every
pending and every later browser call of that user then fails with the cause. A stop (`vu.stop`,
`onError: "stop"`, the end of the test) ends a pending browser call without a "stuck flow"
error. Playwright work still pending when an iteration ends never settles, and nothing of it
runs in the next iteration.

### Limits

- Only Chromium is used and tested; the other Playwright browsers are untested.
- Options that read or write a file by path do not work: `screenshot({ path })`, `pdf({ path })`,
  `storageState({ path })`, `newContext({ storageState: "file" })` and similar fail with
  `Not implemented`, because the client has no file system. Use the bytes a call returns
  (`await page.screenshot()`). `download.saveAs()` and `download.path()` refer to the browser
  server's own file system, and download streams are not available.
- Request capture misses the first requests of popups and the requests of out-of-process
  iframes and workers (see [Browser requests](#browser-requests)).

### Resource use

By default, `bt run` tunes garbage collection in the headless Chromium browsers it starts.
After at least three main page loads on `vu.page()`, bt asks Chromium to collect discarded
documents at the end of the iteration. History changes within a document do not count.
One-iteration users that discard their context skip this collection. When all browser
workloads use `newUserEachIteration: true` (the default), V8 checks for idle time
sooner and can reclaim memory while the user is still on the site.
Each user keeps an isolated context, the same viewport and the same request capture.

CPU use and page timings can change. To compare with Chromium's usual behavior, repeat the
same workload with `bt run my-test --test load --browser-low-memory=false` or set
`BT_BROWSER_LOW_MEMORY=0`. The [browser sizing guide](BROWSER-SERVERS.md#lower-memory-use-in-headless-chromium)
gives measurements and a local benchmark.

Headed runs ignore the option. For `bt validate` and `bt browser serve`, the default is off.
Pass `--browser-low-memory` or set `BT_BROWSER_LOW_MEMORY=1` on either command to enable
only the Chromium settings. When using `--browser-endpoint`, configure the server itself.

Nearly all CPU and memory of a browser test is the browser, not bt. A smaller `viewport`
lowers both. Returning users (`newUserEachIteration: false`) cost less CPU per iteration,
because the context and its cache are reused. `newUserContext: "reset"` lets new users take
over the reset context of a user before them, which costs the browser less than a new one but
keeps that context's connections to the site open (see [Users and state](#users-and-state)). Chromium's headless shell, which headless runs use, is cheaper than full
Chromium (`--headed`). `--users-per-browser` sets how many users share one browser; 50, the
default, is the measured case.

When bt starts the browsers itself, a run measures them next to bt and Studio, every second:
`browser_cpu_percent` is the CPU of all browser processes bt started (the Node launchers,
Chromium and its GPU, network, renderer and utility processes; 100% is one logical CPU),
`browser_processes` how many there are, and the memory figure is named for what the platform
offers: `browser_pss_bytes` on Linux (proportional set size, a shared page divided among the
processes that share it), `browser_footprint_bytes` on macOS (physical footprint, Activity
Monitor's Memory column) and `browser_rss_bytes` elsewhere (resident memory summed per process,
which counts shared pages once per process and so overstates the total). Studio's live and saved
run views chart them as **Browsers**; BreakTest DB stores them with bt's other resource metrics.
The CPU a renderer used between the last sample and its exit is not counted. A browser behind
`--browser-endpoint` runs elsewhere and is not measured: ticks and the summary then carry
`"browserResources": "external"` (`"measured"` for the browsers bt started) and Studio says so.

## Recordings

HAR import folds a successful browser preflight into its matching HTTP request as
`preflight: true`. The generated request keeps the main exchange’s recording ID.
Choose **Keep as separate OPTIONS requests** in the HAR wizard or pass `--separate-preflights` to `bt import-har` to keep each recorded preflight and its headers. Failed, unmatched, and ambiguous OPTIONS exchanges stay explicit in both modes.

`bt import-har`, `bt record` and Studio's import give each request an `id` and keep the request as the browser sent it and the
response it got in `recorded/<id>.json`. Studio and the agent tools use these to compare a
validation run with the recording (`recorded_compare`): the engine itself never reads
them. Every such import makes or extends a project folder (the flow is `flows/<id>.ts`); a
single-file plan `shop.ts` written by hand keeps its recordings in `shop.recorded/`. The format and
the rules for keeping the store in step are in [RECORDED-STORE.md](RECORDED-STORE.md). Recordings
hold what was really sent, cookies and tokens included: look before committing them. `bt pack`
leaves them out unless `--include 'recorded/*'`.

### A browser validation as an HTTP flow

A validation of a browser flow (`bt validate --events`) holds every request the browser sent.
`bt_import::validation::har` turns one flow's events into a HAR (`log.creator.name` is
`BreakTest validation`), which the HAR import and Studio's HAR wizard read like any other; the
new flow goes into the same project and runs under the same profile. What is taken over:

- **Transactions**: each request is in the innermost transaction it was sent in. A request sent
  outside every transaction goes at the end of the transaction that ended last before it (one
  sent before the first transaction, at the start of the first), after a comment
  `// Captured outside a transaction: the browser sent the following requests after "Open shop" ended.`
  The pause before the next transaction counts from the transaction's own requests. Nesting is
  not rebuilt: a transaction that ran another in the middle becomes `<name>`, the inner one, and
  `<name> (continued)`.
- **Parallel requests**: requests in flight together become one `vu.parallel`, but a resource
  whose initiator (the document or script that asked for it) is in that group waits for it, so a
  document, its stylesheets and scripts, a font the stylesheet loads and a fetch a script makes
  come out as successive steps. This also holds for Chrome HARs with `_initiator`.
- **Input data**: values of profile variables become `vu.vars.<name>` where a request sends them
  as they are. In a new project, a CSV read once at the start of the flow becomes a profile
  Test Data file. Imports into an existing project and repeated or later reads keep `csv()`
  in the flow so other flows and row timing stay unchanged. Both forms expose columns through
  `vu.vars`. A secret becomes `vu.secret("<name>")`, also inside `Authorization: Basic`. Short
  values and words such as `true` are listed in the wizard's correlation step under
  **Input data** but left as recorded unless switched on; secrets are always replaced. Input
  data the requests never send as it is is named in the import report.
- **Secrets never reach the disk**: the HAR, `recorded/` and the flow hold a token wherever
  the browser sent the value, raw or percent-, form-, JSON- or HTML-encoded, in base64 bodies,
  base64 header values and `Basic` credentials; the flow reads the secret with `vu.secret`
  spelled as it was there, by one of a fixed set of spellings (`encodeURIComponent`, lower-case
  hex, `+` for a space, `URLSearchParams`, RFC 3986, `encodeURI`; `JSON.stringify`, `\/`,
  non-ASCII or every character as `\uXXXX`; HTML with `'` as `&#39;`, `&#x27;` or `&apos;`, `"` as
  `&#34;`), each a fixed function of the secret: `encodeURIComponent(vu.secret("x"))` in a path,
  `btoa(...)` in `Basic` credentials. Names (of the
  flow, a transaction, a data file, a header) name the secret instead, `{secret x}`: a result
  name never shows one. A binary request body holding a secret gets a TODO. Only a validation
  that shows secret values (Studio's) can be saved as an HTTP flow.
- **Think time**: a validation skips `vu.sleep` but shows each as a `pause` event; the HAR
  moves every later request on by it, so the flow's pauses between transactions become the
  transactions' pauses under **as recorded** (a pause between the requests of one transaction
  is not kept, and the report counts those). Without pause events the gaps are execution time
  only: pick a fixed or random delay. Gaps under 100 ms never become a pause.

- **WebSockets**: a socket the page opened becomes `vu.wsConnect`, each message the page sent a
  `vu.wsSend` in the transaction it was sent in (outside every transaction, in the group of
  requests captured outside one), and the close `vu.wsClose` (a socket still open at the end is
  closed at the end of the flow). Received messages are kept in `recorded/` with the sent ones
  but are no steps: the flow does not wait for them. A secret in a sent message is read with
  `vu.secret`, a profile variable with `vu.vars`; data-file columns and correlations stay as
  recorded there. After 2000 messages on one socket the capture stops (the import says the
  trail is incomplete); a cut message is sent as it was cut.
- **Cookies set by the page's script** (`document.cookie`, CookieStore): a cookie value a request
  sent that no earlier response set with `Set-Cookie` is set before that request's step, after
  `// Set by the page's script in the browser, not by a response.`, with
  `cookies.set({ name, value, domain, path })`, again when the script changes it. `HttpOnly`
  cookies are the server's and never set. The value is the recorded one unless it is input data
  or a correlated value; the report lists the cookies set with their recorded values (an
  analytics id or a time stamp may need a fresh value). `cookies.set` makes a domain cookie, so a
  cookie the page set for its host only also reaches that host's subdomains. A cookie the
  browser stops sending to a host and path it went to before, with no response that removed it,
  the page's script removed: `cookies.delete({ name, domain, path })` before that request, after
  `// Removed by the page's script in the browser.` A response's `Set-Cookie` that removes one
  (`Max-Age=0`, an `Expires` gone by) the HTTP client follows by itself.

Limits: Chromium hands over at most 64 KiB of a request body (the report names cut bodies);
binary response bodies other than images are not stored; requests that got no response are left
out (the report counts them); `context.request` and `page.request` calls are not browser requests
and are not captured. A secret sent in a spelling none of the fixed ones gives exactly (HTML-safe
JSON's `\u003c`, one character escaped otherwise than the rest) is sent in the standard encoding
of its kind, and the report counts those occurrences. A cookie the browser withheld is never read
as removed when Chromium says so; from events without that list, no removal is read on a request
to another host than the page's document.

## Where to look next

- [Execution contract](typescript/EXECUTION-CONTRACT.md): the exact semantics of errors,
  `after`, parallel scopes, retries, background work and response lifetime.
- [`packages/breaktest/index.d.ts`](../packages/breaktest/index.d.ts) and
  [`native.d.ts`](../packages/breaktest/native.d.ts): every option and its type.
- [`examples/`](../examples): a purchase flow, a shop with CSV and shared transactions, multipart
  uploads, and the 97-request BenchMark Rust reference flow.

## Group request samples in load results

Set `samplerNameRewrites` once in `breaktest.config.ts` to group changing request names across flows, users and releases. For example, both `GET /guide/12/thumbnail/7.jpg` and `GET /guide/47/thumbnail/9.jpg` will appear as `GET /guide/{channel}/thumbnail/{channel}.jpg` with these rules:

```ts
export default defineProject({
  samplerNameRewrites: [
    { pattern: "/bpk-token/[^/]+/", replacement: "/bpk-token/{token}/" },
    { pattern: "/[0-9]+\\.svg$", replacement: "/{channel}.svg" },
    { pattern: "/guide/[0-9]+/", replacement: "/guide/{channel}/" },
    { pattern: "/img/booxmedia/.*?\\.jpg", replacement: "/img/booxmedia/../.jpg" },
    { pattern: "/thumbnail/[0-9]+\\.jpg$", replacement: "/thumbnail/{channel}.jpg" },
  ],
  // ... profiles and tests
});
```

Each pattern is a Rust regular expression on the **recorded request name**, including any method or host in that name. Every match is replaced with literal text. Rules run in list order, so multiple rules can simplify one name. Use the resulting name in request thresholds. The original URL is still used for traffic and error details.

In **Design → UI**, select a profile or flow and open **Browser → Requests**. Under **Ignore**, use **Sampler name rewrites** to add, edit or remove a project rule. Rules appear in execution order.

After browser validation, **Suggested sampler rewrites** lists candidate rules ordered by the number of distinct names observed. Numeric IDs need two distinct names to suggest a group. UUIDs and asset hashes can be suggested from one observation. Select a suggestion to review and edit it before adding it.

In Studio validation, right-click a request in the waterfall and choose **Add sampler name rewrite…**. The dialog counts requests in this validation run that match the expression as you edit it. Each request counts once, including repeat requests with the same name. Edit the expression and replacement, then save the project config. Validation continues to display the original names and URLs.

## End-of-run thresholds

Set thresholds on individual tests in `breaktest.config.ts`. For example, these
rules require checkout p95 at or below 500 ms, fewer than 1% failed requests,
and a peak of at least 1,200 successful requests per minute.

```ts
tests: {
  load: {
    duration: "10m",
    flows: [{ flow: checkout }],
    thresholds: [
      { scope: "transaction", name: "Checkout", metric: "p95Ms", lte: 500 },
      { scope: "request", metric: "errorPct", lt: 1 },
      { scope: "request", metric: "peakRpm", gte: 1200 },
    ],
  },
}
```

For open workloads, add `{ scope: "test", metric: "droppedArrivals", lte: 0 }`
to fail if the user limit prevents any scheduled arrival. This count covers the
whole test across all generators, without its [warm-up](#warm-up). Omit `name`, `transaction` and `aggregation`.
When reevaluating a trimmed run or a run without this counter, the value is unavailable.

For sample metrics, use `request` or `transaction`. Omitting `name` pools all completed samples
of that kind (**All Combined**), including samples from setup and teardown unless the test has a [warm-up](#warm-up). An exact name pools
that name across flows and parents. For **All Individual**, omit the name and
set `aggregation: "individual"`. Each observed name gets its own measurement
and verdict, and any failed member fails the test. For example,
`{ scope: "request", aggregation: "individual", metric: "errorPct", lt: 1 }`
checks each named request independently. A threshold with an exact name
replaces the All Individual limit for that name when it checks the same metric
in the same direction, so a strict generic limit can sit beside looser limits for
known slow names. Percentiles pool successful timings at the same whole-millisecond resolution as the results table.
For a fraction `p` and `n` successes, BreakTest interpolates between the adjacent sorted timings
at zero-based rank `p × (n − 1)`. For example, successes of 10 and 20 ms and a failure of 900 ms
give a P95 of 19.5 ms and one failed sample. With no successes a percentile rule fails
and has no observed value. Use `errorPct` or `failedCount` alongside latency rules.
Minimum, average and maximum still cover all completed samples. Response-time metrics (milliseconds) are `minMs`,
`avgMs`, `p50Ms`, `p75Ms`, `p90Ms`, `p95Ms`, `p99Ms` and `maxMs`.
A named request threshold can also specify its enclosing transaction. For example,
`{ scope: "request", transaction: "Checkout", name: "Submit", metric: "p95Ms", lte: 300 }`
evaluates only Submit requests inside Checkout.

Use `failedCount` for a count or `errorPct` for failed samples divided by all
matching samples times 100. Specify one comparison: `lt`, `lte`, `gt`, `gte`, `eq`, or `neq`.
Existing `condition` and `limit` rules still work.

`peakRpm` counts successful completions in the busiest 60 consecutive one-second
buckets, including for transaction scopes. Short runs use the actual count.
Pooled rules combine counts by second before finding the peak. The helper
suggests a minimum with downward headroom (1,600 observed at 25% suggests
`gte: 1200`). Older runs without RPM data require a new observation.

`bt run` exits with code 1 when any threshold fails, including a rule with no
matching samples. Stopping early evaluates the completed samples. Existing engine, script and output failures
still fail the command. `bt validate` skips load thresholds. The final text
summary and the `--events` JSON summary report the limit, observation and verdict.

### Warm-up

Caches, connection pools and JIT compilation make the start of a test slower than
the rest. Set `thresholdWarmup` on the test to judge only what comes after it:

```ts
load: {
  duration: "10m",
  thresholdWarmup: "1m",
  thresholds: [{ scope: "transaction", name: "Checkout", metric: "p95Ms", lte: 500 }],
  flows: [{ flow: checkout }],
}
```

- It leaves out every sample that completed in the first minute of the load, and all
  samples of `setup` flows. `teardown` samples still count.
- The time runs from the start of the load, after setup. It stands still while the run is
  paused, and starts once for all flows and generators, also with `order: "sequence"`.
- It covers every metric of the thresholds, `failedCount`, `peakRpm` and `droppedArrivals` too, and thresholds
  with [tag filters](metric-tags.md). Charts, summaries
  and the saved results keep the whole run, so their numbers can differ from a threshold's.
- It must be shorter than `duration`. A run that ends during the warm-up, for example with
  `--duration 30s`, has no samples to judge, so its thresholds fail with `no matching samples`.
- [Limits on servers](MONITORING.md#limits) still cover the whole run.
- **Evaluate thresholds…** on a saved run uses the warm-up the run had. After a trim, it uses
  all that is left. To leave a warm-up out of an older run, trim its start.

In Studio, select the test and open **Thresholds → Open threshold grid**. For a test with
[monitored servers](MONITORING.md#limits), the **Servers** tab suggests limits on their metrics.
Choose a saved CLI or Studio run and adjust the headroom (default 25%).
Expand a transaction to set limits on its individual requests. The transaction row sets limits on the transaction itself. The combined and individual rows apply across all transactions or all requests.
Press Tab or Enter in a cell to accept its grey limit, or enter a custom limit. **Apply thresholds**
adds the selected cells together, updating an existing rule with the same target,
metric and comparison. A zero-error baseline suggests zero errors.
The helper lists the latest three eligible runs of the selected test first,
then up to three from other tests. For All Individual it uses the worst member
(maximum for upper limits, minimum for peak RPM). Older result bundles offer
only measurements recoverable from their stored statistics. Save the edited project to use the same
thresholds in CI.

See [Metric tags](metric-tags.md) for inherited dimensions, request metadata and filtered thresholds.
