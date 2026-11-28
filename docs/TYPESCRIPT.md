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
command line, use `bt import-k6 script.js --out converted.ts`.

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
Each uses the declarations bundled with BreakTest. If you supply a custom
`tsconfig.json`, the action preserves it and writes a local type entry in
`node_modules/breaktest`. Run the action again if a package manager removes that entry.


Only the `breaktest` module and relative imports (`"./shared/headers"`, no extension) work: no
npm packages, no Node APIs, no cyclic or dynamic imports, no top-level `await`. The engine strips
the types itself. `bt check` evaluates the configuration and reports problems before any flow runs. Supply configuration inputs with `--param NAME=VALUE` or `--param-file file.json`. Calls to `env()` use their fallback when no input is supplied; `bt check --typecheck` also
runs the project's `tsc`. `bt validate <project>` runs every flow once and shows each request’s response time and received bytes.
`bt run <project> --test load` prints a progress row about every five seconds. Average response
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

## Profiles, variables, tests

A **profile** holds how requests are sent (`http`: `baseUrl`, `version` `"auto" | "1.1" | "2" | "3"`,
timeouts, `maxConnectionsPerHost`, `proxy`, `hosts`, `auth`, `clientCertificate`, ...), default
`headers`, `cookies`, `variables` (text, numbers or booleans, read as `vu.vars.name`) and `files`.
DNS uses the system resolver by default. Set `http.dnsFamily` to `"ipv4"` or `"ipv6"` to restrict connection addresses. The default `"auto"` accepts both families. Set `http.dnsServer` to a resolver IP
(optionally with a port, such as `127.0.0.1:5353`) to direct queries there.
Set `http.dnsPerUser: true` to give each VU a separate DNS cache. Each VU resolves
a hostname on first use and can reuse the result for later requests. With the system resolver, the OS can answer from its own cache. A literal
IP in `http.hosts` bypasses DNS, while a hostname mapping resolves the mapped name.

One profile is `default: true`; a test names another with `profile`, and a flow's options can too.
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
- optional `maxUsers` on the test caps concurrent users across all entries. Each entry can also
  set its own `maxUsers`. Closed users wait for capacity within their scheduled window. If the window ends first, the user never starts. Open
  arrivals are dropped and counted when either limit is full. Omit either limit for no cap at that scope;
- also `name`; a test can run its flows `order: "sequence"` and has
  `setup` and `teardown` flows.

Each closed-model iteration starts with a fresh virtual user by default. Set
`newUserEachIteration: false` on the flow to reuse the user across iterations.
Each user runs setup and teardown and starts with its configured variables, fresh script state,
and new connections. A closed test entry can override the flow setting. Open arrivals already
create one user per arrival. To delay a flow, start its stages with zero users (or zero arrivals)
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
the flow's `setup`, and every later iteration reads the next row (`vu.vars.email` above); use `{ file, order, sharing, onEnd, ... }` instead of a plain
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

## Requests

`vu.get|post|put|patch|delete(url, options)` and `vu.request(method, url, options)` send a request
and resolve to a response. A path starts from the profile's `http.baseUrl`; a full URL is sent
as it is. Options:

| Option | |
|---|---|
| `name` | the name in the results |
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

Both samplers record request samples under the current transaction. Add them from **Samplers** in Studio or call them directly in a flow.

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

- **Sending** accepts a hostname or IP and port. A hostname with several addresses starts at the first. While that address refuses datagrams and has never answered, the next operation with exclusive use of the socket tries the next address. This includes a send-only operation on an idle socket. A send that retries on the new address counts the bytes written to both addresses. If switching addresses fails, an ephemeral-port socket keeps its original endpoint. A fixed-port socket must release its port before rebinding. If that rebind fails or is cancelled, supply the host and port again on the next send to reopen the ID. Datagrams sent before the move are lost, so prefer an IP address when only one address family is served. Strings encode as UTF-8. An `ArrayBuffer`, typed array, or `DataView` supplies the exact bytes of the buffer or view. Hex byte literals work directly, as in the matcher above.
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
- Every incoming data message records a zero-duration custom sample named `<connect name> / message` in load runs and validation. These appear under custom samples and stay out of request counts and response times. Set `incomingSampleName` to group samples under a fixed name, or set `countIncoming: false` to turn them off. Explicit sends and receives still record their own samples.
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
  listeners: { challenges: { eventName: "challenge" } },
});
try {
  const handler = await vu.background({ key: "answer", onIterationEnd: "wait" }, async bg => {
    const challenge = await bg.sseReceive({ socketId, listener: "challenges", timeout: "5s" });
    if (challenge.ok) await bg.post("https://shop.example.test/answer", { body: challenge.text() });
  });
  await vu.post("https://shop.example.test/orders", { body: key });
  const receipt = await vu.sseReceive({ socketId, match: { eventName: "receipt", exact: key } });
  if (receipt.ok) vu.vars.lastReceiptId = receipt.extracted.eventId ?? "";
  await handler.join();
} finally {
  await vu.sseClose({ socketId });
}
```

- **Connections.** Socket IDs belong to a VU and can span iterations. Connect defaults to GET and accepts a method, headers, and a text or binary request body. HTTP/1.1 and negotiated TLS HTTP/2 streams share the VU’s cookie jar with HTTP requests. Use the final stream URL. A redirect is returned as a failed connect with its status and headers.
- **Matching.** A string searches for a substring of the assembled UTF-8 data. An object can combine `eventName`, `eventId`, `exact`, `contains` and a Rust `regex`. The first matching event completes the receive. Earlier unrelated events remain available. Each named listener has its own queue starting at connect. Heartbeat comments never satisfy a wait. Use `.text()` or `.json()` to read event data. The default type is `message`, and the last event ID carries over until the server changes or clears it.
- **Metrics.** Connect measures time to headers. Receive measures time spent waiting, including an immediate hit in the queue. Additionally, each arriving event records a zero-duration custom sample named `<connect name> / <event type>`, outside request counts and response times. The first 32 event types for a connect sampler name get their own name, shared across VUs and reconnects in the run. Later types are recorded as `<connect name> / other`. Set `incomingSampleName` to group arrivals or `countIncoming: false` to keep only the explicit sampler metrics.
- **Timeouts and disconnects.** Connect and receive default to 10 seconds. A required wait times out with status 408. Set `failOnTimeout: false` for a successful empty 204 on timeout. After the peer disconnects, complete queued events remain available and a wait with no matching event fails immediately. Reconnect explicitly with `sseConnect` and a `Last-Event-ID` header to resume from an ID. The server’s `retry:` field does not schedule a connection. Reopening an ID replaces the old stream by default. Use `existingSessionAction: "reuse"` to keep a live stream or `"fail"` to reject a duplicate.
- **Limits.** Each VU supports 64 named streams, with up to 16 named listeners per stream. Each queue retains up to 4,096 events or 8 MiB of event data and metadata. Overflow empties the queue and fails the next receive on it. Events that arrive before that receive are not kept, so a queue the flow never reads holds no memory. The parser’s default size limit is 1 MiB per event, configurable via `maxEventBytes`. Identity, gzip and deflate encodings support incremental delivery.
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
row of the profile's CSV files (the next one each iteration), the flow's `overrides.variables`, and each value a request
extracts. Read it anywhere (headers, query, path, `json`, sleep bounds); assign `vu.vars.x = "..."`
to set one. A header, query value or path that is `undefined` fails the request with an error
that names it, which usually means the extractor that should have set it found nothing.
`vu.state` is a mutable object of the user's own (give `state: () => ({...})` in the flow's options
for a typed one). `vu.id` and `vu.iteration` identify the user and the loop.

### Helpers

Besides `vu`, flows have these globals (declared in `packages/breaktest/index.d.ts`, so they
type-check). `atob`, `btoa`, `crypto`, `URL`, `URLSearchParams`, `TextEncoder`, `TextDecoder`,
`structuredClone` and `console` are the standard ones.

- `hash(algorithm, data, encoding?)` and `hmac(algorithm, key, data, encoding?)`: MD5, SHA-1,
  SHA-256, SHA-384, SHA-512; `data` is text or bytes; `encoding` is `"hex"` (default), `"base64"`
  or `"bytes"`.
- `format(date, pattern)` and `parseDate(text, pattern)`: Java pattern letters (`yyyy-MM-dd HH:mm`).
- `cookies` (also `vu.cookies`): `get(name, url?)`, `set({ name, value, domain, path?, secure? })`, `clear()`.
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

## Where to look next

- [Execution contract](typescript/EXECUTION-CONTRACT.md): the exact semantics of errors,
  `after`, parallel scopes, retries, background work and response lifetime.
- [`packages/breaktest/index.d.ts`](../packages/breaktest/index.d.ts) and
  [`native.d.ts`](../packages/breaktest/native.d.ts): every option and its type.
- [`examples/`](../examples): a purchase flow, a shop with CSV and shared transactions, multipart
  uploads, and the 97-request BenchMark Rust reference flow.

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

Use `request` or `transaction`. Omitting `name` pools all completed samples
of that kind (**All Combined**), including samples from setup and teardown. An exact name pools
that name across flows and parents. For **All Individual**, omit the name and
set `aggregation: "individual"`. Each observed name gets its own measurement
and verdict, and any failed member fails the test. For example,
`{ scope: "request", aggregation: "individual", metric: "errorPct", lt: 1 }`
checks each named request independently. Percentiles use the merged histogram in the
test's configured precision. Response-time metrics (milliseconds) are `minMs`,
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

In Studio, select the test and open **Thresholds → Open threshold grid**.
Choose a saved CLI or Studio run and adjust the headroom (default 25%).
Expand a transaction to set limits on its individual requests. The transaction row sets limits on the transaction itself. The combined and individual rows apply across all transactions or all requests.
Click a grey limit to accept it, or enter a custom limit. **Apply thresholds**
adds the selected cells together, updating an existing rule with the same target,
metric and comparison. A zero-error baseline suggests zero errors.
The helper lists the latest three eligible runs of the selected test first,
then up to three from other tests. For All Individual it uses the worst member
(maximum for upper limits, minimum for peak RPM). Older result bundles offer
only measurements recoverable from their stored statistics. Save the edited project to use the same
thresholds in CI.
