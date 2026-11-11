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
Functions so far: `lower(text)`, `upper(text)`. Adding one: a line in
`crates/bt-plan/src/functions.rs` (name, argument count, summary), the implementation in
`crates/bt-engine/src/functions.rs`, and an entry here.

### Expressions
JMeter: `${__groovy(...)}`, `${__jexl3(...)}`
```yaml
headers: { X-Next: "${= Number(vars.get('count')) + 1 }" }
```
A JavaScript expression; its value is used as text. A plan without expressions and scripts
never starts the script engine.

## Requests (WP1)

## Flow control (WP2)

## Workload (WP3)

## Extract and assert (WP4)

## Data (WP5)

## Scripts (WP6)

## Importing a JMX (WP0, WP7)

```bash
bt import-jmx plan.jmx --out plan-folder     # plan.yaml, data/, files/, scripts/, import-report.json
bt import-jmx plan.jmx --dry-run --report    # only the report, as JSON
```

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
| Thread group; BreakTest scenarios and workloads | `flows`, `scenarios` with users, ramp-up, duration, iterations, pacing, error action, new user each iteration |
| HTTP request | `request`: method, `path` or `url`, `query`, `form`, raw `body`, `multipart`, file body, redirects, keep-alive, timeouts, encoding, version |
| Transaction (with BreakTest delay and pacing), Parallel, Loop, If, While, Simple controller | `transaction`, `parallel`, `repeat`, `if`, `while`; a Simple controller's steps stand in its place |
| Constant, Uniform Random, Gaussian Random timer; Flow Control Action pause | `think` before every sampler in the timer's scope |
| Regex, JSON, Boundary, CSS and XPath extractors | `extract` |
| Response assertion (substring, regex, status), JSON assertion, Duration assertion | `assert` |
| CSV Data Set | `csv` at the start of the flow; the file is copied to `data/` |
| JSR223 and BeanShell pre- and post-processors, JSR223 sampler | hook or `script` step pointing at a placeholder that fails; the original source is saved beside it |

How scope is handled: JMeter applies configuration, timers, extractors and assertions to
every sampler in the subtree where they stand. The importer resolves that and writes each
request with everything that applies to it.

Known differences, until the named package lands:
- An extractor without "fail on no match" gets `default: ""`; JMeter would leave the variable
  as it was (WP4).
- Disabled elements are left out and counted, not written as disabled steps (WP7).
- Scripts are not translated (WP7). JMeter functions stay in the text and fail `bt check` (WP5).
- Java regular expressions that Rust's `regex` does not accept fail `bt check` (WP4).
- Arguments are written as a `query` or `form` table only when that sends the same bytes;
  otherwise they are written raw in the path or body.

Adding a converter: move the element out of `Pending` in `crates/bt-import/src/registry.rs`,
convert it in the matching file of `crates/bt-import/src/convert/`, add it to
`crates/bt-import/tests/fixtures/make_classic.py` with an assertion in `tests/import.rs`,
and add a row above.
