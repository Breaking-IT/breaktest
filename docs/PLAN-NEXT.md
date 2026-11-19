> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# Next plan: HTTP parity, platform integration, performance

Written 2026-11-11. The product is named **BreakTest Engine** (command `bt`, editor BreakTest
Studio); BreakTest alone is the platform. Follows [PLAN.md](PLAN.md) (the original plan plus Codex's checkpoints).
Scope is HTTP traffic only. Sources: the working tree of this repo, the BreakTest fork
(`~/git/breakingit/breaktest`), and the platform (`~/git/jgaalen/breaktest`: backend,
load-generator agent, `breaktest-db`).

> **Changed 2026-11-11:** platform integration (Phase B) is postponed. Phases C and G are
> replaced by [PLAN-PARITY.md](PLAN-PARITY.md): JMX import and the engine features it needs,
> split into work packages.
>
> **Added 2026-11-12:** [PLAN-K6-GATLING.md](PLAN-K6-GATLING.md) adds WP11 to WP16, taken
> from k6 and Gatling: tags, thresholds, custom metrics, retry, shared connections and
> `bt pack`. It also records what we decided not to take (metric exports, soft checks,
> sharding in the engine).
>
> **Added 2026-11-12:** [PLAN-WEBSOCKET.md](PLAN-WEBSOCKET.md) adds WP17 to WP21: WebSocket
> at parity with the fork, including Match handlers, plus HAR and JMX import.

## Goals, in order

1. **Fastest start**: launch to first request on the wire.
2. **Lowest CPU** per request at high load, against the fork, k6 and the raw client.
3. **Lowest memory** per virtual user, on HTTP/1.1, HTTP/2 and HTTP/3.
4. **Rich results**: every request and every error raw, with more detail than JMeter can give.
5. **Parity** with what people use in the fork for HTTP tests.
6. **A first-class platform engine**, not a JMeter look-alike.

Every phase below ends with numbers from the benchmark rig (Phase A). A feature that makes
one of goals 1 to 3 worse is not finished.

## Where we are

Built: plan format v2, engine (HTTP/1.1 lean, HTTP/2 lean or via hyper when requests run in parallel, HTTP/3 via quinn),
JavaScript on V8, BreakTest DB writer (4 tables), CSV writer, HAR import, Studio with
forms, drag/drop, search, completion, Validate and Run.

Measured so far (macOS, so indicative only): 1.7 to 2.0 ms to first byte without scripts,
about 5 ms with; 36 to 42 µs CPU per request on HTTP/1.1; 1.5 KB per idle HTTP user, 10 KB
HTTPS, 58 KB HTTP/2, 69 KB HTTP/3; 2.8 times less CPU per request than k6 at 1,000 req/s.

Nothing since commit `00b0665` is committed, including all of Codex's work.

## Gaps against the fork (HTTP only)

Have = already in the engine. The rest is grouped by how often real test plans need it.

| Area | Have | Missing, common | Missing, less common |
|---|---|---|---|
| Request | methods, query, form, JSON, raw, file, multipart, encoding, redirects, keep-alive, per-request version and timeouts, response decoding | connection limit per host (fork: 6) for parallel requests; response handling modes (discard, keep on error, MD5); case of header names as written | embedded resources; WebDAV methods; bandwidth limit |
| Connection settings | proxy, fixed hosts, source address, Basic/Digest/NTLMv2 origin authentication, client certificate (PEM); no browser cache (requests are sent as written) | PKCS12 certificates, certificate per user from a variable; proxy include-list mode; TLS versions and cipher suites | Kerberos; custom DNS servers; source address by device; HTTP/2 connection coalescing |
| Cookies | per-user jar, reset for a new user | user-defined cookies; cookie values readable as variables | |
| Flow control | transaction (delay, pacing), parallel, repeat, while, if, forEach, include, disabled steps | setup and teardown flows; weighted choice (fork: Weighted Switch); random / once-only / percentage (Throughput) / time-boxed (Runtime) blocks | fork controller (async branch); critical section; parallel forEach; transaction timing modes; wait-for-value |
| Workload | closed and open model, pacing, on-error, new user per iteration, scenarios, profiles | stepped closed schedules (ramp/hold phases); workloads one after another; start delay; target-rate limiter (Constant/Precise Throughput Timer) | rendezvous (Synchronizing Timer); Poisson think time |
| Extract | regex, JSONPath, header, CSS, XPath, boundary, response headers as source | JMESPath; other sources (URL, status, request headers); all matches; fail when no match | XPath 2 |
| Assert | status, contains, regex, JSONPath, duration, size | negation; header checks; JMESPath; size comparisons | XPath, MD5, compare |
| Data | CSV (shared / per user, recycle / stop), set, profile variables | CSV random order and header row options; counter; random variable; values from the command line (`-J` equivalent) | JSON / XML / YAML data sets |
| Functions | `${var}` templates, JavaScript | built-in template functions (random, uuid, time and time shift, url/base64 encode, digest, env) so simple cases need no script; browser globals in scripts (`atob`, `URL`, `crypto`) ; script time limit | |
| Results | DB writer, CSV, live events, wire-level inspector | ignore policy per request; HTML report from a CSV | replay and recorded-vs-replayed diff |
| Import | HAR, a JMX converter for two reference plans | general JMX import; correlation rules; curl import | recording proxy; OpenAPI import |
| Runtime | run, validate, stop, on-error override | pause / resume; change users or rate while running | |

WebSocket, SSE and GraphQL helpers exist in the fork and are out of scope until HTTP parity is done.

## Platform and BreakTest DB: what a ground-up engine can do better

How it works today: the backend rewrites the JMX per generator (threads, schedule, listener
injection), splits CSV files, sends files over WebSocket to an agent that starts JMeter with
`-J` properties, stops it over UDP, and scrapes `jmeter.log` for `BREAKTEST_DB_*` lines to
follow the drain. The platform knows three engines by name; there is no generic producer.

### Without changing the store (Phase B)

- **Engine type `breaktest-rs`** in backend and agent: capability string, launcher, image.
- **No plan rewriting.** The platform passes the run as arguments: scenario, profile,
  variables, workload overrides (users, rate, ramp, duration) and `--shard i/n`. The engine
  scales users and rates for its shard and strides shared CSV files itself, so files are
  not split or re-uploaded per generator.
- **Structured control and status** on stdin/stdout (already `--control` and `--events`):
  stop, kill, pause, resume, set users / rate, and progress of the final drain. The agent
  reads events instead of scraping a log. The `BREAKTEST_DB_*` lines stay as a fallback.
- **Synchronised start**: `--start-at <time>` so all generators send their first request at
  the same instant; with a 2 ms start-up this is practical.
- **Writer completeness**: several lanes (comma-separated tokens), `runtime_metrics`
  (engine CPU, memory, event-loop lag per worker, open connections, writer queue depth),
  `"binary"` marker for non-text error bodies, bounded body capture.
- **Stand-alone runs that show up**: `bt` calls prepare-finalize and finalize after an
  admin-created run, so a local run is sealed and readable.
- **Small image**: one static binary; no JVM, no plugin jars. Ephemeral cloud generators
  start faster and can be smaller instances.

Platform-side change needed: the realtime "JVM memory" chart and the store's `jvm_heap_1s`
aggregate are hard-wired to `runtime='jmeter'`; they need a generic engine-health series.

### With a store change (Phase E, needs agreement on the platform side)

The request table has only connect, latency and response time in whole milliseconds, and
sizes as totals. A new protocol version (`breaktest-db-v2`, with a schema fingerprint,
since the decoder is positional) could carry:

- timings in microseconds, split into DNS, connect, TLS, send, wait (first byte), download
- HTTP version, remote address, connection reused or new
- header and body bytes separately, as 64-bit
- virtual user number, iteration, workload / flow / scenario name
- a trace id per request (W3C `traceparent` sent to the system under test), which links a
  slow request to its trace in Tempo
- request body on error rows, next to the headers and response that are there now
- a tag set id per request row and a `tagsets` table (WP11)
- a `metrics` table for custom metrics per second, per tag set (WP13)
- a `thresholds` table with each threshold's result per run (WP12)
- the attempt number of a retried request (WP14) and the time spent waiting for a pooled
  connection (WP15)

Raw rows stay the default. No sampling of errors.

## Phases

| # | Phase | Contents | Done when |
|---|---|---|---|
| A | Baseline and rig | Commit the current tree in reviewable pieces. A Linux benchmark rig with pinned cores: start to first byte, CPU per request at 1k / 10k / 50k req/s, memory per user at 1k / 10k / 50k users, each for HTTP/1.1, HTTPS, HTTP/2, HTTP/3, with and without scripts and with the DB writer on. Same plan run through the fork and k6. Results kept per commit; budgets enforced in CI | One command gives the comparison table; CI fails on a regression over the stated noise |
| B | Platform engine v1 | Everything under "Without changing the store" | A test started from the platform UI runs on `bt` on two generators, shows live and summary results, stops and pauses, and finalizes |
| C | Parity 1 (common) | The "Missing, common" column: connection limit per host, response modes, header-name case, setup/teardown, weighted / random / once / percentage / time-boxed blocks, stepped schedules, rate limiter, extractor and assertion completeness, CSV options, counters, command-line variables, template functions, browser globals, script time limit, ignore policy, PKCS12 and per-user certificates, TLS options | The two reference JMX plans and three more real plans run natively without script workarounds for built-in behaviour |
| D | Engine performance | Lean HTTP/2 (own framing over the per-worker buffers); rustls unbuffered API for HTTPS; V8 started only when a plan has scripts, from a snapshot, scripts compiled once; DB writer connecting in parallel with the first request (now 30 ms start-up); allocator, LTO and profile-guided build; then HTTP/3 memory | Targets: under 2 ms to first byte with scripts and DB writer; HTTP/2 under 10 KB per idle user; CPU per request at or below the raw client on all three protocols |
| E | Rich metrics | Store protocol v2 as above, engine side and store side; Studio and platform show the timing split | A request's DNS/connect/TLS/wait/download and trace id can be read back from the store |
| F | Parity 2 (less common) | Embedded resources, NTLM and Kerberos, fork controller, rendezvous, DNS servers, coalescing, structured data sets, XPath and MD5 checks | Listed fork features have an equivalent or a written reason not to |
| G | Migration and recording | General JMX import (Groovy flagged for review, common functions translated), correlation rules on HAR and JMX import, curl import, recording proxy, OpenAPI import | A fork user can open an existing JMX and get a runnable plan plus a list of what needs review |
| H | Studio | Budgets: cold start, 2,000-step plan at 60 fps, live results at 50k req/s without the interface lagging; extractor and assertion testers on recorded responses; replay and diff; readiness checks; HTML report; the blank-window bug; installers | Budgets measured in CI; installers for macOS, Windows, Linux |

Order: A first. B and C can run side by side (B is mostly writer, CLI and platform code; C
is engine and plan format). D after A, alongside C. E needs a decision first. F, G, H after.

## Progress

**Phase A, 2026-11-11.** Tree committed in four commits. The rig is `benches/rig`
([README](../benches/rig/README.md)); first Linux baseline in
`benches/rig/results/2026-11-11-linux-arm64`, budgets in `benches/rig/budgets.json`.

| Linux arm64 in Docker, 8 cores | HTTP | HTTPS | HTTP/2 | HTTP/3 |
|---|---:|---:|---:|---:|
| First byte after launch, no script | 0.9 ms | 0.5 ms | 0.4 ms | 0.6 ms |
| First byte after launch, with script | 4.7 ms | 4.0 ms | 4.3 ms | 4.0 ms |
| CPU per request at 10,000 req/s | 24 µs | 28 µs | 36 µs | 38 µs |
| CPU per request at 50,000 req/s | 12 µs | 14 µs | 22 µs | 23 µs |
| Memory per user, 1,000 to 10,000 users | 1.1 KB | 9.9 KB | 40.5 KB | 45.5 KB |
| Peak memory at 50,000 users | 299 MB | 566 MB | 2,229 MB | 2,326 MB |

Found by the rig:
- Fixed: a run waited up to 200 ms for its progress thread before exiting; a one-request
  run took 215 ms in total and now takes 2 to 6 ms.
- Open (Phase D): plain HTTP grows to 5.8 KB per user between 10,000 and 50,000 users,
  five times the rate below 10,000.
- Open (Phase D): HTTP/3 failed 1,766 of 159,758 requests at 50,000 users.
- Open (Phase D): a script adds about 3.5 ms to start-up.

Still to do in Phase A: the same plan through the JMeter fork, k6 inside the Linux image,
runs with the BreakTest DB writer on, an x86-64 host, and wiring `--check` into CI (there is
no remote or CI runner for this repository yet).

## Decisions needed

1. **Store protocol v2** (Phase E): extend `breaktest-db` with the richer request columns, or
   stay on v1 and put extras only in the CSV and Studio. Recommended: v2.
2. **Platform engine type** (Phase B): add `breaktest-rs` as a fourth engine in backend and
   agent, in the platform repo. Recommended: yes, behind a flag.
3. **Embedded resources**: excluded earlier; it is a commonly used fork feature. Recommended:
   keep in Phase F unless plans in use depend on it.
4. **General JMX import** (Phase G): the original plan said not in v1. Migration of existing
   users depends on it. Recommended: move it ahead of F if migration is the priority.
5. **Linux benchmark machine**: numbers to quote need a real Linux host with pinned cores
   (x86-64 and arm64). Docker on this Mac is the fallback.

## Verification

- Rig from Phase A on every phase; results table committed with the change.
- Engine features: end-to-end tests against the local servers (`shop_server`, `mock_https`,
  `h3_server`), as now.
- Writer: against the real `breaktest-db` binary (`BREAKTEST_DB_BIN`), reading rows back.
- Platform: a run from the platform UI on a local stack with two generators.
- Parity: the reference plans (`examples/benchmark-rust`, the `stl_sample` fixture) replayed
  on each phase, request counts and names compared with the fork's run of the same JMX.
