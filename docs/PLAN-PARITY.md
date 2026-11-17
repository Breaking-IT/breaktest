> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# Parity plan: load a JMX, get a BreakTest Engine plan that runs

Written 2026-11-11. Replaces phases B, C and G of [PLAN-NEXT.md](PLAN-NEXT.md). Platform
integration is postponed. Scope: BreakTest Engine only, HTTP only.

**Goal.** `bt import-jmx plan.jmx` turns a JMeter or BreakTest JMX into a native YAML plan
that runs, plus a report of what needs review. The engine gains the features real plans
need for that. The measure of progress is the corpus in `~/jmeter` (440 JMX files) and the
runnable plans in `~/jmeter/Demo`.

**AI support is part of the product** (WP10): coding agents can open a plan, see failures,
edit and re-validate, through Studio or the command line.

Left out on purpose: MD5 response mode, JMESPath, embedded resources, WebSocket, SSE, UDP,
JDBC, JMS, mail.

## What the corpus uses

From `tools/jmx_survey.py` over 440 files (136 are BreakTest ZIP archives). "Files" is the
number of plans that use the element at least once.

| Element or setting | Files | Needed in the engine |
|---|---:|---|
| HTTP request, header manager, arguments, cookie manager | 320-430 | have |
| Thread group, loop, transaction (299 with "generate parent sample") | 346-411 | have |
| Regex extractor | 275 | have; all-matches (136 files), fail on no match, default-empty (33) missing |
| Response assertion | 270 | on status (197 files) and on headers (125) and negation partly missing |
| JSR223 sampler / post- / pre-processor, Groovy | 219 / 192 / 194 | 11,708 scripts, 974 unique, median 29 lines. See WP6 and WP7 |
| Flow Control Action (pause, stop, next iteration, break) | 208 | pause is `think`; the rest missing |
| Uniform / Gaussian / constant timer | 188 / 42 / 33 | have (`think`) |
| If controller | 187 | have (JavaScript condition); JMeter expression forms need translating |
| CSV data set (40 share by group, 16 by thread) | 179 | have; group sharing and random order (20 files) missing |
| Module controller + test fragment | 167 | missing: call a reusable fragment in the same plan |
| Constant Throughput Timer | 156 | missing: target-rate limiter |
| JSON extractor (83 files with all matches) | 154 | have; all-matches missing |
| Parallel controller | 140 | have; per-host connection limit missing |
| While controller | 128 | have |
| Counter | 127 | missing |
| Simple controller | 121 | trivial: a plain group |
| DNS cache manager / auth manager / cache manager | 100 / 38 / 10 | have the settings; importer must map them |
| JSR223 timer | 76 | missing: scripted think time |
| Switch controller | 61 | missing |
| Scenario / workload / profile sections (BreakTest format) | 55 | have the model; importer must map them |
| XPath2 extractor | 25 | have `xpath`; namespaces to verify |
| Random controller / fork controller / dummy sampler | 19 / 21 / 20 | missing |
| Setup thread group | 8 | missing: setup flow |
| ForEach, boundary extractor, size assertion, weighted switch, open model | 1-4 | mostly have |
| WebSocket, UDP, JDBC, mail, JMS | 1-17 each | out of scope: reported, not converted |

Functions, by number of files: `__groovy` 143, `__V` 131, `__P` 95, `__time` 85,
loop index `__jm__<name>__idx` 70, `__UUID` 51, `__timeShift` 48, `__Random` 34,
`__unescapeHtml` 29, `__jexl3` 22, `__urlencode` 10, `__epochMilliSeconds` 7, `__char` 6,
`__RandomString` 5; a handful each of `__substring`, `__isVarDefined`, `__longSum`,
`__RandomFromMultipleVars`, `__lowercase`, `__urldecode`, `__strReplace`.

Groovy scripts, by number of files using the idiom: `vars.put` 237, `vars.get` 231,
`log.*` 210, `SampleResult.*` 207, imports 202, random 190, date and time 160, closures
(`each`, `collect`, `find`) 155, `org.apache.jmeter.*` 131, `prev.getResponseData*` 128,
regex 124, file read/write 124, UUID 125, `ctx.*` 121, Base64 118, cookie manager access 94,
XML parsing 85, `props` 70, JSON parsing 61, setting the result of the previous sample 58,
stop thread/test 19.

Two conclusions that shape the plan:
- Scripts decide whether an import runs. 974 unique scripts cannot be covered by pattern
  rules alone; the importer needs a translation step with a reviewed cache (WP7), and the
  script API must offer what those scripts do (WP6).
- Module controller, Flow Control Action, Constant Throughput Timer, counters and
  all-matches extraction are each in over 120 plans. They come before the rarer controllers.

## How the work is split

One foundation package first, then eight packages that can run in parallel, each by its own
agent on its own branch (`parity/wp<N>-<name>`) in its own worktree.

```
WP0 foundation ──┬─ WP1 requests
                 ├─ WP2 flow control
                 ├─ WP3 workload
                 ├─ WP4 extract and assert
                 ├─ WP5 templates, functions, data
                 ├─ WP6 script API
                 └─ WP7 JMX import ── WP8 correlation, curl, recording proxy
                                      WP9 Studio forms (after WP1-WP5 merge)
                 └─ WP10 AI support (starts after WP0; grows with WP7)
```

### Rules for every package

1. **Own your files.** Each package lists the files it owns. Shared files
   (`crates/bt-plan/src/model/mod.rs`, `validate.rs`, `crates/bt-engine/src/program.rs`,
   `exec.rs`) get small additive edits only: a new enum variant, a new match arm, a call
   into the package's own module. No reformatting or reordering of shared files.
2. **Do not commit generated files** on a package branch: `schemas/*.json` and the README
   status table are regenerated on `main` after each merge (`bt schema`).
3. **Every feature has**: the plan-format field with a doc comment (it becomes the schema
   description), a `bt check` rule with a clear message for wrong use, an end-to-end test
   in `crates/bt-engine/tests/` against a local server, and a line in the package's section
   of `docs/FEATURES.md` (created by WP0) giving the YAML and the JMeter element it replaces.
4. **Performance is part of done.** Run `python3 benches/rig/run.py --out <dir> --quick
   --check benches/rig/budgets.json` before asking for a merge. A feature that is not used
   by a plan must cost nothing at run time: decide at plan compile, not per request.
5. **Per-user memory**: anything kept per virtual user is stated in the pull request with
   its size. Nothing per user for features the plan does not use.
6. **The importer is the customer.** When a JMeter behaviour cannot be expressed, extend
   the format rather than have the importer emit a script for built-in behaviour.
7. **Merge order** when several are ready: WP5, WP4, WP2, WP3, WP1, WP6, then WP7 rebases.
   After each merge: regenerate schemas, run all tests, run the corpus scoreboard.

### The scoreboard

`tools/corpus.py` (WP0) runs `bt import-jmx` and `bt check` over a directory of JMX files
and prints, per element type and per function: converted, converted with review notes,
not converted; and per file: imports / checks clean / needs review. Every package reports
the scoreboard before and after. The corpus itself stays outside the repository; it holds
recorded data and credentials. Tests in the repository use small hand-written JMX files in
`crates/bt-import/tests/fixtures/`.

Acceptance plans, run for real against the demo site: `~/jmeter/Demo/BenchMark_Rust.jmx`,
`BenchMart.jmx`, `BenchMart2.jmx`, `BenchMart_Fast.jmx`, `BenchMart_NewSessions.jmx`. Each
must import without hand edits, validate with zero failed requests, and send the same
requests in the same order as the fork does for the same JMX.

---

## WP0 Foundation (one agent, first, blocks the rest)

Purpose: make the shared files small and give every package a seam, so parallel work does
not collide.

- Split `crates/bt-plan/src/model.rs` into `model/{mod,http,request,flow,extract,assert,data,workload}.rs`
  and `validate.rs` likewise; split `crates/bt-engine/src/program.rs` and `exec.rs` into
  `program/` and `exec/` with one file per area (`request`, `flow`, `extract`, `assert`,
  `data`, `workload`). No behaviour change; all tests pass unchanged.
- Template seam: `crates/bt-plan/src/template.rs` parses `${name}` only. Extend the parser
  to `${name}`, `${function(arg, ...)}` and `${= javascript expression}`, with an empty
  function registry (`crates/bt-engine/src/functions.rs`) that WP5 fills. Arguments may
  contain nested `${...}`.
- New crate `crates/bt-import`: reads a JMX or a BreakTest ZIP (`testplan.jmx` inside), builds
  the element tree with enabled flags, and has a converter registry keyed by JMeter
  `testclass`. Output goes through one YAML writer (reuse the emitter in
  `crates/bt-recorder/src/har.rs`; move it to a shared module). An unknown element becomes
  a report entry, never a silent drop. Ships with converters for what the engine has today:
  test plan, thread group, HTTP request and defaults, header and cookie manager, arguments,
  loop, transaction, parallel, if, while, regex/JSON/boundary extractor, response assertion
  (contains), timers, CSV data set. This replaces `tools/convert_breaktest_jmx.py`.
- `bt import-jmx <file> [--out dir] [--report json]`, and the report format:
  `{converted: n, review: [{path, element, reason}], unsupported: [{path, element}], scripts: [{hash, language, lines, status}]}`.
- `tools/corpus.py` and `tools/jmx_survey.py` (the survey above), `docs/FEATURES.md` skeleton.

Done when: tests pass, the rig is within budget, and the scoreboard prints a baseline for
`~/jmeter`.

**Status: done, 2026-11-11** (branch `parity/wp0-foundation`).

- The model, checks, compiler and executor are split per area: `crates/bt-plan/src/model/`,
  `crates/bt-plan/src/validate/`, `crates/bt-engine/src/program/`, `crates/bt-engine/src/exec/`.
- Templates take `${function(...)}` and `${= expression}`. Names and argument counts are in
  `crates/bt-plan/src/functions.rs`, implementations in `crates/bt-engine/src/functions.rs`.
- `crates/bt-import` and `bt import-jmx`; conversions are in `convert/`, one file per area,
  and `registry.rs` names the package each pending element waits for.
- `tools/corpus.py` writes [corpus-scoreboard.md](corpus-scoreboard.md); FEATURES.md (removed with the YAML format; see git history)
  has the reference and the "how to add" recipes.

Baseline on `~/jmeter` (440 files): all 440 are read and converted, 262 (60%) give a plan that
passes `bt check`, 92,756 requests are written, 464 different scripts wait for translation.

What differs from the text above, and what the first run showed:
- The importer builds the plan as data and one writer turns it into YAML
  (`bt_plan::write::yaml`), so a package adds keys without touching an emitter. The HAR
  import still has its own text emitter; moving it over is open.
- Variable names may hold `-` and `.` inside (`${token-1}`): 66 corpus files use such names.
- `tools/convert_breaktest_jmx.py` is kept for the reviewed `stl_sample` fixture until WP7
  covers script translation.
- For WP4: 93 files have regular expressions that Rust's `regex` rejects (Java syntax such as
  `[\w-.]`, look-around). The engine needs a second regex engine or a translation step.
- For WP5: JMeter functions are the largest cause of failing checks (139 files).
- For WP7: disabled elements are skipped and counted; profiles other than the default are
  not converted; the order of post-processor scripts and extractors on one request is not kept.

## WP1 Requests

Integrated into `main` with WP2, preserving concurrent response diagnostics and Studio
inspector changes. [Results and limitations](WP1-RESULTS.md).

Owns: `crates/bt-engine/src/http.rs`, `lean.rs`, `settings.rs`, `exec/request.rs`, `model/request.rs`.

- **Connection limit per host** for parallel requests: `defaults.http.maxConnectionsPerHost`
  (default 6, as in the fork and browsers) for HTTP/1.1. Waiting for a free connection is
  not counted in the response time. HTTP/2 and HTTP/3 keep one connection with streams.
- **Response handling** per request and as default: `response: discard | keep | keepOnError`.
  Default stays "keep only when an extractor, assertion or script needs it". `keepOnError`
  feeds the error rows of the results store.
- **Header names as written** on HTTP/1.1 (today they are sent lower-case). HTTP/2 and
  HTTP/3 require lower-case and stay so; the inspector shows what went on the wire.
- **Result ignore policy**: `report: always | onError | never` on a request (the fork's
  "ignore on success / ignore always").
- Importer mappings to provide to WP7: `HTTPSampler.*` properties not yet mapped, per-request
  proxy, source address, `DNSCacheManager`, `AuthManager`, `CacheManager`.

## WP2 Flow control

Integrated into `main` with WP1, preserving concurrent engine and Studio changes. Remaining importer
mappings and compatibility boundaries are listed in [WP2 results](WP2-RESULTS.md).
**Background done, 2026-11-12:** `background` (the fork controller) with `onIterationEnd`,
`ifRunning`, `onError` and `onTestEnd`, imported from Fork Controller; bzm Parallel Controller
imports as `parallel`, and the fork's structured If/While conditions as native conditions.
See FEATURES.md, "Background (fork controller)".

Owns: `model/flow.rs`, `program/flow.rs`, `exec/flow.rs`.

Proposed YAML (each line is one step kind):

```yaml
fragments:                      # reusable blocks in this plan (test fragments)
  login: { steps: [...] }
flows:
  shop:
    setup: [...]                # once per user before the first iteration
    teardown: [...]             # once per user at the end, also after a stop
    steps:
      - call: login                         # module controller
      - group: { name: Browse, steps: [...] }   # simple controller, no timing
      - once: [...]                         # first iteration of each user only
      - percent: { of: 30, steps: [...] }   # throughput controller, percentage
      - choose:                             # weighted switch, random, interleave, switch
          by: weight                        # weight | random | roundRobin | value
          value: ${plan}                    # for `by: value`
          options:
            - { weight: 70, steps: [...] }
            - { weight: 30, steps: [...] }
            - { when: gold, steps: [...] }  # for `by: value`; `default: true` allowed
      - timeBox: { for: 30s, steps: [...] } # runtime controller
      - repeat: { count: 5, index: i, steps: [...] }   # loop index variable
      - stop: iteration                     # iteration | user | test | loop (break) | next (continue)
      - sample: { name: Compute, script: {...} }       # JSR223 sampler: a script that reports a result
      - dummy: { name: Stub, status: 200, body: "...", latency: 50ms }
```

- Scenario-level setup and teardown flows (setUp / tearDown thread groups):
  `scenarios.<name>.setup: [flow]` and `teardown: [flow]`, run with one user before and after.
- Fork controller (21 files): `background: { name, steps, onIterationEnd: stop | wait | keep }`.
  Done: also `cancel`, and the fork's `ifRunning`, `onError` and `onTestEnd` options.
- Random and weighted choices use the user's own random seed, so a run is repeatable.

## WP3 Workload (scenario settings)

Owns: `model/workload.rs`, `program/workload.rs`, `crates/bt-engine/src/runner.rs`.

```yaml
scenarios:
  load:
    order: together | sequence          # workloads at once (default) or one after another
    workloads:
      - flow: shop
        startAfter: 30s                 # start delay
        stages:                         # stepped closed model; replaces users/rampUp/duration
          - { rampTo: 50, over: 1m }
          - { hold: 5m }
          - { rampTo: 200, over: 2m }
          - { hold: 10m }
          - { rampTo: 0, over: 30s }
        maxRate: 600/min                # target-rate limiter (Constant Throughput Timer)
        rateScope: workload | user      # shared by all users of the workload, or per user
```

- Open model: `stages` with `rate` steps (`{ rate: 10/s, for: 5m }`, `{ rampRate: 50/s, over: 2m }`),
  matching the fork's schedule table.
- Rate limiter as a step too: `- throttle: 120/min` inside a flow, for a limiter that applies
  to one part of the flow (where the JMeter timer was placed).
- Run-time overrides without editing the plan: `bt run --users 50 --duration 10m --ramp-up 1m
  --rate 20/s [--workload name]`.
- Ramp-down stops users at the end of their iteration. Stage changes must not allocate per
  tick; the schedule is compiled to a list of instants.
- Importer mappings: thread group (scheduler, delay, loops), open model schedule strings,
  BreakTest `Scenario` / `ScenarioWorkload` / `Profile` sections, `CustomThreadGroup`.

## WP4 Extract and assert

Owns: `model/extract.rs`, `model/assert.rs`, `program/{extract,assert}.rs`, `exec/{extract,assert}.rs`.

```yaml
extract:
  token:  { regex: 'name="t" value="(.+?)"', from: body, required: true }
  ids:    { jsonpath: '$.items[*].id', which: all }        # ids_1, ids_2, …, ids_count, and a list for forEach
  one:    { regex: 'id=(\d+)', which: random }             # first (default) | random | all | <number>
  loc:    { header: Location }
  code:   { from: status }
  part:   { regex: 'x=(\w+)', from: { variable: page } }   # extract from a variable
  safe:   { regex: '...', default: '' }                    # default value, empty allowed
assert:
  - status: [200, 201]            # also '2xx', and `not: { status: 500 }`
  - header: { name: Content-Type, contains: json }
  - contains: Welcome
    in: body                      # body | headers | status | url | requestHeaders
  - not: { contains: Error }
  - regex: 'order-\d+'
  - size: { min: 100, max: 2MB }
  - duration: { max: 2s }
```

- Sources for extract: `body`, `headers`, `status`, `url`, `requestHeaders`, `{variable: name}`.
- Extractors run in the order written (confirm the map keeps order end to end).
- `required: true` fails the request when nothing matches; the error names the extractor.
- `which: all` writes the JMeter-compatible `name_1 … name_matchNr` variables only when the
  plan asks (`compat: jmeterNames`), so imported plans work and native plans stay lean.
- XPath: namespaces and XPath 2 functions used by the corpus (25 files) verified with fixtures.
- "Ignore status" (assert makes a 4xx/5xx request pass) stays as today's `status` behaviour.

**Status: done, 2026-11-11** (branch `claude/wizardly-archimedes-34d123`). Every feature is in
FEATURES.md (removed with the YAML format; see git history) under "Extract and assert".

- Regular expressions go through `bt_plan::pattern::Pattern`: as written with `regex`; else
  with Perl/Java literals escaped (`{`, `[\w-_]`, `` in brackets, `\Q…\E`); else `fancy-regex`
  for look-around and back-references. All 794 extractor patterns of the corpus now compile on
  the fast engine; `regex` check errors went from 93 files to 0, and plans passing `bt check`
  from 262 to 282 of 440.
- XPath is XPath 1.0 (`sxd-xpath`) plus `*:name` and nine XPath 2 functions; the corpus's 21
  XPath2 files only use `*:name`, `@attr` predicates, match all and `fragment`.
- The older keys stay: `match` (now `which`), `source: responseHeaders` (now `from: headers`),
  `notContains`, `maxDuration`, `maxSize`.
- Per user: nothing new unless a plan uses it. `compat: jmeterNames` keeps `name_<n>` values not
  named in the plan only when the plan has scripts (one string per match). `requestHeaders`
  keeps the request head of that one request while it is evaluated.
- For WP7: the importer can now map fail-on-no-match off to `required: false`, match -1 to
  `compat: jmeterNames`, "Apply to: variable" to `from`/`in: {variable}`, assertion fields and
  NOT, size assertions, XPath namespaces and fragments. Response assertion "Or" and HTML tidy
  for XPath are not covered.

## WP5 Templates, functions and data

Owns: `crates/bt-plan/src/template.rs`, `crates/bt-engine/src/functions.rs`, `model/data.rs`,
`program/data.rs`, `exec/data.rs`.

- **Functions** in `${...}`, compiled at plan load, no script engine involved:
  `random(min, max)`, `randomString(length, chars)`, `uuid()`, `time()`, `time(format)`,
  `timeShift(format, shift)`, `epochMs()`, `epochSeconds()`, `urlEncode(x)`, `urlDecode(x)`,
  `base64(x)`, `base64Decode(x)`, `digest(algorithm, x)`, `unescapeHtml(x)`, `escapeHtml(x)`,
  `char(code, ...)`, `lower(x)`, `upper(x)`, `substring(x, from, to)`, `replace(x, from, to)`,
  `length(x)`, `sum(a, b, ...)`, `pick(a, b, ...)`, `env(name, default)`,
  `param(name, default)`, `var(name)` for a computed variable name, `defined(name)`,
  `iteration()`, `user()`.
- **Inline expression** `${= expr}` runs JavaScript; it is what `__groovy` and `__jexl3`
  import to. A plan without it never starts V8.
- **Conditions without V8**: `if` and `while` conditions of the form
  `${a} == "x"`, `!=`, `<`, `>`, `contains`, `matches`, `defined`, joined by `&&` / `||`,
  are compiled natively; anything else stays JavaScript. This keeps start-up at about 1 ms
  for plans without scripts.
- **Parameters from the command line**: `bt run --param name=value` and `--params file`;
  read with `${param(name, default)}`; `bt check` lists the parameters a plan reads.
- **Counter**: `- counter: { variable: n, start: 1, step: 1, max: 100, perUser: true, format: "000" }`.
- **Random variable**: `- random: { variable: n, min: 1, max: 10, perUser: true, seed: 42 }`.
- **CSV**: sharing `all | workload | user`, `order: sequential | random`, `header: true`,
  `quoted: true`, on end `recycle | stopUser | stopTest`.
- Each function has a unit test with the JMeter function it replaces and one corpus example.

**Status: implemented, 2026-11-11** (branch `parity/wp5-templates-data`).

- 29 native functions, native conditions, CLI parameters, counters, random variables and
  CSV controls are implemented and documented in FEATURES.md (removed with the YAML format; see git history).
- Supported JMeter functions and generators map to native YAML; unsupported variants
  retain explicit review notes. Corpus checks improved from 262 to 318 of 440 plans;
  files with function errors fell from 139 to 2. Script translation remains WP7.
- 88 core/importer/recorder/writer/CLI tests pass, including local HTTP acceptance tests.
- Normal-duration startup/CPU checks pass all 16 measured budgets. The quick absolute
  CPU gate still fails on two protocols; unmodified WP0 also fails the short-run gate.
  Matched short CPU runs stay within the existing regression tolerance and measured
  memory checks pass. See [WP5-RESULTS.md](WP5-RESULTS.md) for evidence and limitations.
- No new per-user fields; cursor allocation is limited to plans using scoped data sources.

## WP6 Script API

Owns: `crates/bt-engine/src/script.rs` and new `script/` modules, `apps/studio/src/lib/bt.d.ts`
(type definitions for the editor).

What the 974 unique Groovy scripts do, and the JavaScript they need:

| Groovy use (files) | JavaScript API |
|---|---|
| `vars`, `log` (230) | have |
| `SampleResult.*` in a script sampler (207) | `result.name`, `result.ok`, `result.status`, `result.message`, `result.body`, `result.start()`, `result.end()`, `result.ignore()` (with WP2 `sample`) |
| `prev.*` (128) | `response.status`, `.headers`, `.body`, `.json()`, `.time`, `.latency`, `.size`; setters `response.ok = false`, `response.message` |
| random, UUID, Base64, date and time (120-190) | `crypto.randomUUID()`, `crypto.getRandomValues`, `atob`, `btoa`, `Date`, plus `format(date, pattern)` and `parseDate(text, pattern)` with Java-style patterns |
| file read/write (124) | `files.read(path)`, `files.lines(path)`, `files.append(path, text)`; paths relative to the plan; writes off the worker thread |
| `ctx`, thread number, iteration (121) | `vu.number`, `vu.iteration`, `vu.workload`, `vu.startedAt` |
| cookie manager (94) | `cookies.get(name, url)`, `cookies.set({...})`, `cookies.clear()` |
| XML parsing (85) | `xml.parse(text)` with `.find(xpath)`, `.text`, `.attr(name)` |
| `props` (70) | `shared.get(name)`, `shared.set(name, value)`: one map for all users, strings only |
| JSON (61) | built in |
| stop thread / test (19) | `stop.iteration()`, `stop.user()`, `stop.test()` |
| digests, HMAC (6) | `crypto.subtle.digest`, `hmac(algorithm, key, data)` |

- Browser globals: `URL`, `URLSearchParams`, `TextEncoder`, `TextDecoder`, `structuredClone`,
  `console` (mapped to `log`).
- Time limit per script call (default 5 s, `defaults.scripts.timeout`), reported as a failed
  step, not a hung user.
- V8 is started only when the compiled plan contains a script, and scripts are compiled
  once (today twice). Report start-up with a script before and after.

## WP7 JMX import

Owns: `crates/bt-import/`, `crates/bt-cli` import command, `tools/corpus.py`.
Starts on WP0's skeleton; adds a converter as each engine feature merges.

- **Structure**: BreakTest sections (Scenarios, Thread groups, Profiles, Shared profile,
  Test fragments) and classic JMeter layout both map to `scenarios`, `flows`, `profiles`,
  `defaults`, `fragments`. Config elements apply by JMeter scope rules (an element affects
  its siblings' subtree), resolved at import, not at run time.
- **Transactions**: "generate parent sample" is dropped; the engine reports children with
  their parent already.
- **Timers** by scope: a timer inside a sampler becomes a `think` before it; a timer in a
  controller applies to each sampler in it (emit once per sampler, or a `think` default on
  the group if WP2 adds one).
- **Functions** to WP5 functions; `__V` to `${var(...)}`; `__jm__<loop>__idx` to the loop's
  `index`; `__P` to `${param(...)}`; `__groovy` / `__jexl3` to `${= ...}` with the expression
  translated when it is simple, flagged when not.
- **Scripts**, in three levels:
  1. Rule-based translation for the common shape (variables in, string work, variables out).
     The translator works on the script text with a table of Groovy-to-JavaScript rewrites
     and refuses anything it does not fully recognise.
  2. A translation cache in the plan's folder and a shared one (`~/.bt/translations/`),
     keyed by the hash of the normalised Groovy source: a script translated and reviewed
     once is reused in every plan that contains it (11,708 scripts are 974 unique ones).
  3. Otherwise the importer writes the Groovy source to `scripts/<name>.groovy`, a
     `scripts/<name>.js` that fails with "not translated yet", and a report entry. An agent
     or a person translates it, and the result enters the cache.
- **Not converted, reported**: listeners, backend listeners, recorder element, WebSocket,
  UDP, JDBC, mail, JMS, embedded-resource settings.
- **Recorded responses** inside BreakTest archives are kept beside the plan so Studio's
  testers and a replay check can use them (`tools/replay_converted_jmx.py` exists).
- **Files**: CSV and upload files referenced by the JMX, or embedded in the archive, are
  copied next to the plan with relative paths.
- Studio: "Import JMX…" beside "Import HAR…", showing the report with links to each node
  that needs review.

Done when: the five Demo plans meet the acceptance rule above, and the scoreboard shows, for
`~/jmeter`, every in-scope element type converted and at least 90% of files importing with
`bt check` clean apart from untranslated scripts.

**Status: converters for WP1–WP5 done, 2026-11-11** (branch `claude/competent-blackwell-92562e`).
Scripts stay placeholders until WP6/WP10. Scoreboards: [before](corpus-scoreboard-wp7-before.md),
[after](corpus-scoreboard-wp7-after.md).

- Mapped now: Constant/Precise Throughput Timer to `maxRate` or `throttle`; start delay,
  BreakTest `threadsPhase` schedules, open model schedules (JMeter and the fork's
  `*ThreadsPerMinDuring`), Open Model and plugin thread groups, consecutive thread groups;
  Response Assertion on every field with NOT, OR and Ignore Status; Size, XPath, XPath2 and
  inverted JSONPath assertions; extractors from a variable, response headers, XPath2 namespaces
  and fragments; match number -1 leaving the variable at its default as JMeter does; ForEach,
  Weighted Switch, Include, Random Order and Critical Section controllers; `__jm__<name>__idx`
  of While and ForEach; simple `__groovy`/`__jexl3` conditions as native ones; timers with
  variables, Poisson timer; counters reset per iteration, `#` formats, User Parameters, CSV
  sharing keys.
- Two additive format fields (rule 6): `extract.template` (`$1$,$2$`, 115 corpus plans) and
  `counter.resetEachIteration` (109 plans). Each has a check, an engine test and a FEATURES.md
  entry. `schemas/*.json` are not regenerated on this branch (rule 2).
- Corpus: elements in review 11,456 to 6,747 (about 4,750 of those are untranslated scripts),
  pending 180 to 98 (ForkController, ParallelSampler, JSR223Assertion), plans passing
  `bt check` 376 to 378 of 440, plans with nothing left to review 93 to 114.
- Demo plans: all five import without edits and pass `bt check`; `bt validate` against the demo
  sites fails only on untranslated script placeholders, plus in BenchMart_NewSessions a
  first-iteration 404 that comes from the plan (`categorySlug_${__jm__…__idx}` reads index 0;
  JMeter's index is 0-based, the matches 1-based). Not compared with the fork's request order.

## WP8 Correlation rules, curl import, recording proxy

Owns: `crates/bt-recorder/`. After WP4 (extract sources) and WP7 (shared emitter).

- **Correlation rules**: port the fork's rule file
  (`src/protocol/http/.../har/predefined-correlation-rules.json`: OAuth, ASP.NET, JSF, CSRF
  families, SAML, Keycloak, Entra ID, Okta, Salesforce, SAP and the rest) to a rules file in
  this repository, applied by HAR import and by JMX import of recordings. A rule finds a
  value in a response, adds an `extract`, and replaces later uses with the variable. The
  wizard lists proposed correlations for review; custom rules load from a file.
- **Generic correlation**: values that appear in a response and are sent later (ids, tokens)
  proposed as candidates, off by default.
- **curl import**: `bt import-curl '<command>'` and a paste box in Studio; the flags the
  fork supports (`-H -X -d --data-* -F -u -b -A -e -x -k -L --compressed --resolve
  --connect-timeout --max-time`, client certificate).
- **Recording proxy**: `bt record --port 8888 --out plan.yaml`; HTTP/1.1 and HTTP/2, a local
  certificate authority created on first use, host include/exclude filters, transaction
  markers from Studio, think times as recorded. The result goes through the HAR import
  pipeline, so grouping, parallel waves, header profiles and correlation are shared.

**Status: done, 2026-11-12** (branch `claude/wp8-recorder-6fe9fd`). Entries in
FEATURES.md (removed with the YAML format; see git history). No plan-format change.

- curl import: `bt import-curl` (argument, `--file`, stdin) and the Studio paste box; every flag
  listed above, plus `--json`, `-G`, `-I`, `-T`, `--digest`, `--oauth2-bearer`, `--http*`,
  `--url-query`; several commands per paste. Goes through the HAR converter.
- Correlation: `crates/bt-recorder/rules/correlation-rules.json`, the fork's 81 rules in 35
  families (three Jayway root filters rewritten as plain RFC 9535 paths). Applied by HAR import,
  `bt record` and JMX import of BreakTest archives (from the archive's recorded exchanges,
  matched by `BreakTest.recording.exchangeId`); raw, URL-encoded, URL-decoded and HTML-escaped
  uses; nearest source; no source and target in one parallel wave. Wizard review step, custom
  rule files (`--rules`, "Add rules file…"), `bt import-har --correlations/--skip/--include/
  --no-correlate`. Verified on a real BenchMart recording: 0 failed requests correlated, three
  403s with `--no-correlate`.
- Generic candidates: JSON values, form fields, redirect parameters, token response headers;
  off by default (`--correlate-generic`, wizard checkboxes).
- Recording proxy: `bt record`; HTTP/1.1 and HTTP/2 both sides (ALPN), local CA in
  `~/.bt/recorder-ca`, `--host`/`--exclude-host` (excluded HTTPS tunnelled unopened), markers
  from stdin, Studio (Record tab) or `/__bt/transaction`, recorded timing, HAR kept beside the
  plan. Not done: WebSocket recording, binary request bodies, upstream proxy chaining.
- Agent server: `import_curl` (never reads `@file` references); `correlation_suggest` adds rule
  matches with their extractor to its JSON candidates.

## WP9 Studio forms

Forms, menus, completion and browser-preview parity are integrated.
[Results and verification](WP9-RESULTS.md). The import report UI remains with WP7.

Owns: `apps/studio/src/lib/Inspector.svelte` and its helpers. After WP1-WP5 merge, one agent,
so the inspector is not edited by six branches at once. Forms and add-menu entries for every
new step and setting, schema completion and variable hints for functions (`${` then a
function name), and the import report view from WP7.

## WP10 AI support

The bounded MCP server, agent CLI and Studio bridge are integrated. [Implementation, verification and remaining acceptance](WP10-RESULTS.md).
The imported-Demo repair acceptance passed with Claude Code and Codex, headless and in Studio ([WP10-ACCEPTANCE.md](WP10-ACCEPTANCE.md)). Open from it: `before` hooks run after the request is rendered, which breaks imported JSR223 PreProcessors that set their sampler's variables.

Owns: new crate `crates/bt-agent` (the MCP server), `bt mcp` and `bt guide` in the CLI,
`apps/studio/src-tauri/src/bridge.rs` and `apps/studio/src/lib/Assistant.svelte`.

Goal: a coding agent (Claude Code, Codex, Pi, OpenCode, Gemini, Cursor, Copilot) can work on
a plan with the same feedback a person gets in Studio: open it, see what fails and why,
change it, validate again. It works with Studio open (edits appear live) and without it
(plain files). The fork has this as `bin/breaktest-agent-mcp`; this is its successor.

- **`bt mcp`**: a Model Context Protocol server on stdio, one binary, no extra runtime.
  Tools, all returning compact JSON:
  - plan: `plan_open`, `plan_outline`, `node_get`, `node_set`, `node_add`, `node_move`,
    `node_remove`, `plan_check` (diagnostics with file, line, column), `plan_search`
  - run: `validate` (one user, one iteration) returning per step: request and response as
    sent on the wire, extracted variables, failed assertions, script log and errors;
    `validate_from` a step; `run_status`, `run_stop`. Load runs only with `--allow-load`
  - scripts: `script_get`, `script_set`, `script_run` (run one script against a recorded
    response and given variables), `translations_pending` and `translation_save` for the
    untranslated Groovy scripts of WP7
  - recordings: `response_search` (find a value in earlier recorded or validated
    responses), `correlation_suggest`, `correlation_apply`
  - import: `import_jmx`, `import_har`, `import_curl`, each returning the review report
  - reference: `schema`, `feature_doc(topic)`, `functions`, `script_api`
- **Studio bridge**: Studio listens on a local socket (per user, token in a file readable
  only by that user). When Studio is running, `bt mcp` connects to it: the agent sees the
  open plan, the selected node and the last validation, and its edits go through Studio's
  document, so they are undoable and shown as a diff the user accepts or rejects. Without
  Studio the same tools edit the files, keeping comments (the YAML document API).
- **Without MCP**: every `bt` command has `--format json`; `bt guide` prints the agent
  guide (plan format, functions, script API, recipes for "fix a failing extractor",
  "correlate a value", "translate a Groovy script"). `bt init-agent` writes that guide as
  `AGENTS.md` / `CLAUDE.md` and the MCP entry into the project, for the agents listed above.
- **In Studio**: "Ask AI" on a node, a failed request or a script starts the agent the user
  has installed (chosen in settings, detected on PATH) in the plan's folder with the context
  attached: the node, the failing request and response, the diagnostics. Studio holds no API
  keys and calls no model itself.
- **Script translation** (WP7 level 3) is the first use: the agent gets the Groovy source,
  the script API reference and a recorded response to test against, writes the JavaScript,
  runs `script_run` and `validate`, and saves the result to the translation cache.
- **Safety**: validation only by default; the server never uploads plans or recordings;
  tools that read recorded responses say so in their description, since those hold
  credentials; file access is limited to the plan's folder.

Done when: with each of Claude Code and Codex, starting from an imported Demo plan with one
broken extractor and one untranslated script, the agent gets it to validate without the
user editing YAML, both with Studio open and from the command line.

## Verification, for the whole plan

- `cargo test` (with `BREAKTEST_DB_BIN` for the store test), `pnpm check`, `pnpm test`.
- `benches/rig/linux.sh <dir> --check benches/rig/budgets.json` on `main` after each merge.
- `python3 tools/corpus.py ~/jmeter` scoreboard after each merge, kept in
  `docs/corpus-scoreboard.md` (counts only, no file names).
- The five Demo plans imported and validated against the demo site; the fork run of the
  same JMX compared by request names, order and counts.
