# Features and their JMeter equivalents

One entry per feature: the YAML, what it does, and the JMeter element or function it
replaces. Each work package of [PLAN-PARITY.md](PLAN-PARITY.md) adds to its own section, so
that this file is the reference for people, for the importer and for coding agents.

Entry format:

```
### <feature>
JMeter: <element or function>
<two or three lines of YAML>
<what it does, and anything that differs from JMeter>
```

## Projects

### Project folder
JMeter: one .jmx with its CSV files and scripts beside it
```
shop/
  breaktest.yaml        # settings, header profiles, profiles and tests
  flows/checkout.yaml   # one flow per file: name, setup, steps, teardown; id = file name
  shared/home.yaml      # one shared block per file: steps; run with `call: home`
  data/  scripts/  recordings/  responses/
```
A folder with a `breaktest.yaml` is a project. `bt check shop`, `bt run shop` and Studio's
Open folder take the folder or its `breaktest.yaml`. Flows and shared blocks are found in
`flows/` and `shared/`, so adding one never touches the manifest; they can still be written
inline in `breaktest.yaml`, but an id is used once. Every relative path in a project (CSV
files, scripts, uploads, `include`) is resolved from the project folder, whichever file it is
written in. Diagnostics point at the file and line where the problem is. A single YAML file
plan still works as before. Editor schemas: `bt schema`, `bt schema --flow`,
`bt schema --fragment`.

## Templates and functions (WP0, WP5)

### Variables
JMeter: `${name}`
```yaml
path: /orders/${orderId}
```
A variable that is not set stays as `${name}` in what is sent, so the gap is visible. Names
use letters, digits and `_`, inside the name also `-` and `.`; `$$` writes a literal `$`.

### Function calls
JMeter: `${__function(...)}`
```yaml
headers: { X-Name: "${upper(${name})}" }
```
An argument is text and may hold further `${...}`. Quote it (`'a, b'`) to keep commas,
brackets or outer spaces. `bt check` reports unknown functions and wrong argument counts.
Native functions are listed below. Adding one: a line in
`crates/bt-plan/src/functions.rs` (name, argument count, summary), the implementation in
`crates/bt-engine/src/functions.rs`, and an entry here.

### Expressions
JMeter: `${__groovy(...)}`, `${__jexl3(...)}`
```yaml
headers: { X-Next: "${= Number(vars.get('count')) + 1 }" }
```
A JavaScript expression; its value is used as text. A plan without expressions and scripts
never starts the script engine.

### Native functions (WP5)
JMeter: function calls such as `__Random`, `__UUID`, `__time`, `__V`, and `__P`.
All calls are resolved at plan compilation. None starts V8. Invalid runtime arguments
produce a failed `Template function` sample; malformed calls/argument counts fail `bt check`.

| Function | Meaning / example | JMeter counterpart |
|---|---|---|
| `random(min,max)` | Inclusive signed integer range: `${random(1,100)}` | `__Random` |
| `randomString(length,chars)` | Characters sampled with replacement; omitted chars use ASCII letters/digits | `__RandomString` with explicit alphabet |
| `uuid()` | Random UUID v4 | `__UUID` |
| `time()`, `time(format)` | Epoch milliseconds, or local date using a Java-style pattern | `__time` |
| `timeShift(format,shift[,base])` | Add ISO duration, e.g. `${timeShift(yyyy-MM-dd,P2D)}`; optional base in that format | `__timeShift` |
| `epochMs()`, `epochSeconds()` | Unix clock in milliseconds/seconds | `__epochMilliSeconds`, `__time(/1000)` |
| `urlEncode(x)`, `urlDecode(x)` | UTF-8 form URL encoding (`+` means space) | `__urlencode`, `__urldecode` |
| `base64(x)`, `base64Decode(x)` | Standard Base64 of UTF-8 text | Base64 functions/scripts |
| `digest(algorithm,x)` | Lowercase hex; MD5, SHA-1, SHA-256, SHA-384, SHA-512 | Digest functions/scripts |
| `escapeHtml(x)`, `unescapeHtml(x)` | Escape/decode HTML entities | `__escapeHtml`, `__unescapeHtml` |
| `char(code,...)` | Unicode scalar code points; surrogate code units rejected | `__char` for ordinary characters |
| `lower(x)`, `upper(x)` | Unicode case conversion | `__lowercase`, `__uppercase` |
| `substring(x,from[,to])` | Zero-based character indices, exclusive end | `__substring` (non-BMP indexing differs from Java UTF-16) |
| `replace(x,from,to)` | Literal replacement | string replacement scripts |
| `length(x)` | Unicode character count | string length scripts |
| `sum(a,b,...)` | Finite floating-point sum | arithmetic scripts |
| `pick(a,b,...)` | Uniform selection from arguments | random choice scripts |
| `env(name[,default])` | Environment value or default/empty | environment scripts |
| `param(name[,default])` | CLI parameter or default/empty | `__P`; import supplies JMeter's default `1` |
| `var(name[,default])` | Computed variable lookup; missing becomes `${name}` unless a default is supplied | `__V`; import supplies JMeter's fallback |
| `defined(name)` | `true` if the variable exists, including an empty value | `__isVarDefined` |
| `iteration()`, `user()` | Zero-based iteration and one-based VU number | context variables/scripts |
| `store(name,value)` | Set a variable and return the same value | optional result-variable argument on JMeter functions |

Arguments can contain nested calls and variables. Use quotes around commas and literal
outer whitespace. Escape a quote/backslash inside a quoted argument with a backslash.
Profile values also evaluate templates once when each user starts, in declaration order.
No global replacement pass re-evaluates the resulting text.

Date patterns cover numeric years/months/days/hours/minutes/seconds, `SSS`, English month
and weekday names, AM/PM and explicit numeric offsets (`XX`, `XXX`). Quoted literals and
`YMD`, `HMS`, `YMDHMS`, `/divisor` time formats work. Unsupported pattern tokens fail
explicitly; single `X` and arbitrary locales are not claimed as compatible. ISO shifts
support days, hours, minutes and fractional seconds, including negative durations.
UUIDs/random values are for test data, not cryptographic secrets.

### Parameters from the command line
JMeter: `-Jname=value`, `__P`.
```bash
bt run plan.yaml --params parameters.yaml --param environment=staging
bt validate plan.yaml --param environment=staging
bt check plan.yaml --format json
```
Parameter files are JSON or YAML scalar mappings. Repeated `--param` overrides the file
and earlier flags; values can contain `=`. Check output lists parameter names, not values.
Access them with `${param(environment,local)}`. Computed names are listed as such.

### Native conditions
JMeter: simple If/While conditions.
```yaml
- if:
    condition: '${state} == "ready" && defined(token)'
    then:
      - request: {path: /next}
```
`==`, `!=`, numeric `< <= > >=`, `contains`, and `matches` support `&&`, `||` and
parentheses. Equality compares rendered text, except against a bare number literal
(`${n} == 0`), where two numbers compare as numbers (`0.0 == 0`), as in JavaScript and JEXL;
a quoted literal (`'01234'`) always compares as text. Ordering requires finite numbers.
`matches` uses the same regular expressions as extractors (Java syntax, `${...}` allowed)
and matches anywhere in the text. `defined(name)` and boolean templates are supported.
Literal regexes compile once.
Other expressions keep the JavaScript path. A native-only plan starts no V8 engine.

## Requests (WP1)

### Connection limits and wire headers
```yaml
defaults:
  http:
    maxConnectionsPerHost: 6
```
Parallel HTTP/1.1 requests share a per-user, per-origin connection limit (default six).
Waiting for a slot is excluded from response time and response timeout. HTTP/2 and
HTTP/3 multiplex streams on one connection. Sequential plans allocate no semaphore unless
an explicit limit is configured. Different proxy/source/host-resolution settings use
separate pools; equivalent scoped settings reuse their pool.

HTTP/1.1 sends user header names with their original spelling, including the first request
on a negotiated HTTPS connection and headers changed by JavaScript. Case-insensitive
header merging still applies: request headers override profiles and defaults. HTTP/2 and
HTTP/3 send lowercase names as required by those protocols.

### Redirects
JMeter: HTTP Request "Follow Redirects" / "Redirect Automatically"
```yaml
defaults:
  http: {followRedirects: true}      # every request
flows:
  main:
    steps:
      - request: {path: /login, followRedirects: false}   # this one sees the 302 itself
```
Redirects are not followed unless asked: without `followRedirects: true` on the request or
in `defaults.http`, a 301, 302, 303, 307 or 308 is the response the assertions and
extractors see. When followed (at most 10), the sample sums the exchanges and `url` is the
URL that answered. JMX import writes `followRedirects: true` on every sampler that follows
or automatically redirects; HAR and curl imports write the setting in `defaults.http`.

### Response retention and reporting
JMeter: HTTPSampler response processing mode and `Sampler.ignore_policy`.
```yaml
defaults:
  http: {response: keepOnError}
flows:
  main:
    steps:
      - request: {path: /health, response: discard, report: onError}
      - request: {path: /download, response: keep, report: never}
```
`response` accepts `discard`, `keep`, or `keepOnError`, on a request or in HTTP defaults.
When omitted, the engine buffers bodies only for extractors, assertions, scripts, or
validation inspection. Analysis always receives the body it needs; explicit `discard`
then removes it before result storage/inspection. `keepOnError` keeps HTTP failures and
assertion/script failures; successful bodies are discarded. Without body analysis it
streams successful responses without buffering. Retention is bounded to 16 MiB, with
result details capped at 64 KiB. Successful bodies are not added to the results database.

`report` defaults to `always`; `onError` omits successful requests and `never` omits all
requests from metrics, CSV/database rows and sample events. The request, its extractors,
assertions and hooks still execute. Ignored failures do not mark a parent transaction as
failed or contribute bytes, matching the fork, but still obey workload `onError` actions.

### Scoped connection and manager settings
```yaml
- request:
    url: https://service.test/api
    proxy: {url: 'http://127.0.0.1:8080'}
    sourceAddress: 127.0.0.1
    hosts: {service.test: 127.0.0.1}
    auth: [{url: 'https://${host}/', username: '${user}', password: '${password}'}]
    cache: true
    cacheExpires: false
```
Requests can override proxy, source address, fixed host addresses, authentication and
cache settings. Auth URL prefixes and credentials accept variables; an empty prefix matches every URL. An empty auth list
clears inherited authentication. Fixed hosts merge with defaults. Proxy and source-address
settings must be literal; HTTP proxies support Basic proxy authentication and HTTPS
CONNECT. `cacheExpires: false` keeps conditional revalidation but disables fresh-cache
shortcuts. Cache defaults to disabled, and expires handling defaults to enabled.

JMX import maps scoped HTTP defaults, sampler proxy/source settings, static DNS mappings,
Basic/Digest authorization, cache enablement/expires behavior, response processing and
ignore policies. Custom DNS resolvers, DNS/auth/cache reset-on-iteration options, cache
size limits, constrained auth realms/domains, dynamic proxy/source values and response-MD5
modes receive explicit review notes. Legacy BASIC_DIGEST authorization maps to Basic with
a review note; unsupported auth mechanisms remain review items. Manager settings stay in
their original scope and do not leak into sibling thread groups. Embedded-resource
fetching remains a review item.

## Flow control (WP2)

`sample` uses the existing JavaScript engine; the other new controllers run natively.

```yaml
seed: 42                         # optional reproducible per-user random stream
fragments:
  login:
    steps:
      - request: {path: /login}
flows:
  prepare: {steps: [{request: {path: /prepare}}]}
  cleanup: {steps: [{request: {path: /cleanup}}]}
  shop:
    setup: [{request: {path: /session}}]
    teardown: [{request: {path: /logout}}]
    steps:
      - call: login
      - group:
          name: Browse           # no transaction timing/sample
          steps:
            - once: [{request: {path: /welcome}}]
            - repeat:
                count: 3
                index: i         # zero-based; remains available after the loop
                steps:
                  - if: {condition: '${i} == "1"', then: [{stop: next}]}
                  - request: {path: '/item/${i}'}
      - percent: {of: 30, steps: [{request: {path: /optional}}]}
      - choose:
          by: weight
          options:
            - {weight: 70, steps: [{request: {path: /browse}}]}
            - {weight: 30, steps: [{request: {path: /buy}}]}
      - timeBox:
          for: 2s
          steps: [{think: 100ms}, {request: {path: /poll}}]
      - sample: {name: Compute, script: {inline: 'vars.set("ready", "yes");'}}
      - dummy: {name: Stub, status: 200, body: ok, latency: 5ms}
tests:
  load:
    setup: [prepare]              # named flows, one user each, sequentially
    teardown: [cleanup]
    workloads: [{flow: shop, users: 10, iterations: 5}]
```

| Step/setting | Behavior | JMeter counterpart |
|---|---|---|
| `fragments` / `call` | Shared compiled steps with caller variables; checks reject missing targets and recursive call/include chains | Test Fragment / Module Controller |
| `group` | Named untimed container; emits no sample | Simple Controller |
| `once` | At most once per user, only during its first iteration, even if nested in a loop | Once Only Controller (nested-loop reset differences are reviewed on import) |
| `percent` | Independent probability on each visit, 0–100 | Percentage Throughput Controller; exact-count distribution differs |
| `choose.by: weight` | Select one option proportionally to finite nonnegative weights; sum must be positive | Weighted Switch |
| `choose.by: random` | Select one option uniformly | Random Controller |
| `choose.by: roundRobin` | Visit options in order, advancing per user across iterations | Interleave Controller |
| `choose.by: value` | Exact rendered `value`/`when` match; otherwise optional `default: true`, otherwise no-op | Named switch |
| `choose.by: switch` | JMeter-compatible mixed index/name selection: empty or out-of-range decimal index selects the first child; unknown name selects the default, otherwise no-op | Switch Controller |
| `timeBox` | Repeat until the deadline; cancel the current async step on expiry | Runtime Controller (cancellation difference is reviewed) |
| `repeat.index` | Set a zero-based index variable before each pass | Loop Controller index |
| `stop` | `iteration`, `user`, `test`, `loop` (break), `next` (continue nearest loop) | Flow Control Action |
| `sample` | Time a script and record exactly one request-like success/failure; `fail()` propagates workload error policy | JSR223 Sampler; script translation remains WP7 |
| `dummy` | Synthetic status/body/delay sample, no HTTP; status >=400 fails and applies workload error policy | Dummy Sampler (plugin-specific success/time settings need review) |
| Flow `setup` / `teardown` | Same user/session/variables, once before iterations and after completion or graceful stop/duration expiry | User lifecycle |
| Test `setup` / `teardown` | Separate users, before workloads and after they drain; test setup failure stops load but still runs teardown | setUp / tearDown Thread Groups |

Lifecycle requests use the ordinary engine, CSV/DB writers and validation events. Test
setup does not consume workload duration. Teardown runs after graceful stops, not process
kill/crash. Per-user setup uses the workload error policy; test lifecycle uses stop-test
on error. Setup variables are local to their user; test setup does not implicitly
export variables to workload users. `newUserEachIteration` retains its existing connection-
reset behavior; lifecycle steps still run once per scheduled user.

`stop loop/next` is validated through calls/includes against the nearest enclosing repeat,
while, forEach or timeBox. In parallel branches, running branches drain and the strongest
abort wins (test > user > iteration > break > continue). Test stop prevents new iterations;
already running iterations drain. Native busy loops yield periodically so timeBox deadlines
can fire. Synchronous JavaScript cannot be preempted here; script limits belong to WP6. A
timeBox pass that never waits (no request or pause, say an `if` that was false) waits 1 ms
before the next pass, so it does not spin a core until the deadline.

Synthetic samples participate in transaction errors/byte totals. Dummy bodies appear in
validation details, and failed dummy samples can be stored with those details. A deadline
can cancel an unfinished request/transaction before it produces a completed sample.

State: no new per-user fields. `once` and round-robin each allocate one 8-byte cursor in the
existing scoped-data vector, with its shared reserved workload slot. Other native flow
controllers add no persistent per-user storage. Fragments and compiled regexes are shared.
A seeded stream is reproducible for the same user IDs and control path; concurrent user
assignment/timing is not guaranteed to be identical across runs.

JMX module targets may be ordinary controllers as well as test fragments. Conversion
specializes a fragment for the caller's scope and shares identical specializations, rather
than inheriting unrelated headers from the target's original ancestors. Source element
counts remain once per element; emitted request/script counts include copied specializations.
Missing/ambiguous module paths emit unresolved calls that fail `bt check`. Loop variable
names are encoded injectively (UTF-8 hex) to preserve spaces, punctuation and case without
creating invalid YAML variable names. References inside untranslated scripts still need WP7.

Plugin-specific weighted-switch/ForEach mappings, random-order-all-children, critical
sections and wait-for-value remain reported as pending; no substitutes are silently emitted.

### Background (fork controller)
JMeter: the BreakTest fork's Fork Controller.
```yaml
- set: {playing: "true"}
- background:
    name: Keep alive
    onIterationEnd: stop        # stop (default) | cancel | wait | keep
    ifRunning: skip             # skip (default) | restart | wait
    onError: continue           # continue (default) | stop | endIteration | endIterationNow
    onTestEnd: stop             # stop (default) | cancel
    steps:
      - while:
          condition: ${playing} == 'true'
          steps:
            - request: {path: /keepalive}
            - think: 5s
- request: {path: /watch}
- set: {playing: "false"}
```
The steps run beside the rest of the flow, for the same user: they share its variables,
cookies and connections, as the fork's worker shares the thread's variables. `stop` lets the
request in flight finish and be recorded, then ends before the next step at any depth, and
ends a pause at once; `cancel` drops the request in flight unrecorded. `wait` holds the
iteration's end until the background is done. `keep` lets it run on into the user's next
iterations, also during pacing waits, unless the workload has `newUserEachIteration` (then it
ends as `onTestEnd` says). `ifRunning` applies when the step is reached while its earlier start
still runs, such as in a loop or with `keep`.

A failure in the background follows its own `onError`, never the workload's `onError`:
`endIteration` ends the user's iteration before the main flow's next step, `endIterationNow`
at once. Script `stop.*()` and `stop` steps end the background only; `stop: loop`/`next` must
have a loop inside the background (`bt check`). Background requests are recorded without an
enclosing transaction: a transaction the background stands in does not wait for it or count
it. The user's teardown runs after its backgrounds have ended. A validation stopped from the
Studio cancels them.

State: a plan without `background` adds one pointer per user and nothing on the request
path. With one, each user holds its list of running branches; a branch costs its own future,
no thread.

JMX: Fork Controller maps to `background` with its iteration-end, running, error and final-stop
options. The fork's structured If/While conditions (`conditions` with `conditionMatch` all or
any) become native conditions, or JavaScript for the negated operators. bzm Parallel Controller
(`ParallelSampler`) becomes `parallel`, each child a branch, at most `MAX_THREAD_NUMBER` at once
when limited (otherwise all at once), inside a transaction named after it with `PARENT_SAMPLE`.

## Retry and end if failed (WP14)

From Gatling (`tryMax`, `exitHereIfFailed`); JMeter has no standard element for either.

### Retry
JMeter: none (plugin retry controllers; none in the corpus, so the importer maps nothing).
```yaml
- retry:
    times: 3                 # attempts after the first: at most 4 runs
    wait: 500ms              # between attempts; or {min: 200ms, max: 2s} random
    backoff: 2               # optional: multiply the wait after each attempt (500ms, 1s, 2s)
    report: all              # all (default) | last
    steps:
      - request: {path: /pay}
```
The steps run again when one of them fails, up to `times` more. **A failure** is anything
the workload's `onError` reacts to: a request (whatever its `report`), `sample`, `dummy` or
`script` step that fails, including in a transaction, loop, `if`, call or `parallel` branch
inside the retry. Template function errors are recorded but, as outside a retry, are not
failures. Inside a retry the first failure ends the attempt at once, whatever `onError`
says: the rest of the attempt does not run (running `parallel` branches drain first). When
the last attempt fails, the workload's `onError` applies at the retry, as for one failed
request; in an enclosing retry that fails its attempt, in a `background` its own `onError`.

Variables set by a failed attempt stay. `stop` steps and script `stop.*()` inside a retry
are not failures: they end the retry and the iteration, user or test as usual, with no
further attempt; `stop: loop`/`next` pass through to the enclosing loop. The wait is drawn
before each new attempt (`backoff` multiplies the first wait by `backoff^(n-1)` before
attempt `n+1`); a validation run does not wait, as with `think`. A `background` started
inside an attempt is not part of it: its failures follow its own `onError` and its results
carry no attempt.

**How attempts are recorded.** Each result recorded inside a retry carries its attempt
number, 1-based, from the innermost retry: requests, samples, dummies, failed script steps
and transactions inside the attempt.
- CSV (`--csv`): plans with a `retry` get a last column `attempt`, empty for results outside
  any retry. Plans without one keep the usual columns.
- `--events`: sample events of an attempt have `"attempt": n`; other samples have no field.
- BreakTest DB and the summary: no attempt number (Phase E). Every recorded attempt counts as
  its own result in counts, errors and percentiles.
- `report: all`: every attempt is recorded, failed ones as failures. `report: last`: only
  the last attempt (the one that passed, or the final one) is recorded; earlier attempts are
  left out of the summary, live counts, CSV, events and the database, as `report: never`.
  Their results are held per attempt until it ends, then written with the time they
  happened. In nested retries an outer `report: last` drops a whole outer attempt, inner
  attempts included.

A transaction around a retry takes the outcome of the last attempt (it fails only if that
attempt failed or something else in it did); its time includes all attempts and waits. Its
bytes count every recorded attempt (with `report: last` only the last). A transaction inside
a retry is a result of each attempt.

`bt check`: `times: 0` warns (no retry), `backoff` below 1 or not a number is an error and
without `wait` a warning, a random `wait` with max below min is an error, no steps warns.

### End if failed
JMeter: none (the thread group's "Action on sampler error" acts at once, see `onError`).
```yaml
- request: {path: /login}
- endIfFailed: iteration     # iteration | user | test
- request: {path: /account}
```
Ends the iteration (`iteration`), the user after its teardown (`user`), or the test
(`test`: running iterations drain, teardowns run) when a failure (as above) happened in the
user's current iteration so far, setup and teardown counting as iterations of their own. A
retry that ended in a passing attempt is not a failure; one whose attempts all failed is.
Failures in a `background` do not count (they have their own `onError`); `endIfFailed`
inside a background, also through a call or include, is a `bt check` error. With
`onError: continue` this lets a flow go on after a failed optional request and still stop
before the steps that need an earlier one.

State: a plan without `retry` or `endIfFailed` pays nothing per request; the recorder looks
for an attempt only when the plan has a `retry`. `retry` keeps its attempt on the stack of
the running step (a task-local, as `background` branches); `report: last` holds an attempt's
results until the attempt ends. `endIfFailed` notes failures in one byte per user, set only
when the plan has one; it fits in the user's existing padding (the per-user struct stays at
608 bytes).

## Workload (WP3)

### Stages, closed model
JMeter: Ultimate Thread Group, Concurrency Thread Group, stepping thread groups
```yaml
- flow: shop
  stages: [{ rampTo: 50, over: 1m }, { hold: 5m }, { rampTo: 0, over: 30s }]
```
Replaces `users`/`rampUp`/`duration`. `rampTo` changes the number of users evenly over `over`
(0 by default: at once); `hold` keeps it. Users leaving on a ramp down, latest-started first,
finish their iteration. The run ends with the stages; if they end at 0 users, the last ones
finish their iteration first. The schedule is worked out at plan compile.

### Stages, open model
JMeter: Arrivals Thread Group / Free-Form Arrivals schedule
```yaml
- flow: browse
  stages: [{ rampRate: 50/s, over: 2m }, { rate: 50/s, for: 10m }, { rampRate: 0/s, over: 1m }]
```
Replaces `rate`/`duration`. `rate` holds a rate `for` a time, `rampRate` changes it evenly
(from 0 at the start), `hold` keeps the current one. `arrivals` and `maxUsers` still apply.

### Workloads one after another
JMeter: Test Plan "Run Thread Groups consecutively"
```yaml
tests:
  load: { order: sequence, workloads: [...] }
```
Each workload starts when every user of the one before it has finished. `together` (default)
starts them all with the run.

### Start delay
JMeter: Thread Group "Startup delay"
```yaml
- { flow: shop, users: 10, duration: 5m, startAfter: 30s }
```
Waits before the workload starts: from the run start, or in a sequence from the end of the
workload before. `duration` and `stages` count from the delayed start.

### Target rate for a workload
JMeter: Constant Throughput Timer, Precise Throughput Timer (at thread group level)
```yaml
- { flow: shop, users: 20, duration: 10m, maxRate: 600/min, rateScope: workload }
```
At most this many requests per time; each request waits for its turn. `rateScope: workload`
(default) shares the rate between all users of the workload, like the timer's "all active
threads in current thread group (shared)"; `user` gives each user the rate, like "this
thread only". Turns are evenly spaced, so this is the Precise Throughput Timer's behaviour.

### Throttle step
JMeter: Constant Throughput Timer placed inside a controller
```yaml
- throttle: 120/min                       # or { rate: 120/min, scope: user }
```
Users pass this step at most at the rate, so the steps after it in the same loop run at most
that often. Shared by every user that runs the step (across workloads) unless `scope: user`.
Validation runs do not wait.

### Load from the command line
JMeter: `-J` properties read by the thread group (`${__P(users)}`)
```bash
bt run plan.yaml --users 50 --ramp-up 1m --duration 10m --rate 20/s --workload checkout
```
`--users`/`--ramp-up` apply to closed workloads and turn `stages` into a plain ramp;
`--rate` applies to open workloads and makes the rate constant; `--duration` to both.
`--workload` limits the change to the workload with that name.

## Extract and assert (WP4)

### Extract sources
JMeter: "Field to check" of the Regular Expression Extractor (body, headers, URL, response code, request headers), "Apply to: JMeter Variable"
```yaml
extract:
  code: {from: status}                                  # body (default) | headers | status | url | requestHeaders
  part: {regex: 'x=(\w+)', from: {variable: page}}
```
`from` alone takes the whole text. `url` is the URL that answered, after redirects;
`requestHeaders` is the request head as sent, cookies included (only requests that use it keep
it). `header: Name` reads a response header; with `from: requestHeaders`, a sent one. The older
`source: responseHeaders` still works.

### Extractor order
JMeter: post-processors run in tree order
```yaml
extract:
  inner: {jsonpath: $.inner}
  key:   {jsonpath: $.k, from: {variable: inner}}
```
Extractors of a request run in the order written; a later one can read what an earlier one set. They run before the request's assertions, as JMeter's post-processors do, so an assertion
sees what this response set. With `which: all`, `forEach` gets each match whole, also one
that holds a newline.

### Which match
JMeter: "Match No." (0 random, n, -1 all)
```yaml
extract:
  one: {regex: 'id=(\d+)', which: random}               # first (default) | random | all | <n>
  ids: {jsonpath: '$.items[*].id', which: all}          # one value per line, for forEach
```
`match` is the older spelling of `which`.

### Template: several groups in one value
JMeter: Regular Expression Extractor "Template" (`$1$,$2$`)
```yaml
extract:
  pair: {regex: 'id=(\d+)&name=(\w+)', template: '$2$,$1$'}   # "shoe,42"
```
`$n$` is group n, anything else is literal text. Instead of `group`; works with every `which`.
Added by WP7 for the importer: 115 corpus plans join groups this way.

### JMeter variable names for all matches
JMeter: `name_1` … `name_N`, `name_matchNr` of an extractor with Match No. -1
```yaml
extract:
  ids: {regex: 'id=(\d+)', which: all, compat: jmeterNames}   # ids, ids_1, ids_2, …, ids_matchNr
```
Only with `compat: jmeterNames`; numbered names left from a longer earlier result are removed.
Names the plan never mentions (`${ids_7}`) are kept only when the plan has scripts, which can
read them with `vars.get`.

### Required and default
JMeter: "Default Value", "Use empty default value", fail on no match
```yaml
extract:
  token: {regex: 'name="t" value="(.+?)"', required: true}   # nothing found fails the request
  safe:  {regex: 'x=(\d+)', default: ''}                      # empty default allowed
  keep:  {regex: 'x=(\d+)', required: false}                  # leaves the variable as it was
```
Without `default`, an extractor is required: the request fails with "extractor `token` found
nothing: regex `…` in the body". JMeter leaves the variable unchanged instead; write
`required: false` for that.

### Java and Perl regular expressions
JMeter: Regular Expression Extractor and Response Assertion patterns (ORO / `java.util.regex`)
```yaml
extract:
  id: {regex: '"data":{"id":(\d+)}'}                    # literal `{`, `[\w-_]`, look-around, \1
```
Patterns are compiled with Rust's `regex`; literal `{`, `-` next to `\w` in brackets, `[` in
brackets and `\Q…\E` are escaped first, and look-around or back-references use `fancy-regex`.
All 794 extractor patterns of the corpus compile on the fast engine. A pattern holding `${...}`
is filled in and compiled per request.

### XPath: namespaces, `*:name`, XPath 2 functions, fragments
JMeter: XPath Extractor, XPath2 Extractor (namespaces, "Return entire XPath fragment")
```yaml
extract:
  d:   {xpath: "//*:MPD/*:Period[1]/*:AdaptationSet/@id", which: all}
  set: {xpath: '//d:AdaptationSet', namespaces: {d: 'urn:mpeg:dash:schema:mpd:2011'}, fragment: true}
```
XPath 1.0 plus `*:name` (any namespace) and the XPath 2 functions `lower-case`, `upper-case`,
`ends-with`, `matches`, `replace`, `string-join`, `exists`, `empty`, `abs`. Without
`namespaces`, elements in a default namespace match by plain name and the document's own
prefixes work, as JMeter without "use namespaces"; with `namespaces`, matching is
namespace-aware. A body that is not well-formed XML selects nothing (no HTML tidy).

### Status
JMeter: Response Assertion on "Response Code", "Ignore Status"
```yaml
assert:
  - status: [200, 201]           # also '2xx', or a list of both
  - not: {status: 500}
```
A `status` check replaces the rule that 4xx and 5xx responses fail. A `status` inside `not`
only excludes codes: `not: {status: 500}` still fails a 404, as JMeter does without
"Ignore Status". To accept a 4xx, name it: `status: [200, 404]`.

### Header
JMeter: Response Assertion on "Response Headers"
```yaml
assert:
  - header: {name: Content-Type, contains: json}       # or equals / regex; name alone: present
```

### Contains, equals, regex on any input
JMeter: Response Assertion "Contains", "Substring", "Equals", "Matches", fields to test, JMeter Variable
```yaml
assert:
  - contains: Welcome
    in: body                     # body | headers | status | url | requestHeaders | {variable: name}
  - {equals: '200', in: status}
  - regex: 'order-\d+'
```
`regex` matches anywhere (JMeter "Contains" pattern); anchor it with `^…$` for "Matches".
`equals` without `jsonpath` compares the whole input.

### Not
JMeter: Response Assertion "Not"
```yaml
assert:
  - not: {contains: Error}       # notContains: Error is the same
```
Every key inside `not` must be false, as JMeter negates each pattern.

### Size
JMeter: Size Assertion
```yaml
assert:
  - size: {min: 100, max: 2MB}   # bytes received; KB, MB, GB are units of 1024
```

### Duration
JMeter: Duration Assertion
```yaml
assert:
  - duration: {max: 2s}          # maxDuration: 2s is the older spelling
```

## Data (WP5)

### Counter and random variable
JMeter: CounterConfig, RandomVariableConfig.
```yaml
- counter: {variable: n, start: 1, step: 1, max: 100, perUser: true, format: "000"}
- random: {variable: choice, min: 1, max: 10, perUser: true, seed: 42}
```
Per user, `resetEachIteration: true` begins again at `start` in every iteration of the user
(JMeter: "Reset counter on each Thread Group Iteration"; added by WP7 for the importer). It
uses one more 8-byte cursor per user, only in plans that use it.

Both write a variable whenever the step executes. Counters wrap at the inclusive maximum;
without a maximum overflow fails the test. Counter increments must be positive. `perUser`
defaults true; false shares a cursor across users/workloads executing that source. Formats
are 1–64 zeroes. Seeded random streams repeat for the same user/draw indices, not the Java
RNG's exact sequence. Shared-stream assignment to users depends on scheduling.

### CSV controls
JMeter: CSVDataSet; random-order CSV plugin (review ordering on import).
```yaml
- csv:
    file: accounts.csv
    header: true
    quoted: true
    sharing: workload
    order: random
    seed: 42
    onEnd: stopUser
```
Sharing is `all` (alias `shared`, default), `workload`, or `user` (alias `perUser`).
`header` defaults true when variable names are omitted; with explicit `variables`, true
skips the first record. `header: false` requires explicit names. Quoting defaults true,
including doubled quotes and multiline fields; false treats quotes literally. Delimiters
are one ASCII byte. UTF-8 records must have the expected number of fields.
`order: random` shuffles the source once, optionally seeded; recycling repeats that
permutation. Users share the immutable rows. End behavior is `recycle` (default),
`stopUser`, or `stopTest`. The latter is a normal stop, not a failed request.

Memory: no new per-user struct fields for data steps. Plans with no user/workload data sources allocate
no cursor storage. User data sources use one 8-byte cursor plus a reserved 8-byte workload
index per user; workload-only CSV reserves 16 bytes. A workload source compiled first can also reserve
one extra 8-byte slot before subsequent user-scoped sources. Shared sources keep state on the
compiled program. Random streams derive each draw from seed/index rather than storing a
per-user RNG. Parameter mappings and CSV records are shared by all users.

### Profile files
JMeter: User Defined Variables / property files per environment; a CSVDataSet at the top of
a thread group.
```yaml
profiles:
  acceptance:
    default: true
    variables: {baseUrl: 'https://${host}'}
    files:
      - env/acceptance.yaml            # .yaml / .yml / .json / .xml: values become variables
      - data/users.csv                 # .csv: the first row names the columns
      - {file: data/orders.csv, sharing: user, onEnd: stopUser}   # a CSV with `csv` options
```
A profile names files next to its variables; paths are relative to the plan file (the
project folder in a project) and `bt pack` packs them. The extension of a plain path says
what it is; the mapping form is always a CSV file, with every option of the `csv` step.

Value files: a YAML or JSON file holds a mapping; each value becomes a variable named by
its key, nested mappings by their path (`db: {host: x}` sets `db.host`). A list is an
error; an empty value is empty text. In an XML file the elements under the root are the
variables, nested elements by their path, the trimmed text as value; attributes are
ignored. Values are plain text (`${...}` in a file is not filled in), set when a user
starts, files in order, then the profile's own `variables`, which win on a clash and can
use file values. A name set twice in one file is an error.

CSV files: a user under the profile reads the next row of each file when it starts (so a
flow's `setup` sees it) and again at the start of every later iteration, as a `csv` step
at the top of the flow would. Test `setup`/`teardown` flows read a row too, under the
profile they run with. Only the files of the profile a user runs under are read; a
profile without CSV files costs nothing per iteration (one pointer per user).

`bt check`: variables and columns of profile files count as set (also for
`profile-missing-variable`); a missing file is `missing-file`, a file that cannot be read
or parsed, holds a list, or has another extension is `profile-file`, both at
`profiles.<name>.files[<i>]`.

## Scripts (WP6)

JavaScript on V8, in `script` and `sample` steps, `before`/`after` hooks, `if`/`while`
conditions and `${= ...}` expressions. Types for every object below are in
`apps/studio/src/lib/bt.d.ts`. V8 starts only when the plan has a script.

### Sample result
JMeter: JSR223 Sampler's `SampleResult` (`setSuccessful`, `setResponseCode`, `setResponseMessage`, `setResponseData`, `sampleStart`/`sampleEnd`, `setIgnore`).
```yaml
- sample: {name: lookup, script: {inline: 'result.status = 201; result.body = "..."; if (bad) { result.ok = false; result.message = "why" }'}}
```
`result.name`, `.ok`, `.status` (default 200, or 500 when not ok), `.message`, `.body`
(its length counts as bytes received), `.start()`/`.end()` (default: the whole script) and
`.ignore()` (nothing recorded). A thrown error fails the sample with the error.

### Variables and the request in a `before` hook
JMeter: JSR223 PreProcessor (`vars.put` before the sampler is filled in; `sampler.setPath`, `sampler.getHeaderManager()`).
```yaml
- request:
    path: /pay
    body: {json: {cardNumber: '${card}'}}
    before:
      - script: {inline: 'vars.put("card", nextCard());'}          # runs before ${card} is filled in
      - script: {inline: 'request.setHeader("X-Sig", hmac("HmacSHA256", key, request.body))'}
```
`before` hooks run in order. The request's `${…}` are filled in just before the first hook
that uses `request` (that name appears in its code), or after the last hook if none does. So
a variable an earlier hook sets reaches the same request, as with JMeter's PreProcessors, and
a hook that uses `request` sees it as it will be sent and can change it. Variables set from
then on reach only later steps. Templates are filled in once, so `${__counter}` and
`${= …}` run once per request.

### Response in an `after` hook
JMeter: `prev` in a JSR223 PostProcessor / Assertion (`getResponseCode`, `getResponseDataAsString`, `getTime`, `getLatency`, `getBytes`, `setSuccessful`, `setResponseMessage`).
```yaml
after: [{script: {inline: 'if (response.json().state !== "OK") { response.ok = false; response.message = "not OK" }'}}]
```
`response.status`, `.headers` (lower-case names, repeats joined with ", "), `.header(name)`,
`.body`, `.json()`, `.select(css)`, `.time`, `.latency` (ms), `.size` (bytes received).
`response.ok` starts as the verdict of the request's assertions: setting `false` fails the
request with `response.message`; setting `true` passes it whatever the assertions found.

### Random, UUID, Base64, digests and HMAC
JMeter: `${__UUID}`, `java.util.UUID`, `Base64`, `DigestUtils`, `javax.crypto.Mac` in Groovy.
```js
crypto.randomUUID(); crypto.getRandomValues(new Uint8Array(16)); btoa("text"); atob("dGV4dA==");
hash("SHA-256", text); hmac("HmacSHA256", key, data, "base64"); crypto.subtle.digest("SHA-1", bytes).then(...)
```
Random bytes come from the operating system. `hash` and `hmac` take MD5, SHA-1, SHA-256,
SHA-384, SHA-512 (also Java's `HmacSHA256` names) and give hex, `base64` or `bytes`.
`crypto.subtle.digest` returns a promise as in browsers; it settles before the step ends.

### Dates in Java patterns
JMeter: `SimpleDateFormat` in Groovy, `${__time(pattern)}`.
```js
format(new Date(), "yyyy-MM-dd'T'HH:mm:ss.SSSZ"); parseDate("29/02/2024", "dd/MM/yyyy")
```
The same pattern letters as the `time` function (local time zone). Letters the engine does
not support fail with their name, rather than giving a wrong date.

### Files
JMeter: `new File(...).text`, `readLines()`, `FileWriter(..., true)` in Groovy.
```js
files.read("data/token.txt"); files.lines("data/users.txt"); files.append("out/orders.csv", id + "\n")
```
Paths are relative to the plan's folder. Appends are written in order on one thread of
their own, so a worker never waits on the disk; a later `files.read` on the same thread
sees them, and all are on disk when the run ends.

### The virtual user
JMeter: `ctx.getThreadNum()`, `vars.getIteration()`, `ctx.getThreadGroup().getName()`.
```js
vu.number; vu.iteration; vu.workload; vu.startedAt
```
`vu.number` (alias `vu.id`) counts from 1 across the run; `vu.iteration` from 0.
`vu.workload` is empty in test setup and teardown.

### Cookies
JMeter: `CookieManager` from a script (`ctx.getCurrentSampler().getCookieManager()`).
```js
cookies.get("session"); cookies.get("session", "https://shop.example/cart"); cookies.set({name: "consent", value: "yes", domain: "shop.example"}); cookies.clear()
```
The jar the user's requests use. `get` with a URL gives the cookie that would be sent there.

### XML
JMeter: `XmlSlurper` / `XmlParser` in Groovy.
```js
const doc = xml.parse(response.body); doc.find("//item[price > 5]").map((n) => n.attr("id")); doc.first("//name").text
```
`find(xpath)` uses the XPath engine of the XPath extractor (XPath 1.0, `*:name`); each node
has `.text`, `.xml`, `.attr(name)`, `.find()` and `.first()`. Not well-formed XML throws.

### Shared values
JMeter: `props.get` / `props.put`.
```js
shared.set("token", value); shared.get("token"); shared.remove("token")
```
One map of text for every user on every thread of the run, emptied when the run ends.

### Stop
JMeter: `ctx.getThread().stop()`, `prev.setStopThread`, `prev.setStopTest`, `ctx.setTestLogicalAction(START_NEXT_ITERATION_OF_THREAD)`.
```js
stop.iteration(); stop.user(); stop.test()
```
Ends the script at once (a `try`/`catch` cannot keep it going) and then the iteration, the
user (its teardown still runs) or the test. In a `before` hook the request is not sent.
Not counted as a failure.

### Browser globals
JMeter: `java.net.URI`, `URLEncoder`, `String.getBytes(charset)` in Groovy.
```js
new URL("/a?b=1", base).searchParams.get("b"); new URLSearchParams({q: "x y"}).toString();
new TextEncoder().encode(s); new TextDecoder("windows-1252").decode(bytes); structuredClone(obj); console.log(...)
```
`URL` follows the WHATWG URL standard (the `url` crate); `URLSearchParams` uses form
encoding; `TextDecoder` takes any WHATWG encoding label; `console` writes to `log`.

### Time limit
JMeter: none (a hung JSR223 element hangs the thread).
```yaml
defaults: {scripts: {timeout: 2s}}
```
Each script call may run this long (default 5s). One watchdog thread per run stops a call
that runs over, which counts as a failed step; the user goes on as `onError` says.

Start-up: the scripts are compiled once, for the up-front check. That engine runs test
setup and teardown; the worker threads start from V8's code cache of it rather than
compiling again.

Memory: plans without a script start no V8 and add one 8-byte `None` pointer per user. With
a script, each user has one 48-byte allocation plus a copy of its workload's name (`vu`,
`stop`). Each worker thread has one V8 isolate, shared by its users; the run has one
watchdog thread and, once a script appends to a file, one writer thread.

## Importing a JMX (WP0, WP7)

```bash
bt import-jmx plan.jmx --out plan-folder     # plan.yaml, data/, files/, scripts/, import-report.json
bt import-jmx plan.jmx --dry-run --report    # only the report, as JSON
```

In the Studio, **Open plan…** also accepts a `.jmx`, and **Open JMX…** (⌘⇧I, also in the
command palette) picks one directly. Opening a JMX converts it into a new folder beside it,
`<name>-plan/` (`<name>-plan-2/` when that exists), and opens its `plan.yaml`; the JMX is never
written. A report sheet lists what needs review and what was not converted, grouped by reason;
each line goes to its step. "Show JMX import report" in the palette opens it again.

Reads plain JMX files and BreakTest archives. Every element ends up in exactly one column of
the report: converted, review (converted, with a note), pending (waits for an engine
feature; the report names the work package), unsupported, ignored, disabled.

What is converted today:

| JMeter | Plan |
|---|---|
| Test plan, user defined variables | plan name, variables of the default profile |
| HTTP Request Defaults (server, timeouts, protocol version) | `defaults.http`; the most used server becomes `baseUrl` |
| HTTP Header Manager at any level, headers on a sampler | request `headers`; headers every request shares move to `defaults.headers` |
| HTTP Cookie Manager | cookies on; without one, `defaults.cookies.enabled: false` |
| Thread group, Open Model Thread Group, plugin thread groups with the standard settings; BreakTest tests and workloads | `flows`, `tests` with users, ramp-up, duration, iterations, pacing, error action, new user each iteration; start delay as `startAfter`; BreakTest `threadsPhase(users, seconds)` and open model schedules (`rate`, `random_arrivals`, `even_arrivals`, `pause`) as `stages`; "Run Thread Groups consecutively" as `order: sequence`; `${__P(name,default)}` as its default |
| HTTP request | `request`: method, `path` or `url`, `query`, `form`, raw `body`, `multipart`, file body, `followRedirects: true` when the sampler follows redirects, keep-alive, timeouts, encoding, version |
| Transaction (with BreakTest delay and pacing), Parallel, Loop, If, While, ForEach, Simple controller | `transaction`, `parallel`, `repeat`, `if`, `while`, `forEach`, `group`; simple Groovy and JEXL conditions (`${__groovy("${x}" != "0")}`, `vars.get`, `Math.random() < p`) and the fork's structured conditions become native conditions |
| Fork Controller (BreakTest fork), bzm Parallel Controller | `background` with its options; `parallel` (in a transaction with `PARENT_SAMPLE`) |
| Module, Include, Test Fragment, Switch, Random, Interleave, Weighted Switch, Throughput, Runtime, Once Only controller | `call` with `fragments`, `choose`, `percent`, `timeBox`, `once`; Random Order and Critical Section become a `group` with a review note |
| `__jm__<loop>__idx` | the loop's `index` (Loop controller, thread group) or a counter set in the loop (While, ForEach) |
| Constant, Uniform Random, Gaussian Random, Poisson timer, also with `${variables}`; Flow Control Action pause | `think` before every sampler in the timer's scope |
| Constant Throughput Timer, Precise Throughput Timer | at the top of a thread group or the plan: the workload's `maxRate` (`rateScope: user` for "this thread only"); in a controller or sampler: a `throttle` step there |
| Regex (also templates and "Apply to: variable"), JSON, Boundary, CSS, XPath and XPath2 extractors (namespaces, fragments) | `extract` with `from`, `template`, `which`, `required`, `compat: jmeterNames` |
| Response assertion on body, code, headers, URL, request headers or a variable, with NOT, OR and Ignore Status; Size, XPath, XPath2, JSONPath (also inverted) and Duration assertions | `assert` with `in`, `not`, `status`, `size`, `duration`; an XPath assertion is an XPath extractor with `required: true` |
| Counter (also reset each iteration), Random Variable, User Parameters (one value set) | `counter`, `random`, `set` |
| CSV Data Set | `csv` at its controller entry; the file is copied to `data/` |
| JSR223 and BeanShell pre- and post-processors, JSR223 sampler | hook or `script` step pointing at a placeholder that fails; the original source is saved beside it |
| JSR223 and BeanShell assertions | an `after` hook script, after the post-processor hooks as JMeter orders them; the translation fails the request with `response.ok = false` and `response.message` (JMeter's `AssertionResult.setFailure` / `setFailureMessage`) |

How scope is handled: JMeter applies configuration, timers, extractors and assertions to
every sampler in the subtree where they stand. The importer resolves that and writes each
request with everything that applies to it.

Known differences:
- Disabled elements are left out and counted, not written as disabled steps.
- Scripts are not translated yet (WP6 script API, then WP7/WP10 translation). Supported JMeter
  functions map to WP5 native calls; unknown calls remain visible and fail `bt check`.
- A Constant Throughput Timer inside a controller with several samplers becomes one `throttle`
  at the controller's start with the rate divided by the number of samplers (review note).
  "All active threads" (calcMode 1 and 3) is shared per workload, not across thread groups.
- Groovy conditions comparing quoted text with `<` or `>` are left for review: Groovy compares
  text, a plan compares numbers. Response Assertion "not" together with "or", the response
  message field, and boolean or negated XPath assertions are left for review.
- A Gaussian timer with variables is centred on offset + deviation (a pause cannot go below
  zero); a Poisson timer is an even spread with the same mean.
- Arguments are written as a `query` or `form` table only when that sends the same bytes;
  otherwise they are written raw in the path or body.

Adding a converter: move the element out of `Pending` in `crates/bt-import/src/registry.rs`,
convert it in the matching file of `crates/bt-import/src/convert/`, add it to
`crates/bt-import/tests/fixtures/make_classic.py` with an assertion in `tests/import.rs`,
and add a row above.

WP5 import notes: CSV headers, quoting and workload sharing are mapped; counters and random
variables use native steps at their enclosing controller entry. Nonliteral generator bounds,
reset-on-thread-group-iteration and non-zero-padding formats are explicitly reported for
review rather than guessed. Random CSV plugins are marked for ordering review. Missing
CSV files continue to fail checks; they are never replaced with synthetic data. Simple
native conditions preserve template references; complex Groovy/JEXL conditions still
require WP7 review. Import tests include native calls, nested calls, output-variable side
effects, literal JSONPath dollar signs and scoped data settings.


## Recording, curl import and correlation (WP8)

None of these add to the plan format: they write plans with the requests, `extract` and
`${variables}` described above.

### curl import
JMeter: none (the fork's "Import from cURL")
```bash
bt import-curl 'curl https://shop.example.com/api/cart -H "accept: application/json" --data-raw "{\"item\":7}"' --out plan.yaml
bt import-curl --file commands.txt          # several commands, one per line; `-` reads stdin
```
The command is split as a POSIX shell does (quotes, `$'…'`, `\` and `^` line continuations;
commands separated by newlines, `;` or `&&`, as "Copy all as cURL" writes them), and goes
through the HAR converter, so the plan looks like a HAR import. Without `--out` the plan is
printed. Taken over: `-X`, `-H` (also `@file`), `-d`/`--data`/`--data-ascii`/`--data-raw`/
`--data-binary`/`--data-urlencode` (all forms, joined with `&`, `@file` read beside the plan;
form bodies become `form:`), `--json`, `-G`, `-I`, `-F`/`--form-string` (fields, `@file` uploads
saved to `files/`, `<file` contents, `;type=`, `;filename=`), `-T`, `-u` (with `--digest`) as
`defaults.http.auth`, `--oauth2-bearer`, `-b name=value` as a `Cookie` header (a cookie file is
reported), `-A`, `-e`, `-x` with credentials and `--proxy-user`/`--noproxy` as
`defaults.http.proxy`, `--resolve` as `defaults.http.hosts`, `--connect-timeout` and `--max-time`
as `connectTimeout`/`responseTimeout`, `-L` as `followRedirects: true`, `--http1.1`/`--http2`/
`--http3` as `version`, `--cert`/`--key` as `clientCertificate`, `--url`, `--url-query`.
`-k` is reported (run with `bt run --insecure`); `--compressed` is what the engine does anyway;
output and progress options are ignored; anything else is listed as left out. In the Studio:
Import HAR… (⌘I) → **Paste curl**.

### Correlation rules
JMeter: none built in (the fork's predefined correlations; Correlation Recorder plugin)
```yaml
- request:
    name: /login.aspx
    path: /login.aspx
    extract:
      aspnet_viewstate:
        regex: (?i)<input(?=[^>]{0,600}\sname=["']__VIEWSTATE["'])[^>]{0,600}\svalue=["']([^"']+)["']
- request:
    method: POST
    path: /login.aspx
    body:
      form:
        __VIEWSTATE: ${aspnet_viewstate}
```
`crates/bt-recorder/rules/correlation-rules.json` holds 81 rules in 35 families, ported from
the fork's `predefined-correlation-rules.json`: OAuth and OpenID Connect, ASP.NET, JSF, CSRF
tokens (Django, Rails, Spring, Laravel, meta tags, cookies and headers, Flask-WTF), SAML,
Keycloak, Entra ID, Okta, Salesforce, SAP, ServiceNow, SharePoint, Drupal, WordPress, Magento,
Liferay, Atlassian, PeopleSoft, Oracle ADF, Siebel, SignalR, CAS, Cognito, Jenkins, Matrix and
generic JSON tokens. A rule finds a value in a response's body or headers (regex with a
template, or a JSON path). When a later request sends that value, the response gets the rule's
`extract` and the value becomes the variable, also where it is sent URL-encoded
(`${urlEncode(${v})}`), decoded (`${urlDecode(${v})}`) or HTML-escaped. A value used later is
taken from the nearest response before it; a rule's variable gets `_2`, `_3`… only while an
earlier value in it is still needed. Values shorter than six characters are not correlated. A
request that sends a value is never in one parallel step with the request it comes from.

Applied by default by HAR import, the recording proxy and JMX import of BreakTest archives
(which keep each sampler's recorded response); listed in the import report. The HAR wizard has a
**Correlations** step to switch each one; the command line lists them and switches them by id:
```bash
bt import-har rec.har --correlations              # proposals as JSON, nothing written
bt import-har rec.har --skip oauth-state-header@3:1 --include generic-JSON:$.order.id@7
bt import-har rec.har --no-correlate
```

### Custom correlation rules
```bash
bt import-har rec.har --rules my-rules.json       # also `bt record --rules`, and "Add rules file…" in the wizard
```
```json
{"rules": [{"id": "shop-cart", "name": "Cart id", "variableName": "cart_id",
  "extractorType": "REGEX", "responseField": "HEADERS", "expression": "(?i)x-cart: (\\w+)"}]}
```
Same format as the built-in file (`groups` of `rules`, or `rules`, or a plain list):
`extractorType` `REGEX` (with optional `template`, default `$1$`) or `JSON_PATH` (RFC 9535, as
the engine reads it); `responseField` `BODY` or `HEADERS`; optional `maxMatches` (default 1;
later matches are taken with `which`). A rule with the id of a built-in one replaces it.

### Generic correlation candidates
JMeter: none
Values a response hands out that a later request sends and no earlier request did: JSON
values (extracted by their JSON path), form fields (`<input name value>`), query parameters of
a redirect, and `X-…` response headers that carry a token, session or id. Values that look like
words, short numbers or static file paths are skipped. Off by default: the wizard lists them
unchecked, `--correlate-generic` applies them all, `--include <id>` one.

### Recording proxy
JMeter: HTTP(S) Test Script Recorder
```bash
bt record --port 8888 --out plan.yaml --host .shop.example.com --exclude-host .analytics.example
```
Set the browser's HTTP and HTTPS proxy to `127.0.0.1:8888` and trust the certificate authority
it prints (`~/.bt/recorder-ca/ca.pem`, created on first use; also served at
`http://bt.recorder/ca.pem` through the proxy). HTTPS is opened with a certificate for each host
signed by that authority; the browser can speak HTTP/1.1 or HTTP/2, and so can the server. Hosts
outside `--host` are forwarded but not recorded; `--exclude-host` hosts are not recorded and
their HTTPS is passed through unopened. Type a transaction name and Enter to start a transaction;
`stop`, Ctrl+D, Ctrl+C or `http://bt.recorder/stop` ends the recording. The recording is kept as
`plan.har` and imported like a HAR file, so transactions, parallel waves, header profiles,
correlation and the pauses between transactions (as recorded) are the same. `--insecure` accepts
self-signed servers. In the Studio: Import HAR… → **Record**, with a field to start transactions
and **Stop and import**, which continues with the HAR steps. Markers can also come from any tool:
`GET http://127.0.0.1:8888/__bt/transaction?name=Checkout`. Not recorded: WebSocket, request
bodies that are not text.

## Studio forms (WP9)

UI mode edits the same YAML used by the CLI. Request tabs include typed extractor and
assertion controls, including `which: all`, alternate sources and nested `not` checks.
Advanced settings expose response retention/reporting and scoped transport options.
Workload forms edit `startAfter`, `maxRate`, `rateScope` and ramp/hold `stages`; tests
expose sequential order and lifecycle flows. The add menu includes the native flow and
data steps, and both editors suggest native template functions and scoped variables.

Edits preserve unrelated YAML nodes and comments. Recursive sections are expanded on
demand so a large flow does not instantiate a form for every child.
[Verification and supported forms](WP9-RESULTS.md). JMX import/report UI is tracked by WP7.

## Agent interface (WP10)

`bt mcp --root /path/to/plan-folder` exposes plan inspection/editing, checks, validation,
response search, correlation review, HAR/JMX import and reference tools over stdio MCP.
Use `bt guide` for tool recipes or `bt init-agent /path/to/plan-folder` for a new project's
agent instructions and Claude-compatible MCP entry. Existing configuration is not replaced.
`--format json` selects structured CLI output (newline-delimited events for execution).

Validation runs in a bounded child process. Trusted JavaScript requires `--allow-scripts`;
load execution additionally requires `--allow-load`. File tools stay inside the configured
folder and require the current text when editing. Scripts are executable code, not an OS
sandbox. Studio has an attached Codex / Claude Code chat with streamed replies and
follow-up messages in the same CLI session. MCP edits update its live YAML buffer,
forms and outline immediately, with conflict detection and undo; saving remains explicit.
Validation uses the current buffer even when unsaved, and shares captured output with
the agent and Studio's results panel. See [agent chat](AGENT-CHAT.md) for setup and
verification, and [WP10 results](WP10-RESULTS.md) for the core MCP tool inventory.


### Imported string replacement and CSV column selection

Previously imported `__strReplace(text, search, replacement[, variable])` calls
are accepted at runtime, including nested functions and optional result storage.
New JMX imports translate this literal replacement to native `replace` and
`store` calls (not regular expressions).
See the [JMeter Plugins function reference](https://jmeter-plugins.org/wiki/Functions/).

With explicit CSV `variables`, each row must have at least that many columns.
Only those leading columns are assigned; extra trailing columns are ignored,
even when rows have different numbers of extras. This also applies when
`header: true` skips the header. Rows missing selected columns remain errors.
When variables are inferred from the header, the existing exact-width check remains.

### Validation without tests

`bt validate plan.yaml` (including Studio’s Validate action) runs each flow once with
one user when the plan has no tests. It uses the default profile, or `--profile`,
and does not add a test to the YAML. Load runs still require a test; an
explicit `--test` must name an existing test.

## Pack a plan (WP16)

### `bt pack`
JMeter: none (k6 `archive`).
```bash
bt pack plan.yaml                     # writes plan.btz next to it
bt pack shop/                         # a project folder: writes shop.btz beside it
bt pack plan.yaml -o out/shop.btz --include 'data/extra/*.json' --params staging.yaml
bt run shop.btz                       # also bt check, bt validate and bt mcp (plan_open)
```
Packs the plan and every file it names into one `.btz`: included files, CSV data, script
files, request body files, uploads, the client certificate and key, and files that scripts
or `${= ...}` expressions read with `files.read('...')` / `files.lines('...')` and a literal
path. A path built at run time (`${...}` in a file name, `files.read(name)`) is listed as a
warning; `--include` (repeatable, `*`, `?` and `**`, relative to the plan folder) adds the
files it can name. The plan must pass `bt check` first; nothing is written otherwise.

Refused, with nothing written: a file outside the plan folder (also through a link), an
absolute path, an `--include` pattern that leaves the folder, and files that look like
private keys or certificates (`.pem`, `.key`, `.crt`, `.p12`, … or PEM content) unless
`--include-secrets` is given. Parameters are packed only from a file given with `--params`,
never from `--param` or the environment.

### The archive
A plain ZIP (deflate) that any tool opens:
```
manifest.json   format (1), entry plan name, engine version, size and sha256 per file, total size
plan.yaml       the entry plan, as written
files/...       every other file at its path in the plan folder; references stay as written
```
The same shape as the BreakTest JMX archive (`testplan.jmx` plus `files/`), which
`bt import-jmx` reads; each command says which tool opens the other kind. Entries are
sorted, with fixed times and permissions and no user or host names, so the same files give
the same bytes (and the same hash). Unpacked, an archive holds at most 2 GiB.

### Running from an archive
`bt run`, `bt validate` and `bt check` take a `.btz` where they take a plan. Nothing is
extracted: files are read from the archive in memory, and messages name them as
`shop.btz/plan.yaml:12:5` (the entry plan by its original name). `files.append` writes next
to the archive, never into it; `files.read` of a file the archive does not hold reads it
next to the archive too. A parameter file packed with `--params` gives the starting values;
`--params` and `--param` on the command line override them. Over MCP, `plan_open` on a
`.btz` gives the plan read-only: outline, check and validate work, edits are refused.

`bt check` rule `archive`: the file is not a readable ZIP, has no `manifest.json` (a JMeter
archive is pointed to `bt import-jmx`), has a newer format, or a file does not match its
size and checksum in the manifest (damaged or changed after packing). A file missing from
the archive is `missing-file`, as for a plan folder.
