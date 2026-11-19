# Parallel page HTTPS benchmark

Follow-up: [Idle TLS buffer memory A/B](TLS-MEMORY-RESULTS.md) — 58% lower average RSS with all 40,000 connections, ten-way parallelism and 14 workers retained.

Follow-up: [TLS/read-buffer A/B results and memory investigation](TLS-IO-RESULTS.md) — 3.1% lower median steady CPU with 14 workers unchanged.

[HTTP/2 four-engine comparison](HTTP2-RESULTS.md) · [Latest HTTP/1.1 three-run comparison](RESULTS.md) · [Latest CPU profile](PROFILE.md)

Updated 16 November 2026. The decoded-gzip cache has been **removed** from BreakTest Rust;
its native-zlib `MultiGzDecoder`, UTF-8 fast path and regex early-stop improvements remain.
Historical CPU tables describe older workloads and are not results for this page workload.

Each of 4,000 users repeats two identical page transactions, T1 then T2. Each transaction:

1. Executes one small custom script: reads/saves per-user variables, increments a counter,
   formats UTC time, chooses a random integer and base64-encodes the values.
2. Fetches a 64 KiB gzip response, checks status and an end marker, extracts the first token
   with a regex and checks the extracted value.
3. Thinks 250 ms and fetches 4 KiB gzip; thinks another 250 ms and fetches 1 KiB gzip.
4. Fetches **ten static assets in parallel**, with concurrency capped at ten, then joins all
   responses before completing the transaction. No custom scripts, assertions or extractions
   are attached to the assets. Normal HTTP error reporting remains enabled.

| Asset | Decoded size | Content-Encoding |
| --- | ---: | --- |
| 01 | 4 KiB | gzip |
| 02 | 8 KiB | none |
| 03 | 16 KiB | gzip |
| 04 | 24 KiB | none |
| 05 | 32 KiB | gzip |
| 06 | 48 KiB | none |
| 07 | 64 KiB | gzip |
| 08 | 80 KiB | none |
| 09 | 96 KiB | gzip |
| 10 | 128 KiB | none |

Five of the ten asset requests are compressed; this is 50% **by request count**, not bytes.
Each page has 600 KiB of decoded static assets. The deterministic bodies are prebuilt by the
local fixture, so compression CPU is not included in server load. Every request is fetched;
no browser cache is simulated. TLS is locally self-signed and connections are reused.
HTTP/1.1 is the default; the separate HTTP/2 comparison uses multiplexed connections.

There is 2.5 seconds of think time between T1 and T2 and **26-second start-to-start iteration
pacing**. Thus 26 requests per iteration target one request/second/user, or ~4,000 RPS once
averaged over complete pacing cycles. The full comparison uses **115 seconds including a 26-second ramp**. After warm-up, the
measurement window is **seconds 55–107 after the first observed request poll: a 52-second
plateau at all 4,000 users**, exceeding the requested 30 seconds and spanning two complete
26-second pacing cycles. CPU and throughput are computed from cumulative counters at the
window boundaries. The separate BreakTest profile captures approximately seconds 55–107
after process launch.

This is a stable **user-count plateau**, not a promise of flat instantaneous RPS. JMeter's
native ramp produces uneven page-start phases, causing repeating short-term throughput waves.
Five-second rates and both complete-cycle rates are retained. `--report-rate-misses` keeps
below-target throughput as an explicit performance finding while still rejecting request
errors, audit failures, count mismatches, missing users or missing routes. Do not discard a
slower engine's run merely to improve its reported result. CPU per request is reported alongside
CPU percentages to account for differences in achieved throughput.

## Equivalent engine implementations

| Engine | Parallel mechanism | Transaction boundary |
| --- | --- | --- |
| BreakTest Rust | `parallel`, `maxConcurrency: 10`; HTTP connection limit 10 | Native transaction |
| k6 | `http.batch`, `batch: 10`, `batchPerHost: 10` | Native group |
| Gatling | Explicit `.resources(...)`, `maxConnectionsPerHost(10)` | Native group |
| Locust | `gevent.pool.Pool(10)`, FastHttpUser `concurrency = 10` | Python transaction function, joined before return |
| BreakTest JMeter fork | Native Parallel Controller, `max_parallel = 10` | Native Transaction Controller |

Gatling attaches resources to the last sequential request: the ten asset requests begin after
that response, matching the other engines. Locust has no native transaction-controller metric;
its function provides the same execution scope. HTTP counts exclude transaction/group samples.
The JMeter fork uses HttpClient5 HTTP/1.1 and `-Xms256m -Xmx8g` with virtual threads.
Its installed older HTTP client raises the per-route pool limit via `concurrentDwn=true` and
`concurrentPool=10`, set on all samplers so the pool is sized correctly when first created.
`image_parser=false` prevents implicit embedded requests; the ten explicit controller children
are the only assets fetched. `max_connections_per_host=10` is also set for newer fork builds.
Locust uses one process and a shared TLS context, but per-user connection pools. Its installed
2.32.6 dispatcher normally spawns one-second batches; the benchmark's `SmoothDispatcher`
uses one user per dispatch on absolute ramp deadlines to match the other engines' continuous
ramp more closely. This changes startup scheduling only, not request handling or steady pacing.

BreakTest has **two inline script blocks per iteration**, one per transaction. The load-deadline
check is combined with that custom code; redundant pre-request script blocks are removed.
k6, Gatling and Locust also check the deadline at page entry and drain started pages. JMeter
uses its native thread-group deadline. BreakTest permits an eight-second drain grace before
hard cancellation. The grace does not change scheduled page-start duration.

Unused bodies follow each engine's normal static-content handling. BreakTest drains the
small and asset responses without decompression; its large responses need decoding for checks.
k6 assets use `responseType: 'none'`; other engines retain their normal behavior. This is a
comparison of equivalent user requests, not a promise of identical internal body processing.

## Validation

The fixture audits custom-code output and a sequential counter **per user identity**, since
parallel connection pools can move later page requests onto a different connection. It checks
all requests advertise gzip, counts all 26 routes, and independently counts audit failures.
Each accepted run must have zero errors, exact client/server HTTP counts and all users audited.
Connections are reported, not required to equal user count: HTTP/1.1 parallelism needs multiple
connections and pool reuse differs by engine. The broad sanity bound is 1–24 connections/user;
the bounded single-user validation checks actual overlap and reuse separately.

Use `--asset-delay-ms 50` only for functional validation: the fixture delays asset responses and
records the maximum number overlapping. With one user, ten overlapping requests prove actual
parallel execution. A run spanning two iterations verifies all 26 routes twice and connection
reuse. Default performance runs have **zero artificial delay**. Do not use delayed smoke-test
CPU measurements as performance results.

CPU/RSS are sampled every 0.5 s, process totals/peak RSS come from `wait4`; 100% CPU is one core.
Default Rust worker count is unchanged. No engine has a CPU limit. Raw plans, source copies,
binary hashes, metadata and client/server evidence are saved per run. The optional
`--body-variants 256` control changes the two large response bodies, leaving assets unchanged.

[Functional validation results](PAGE-VALIDATION.md) confirm parallel execution and connection reuse
in all five engines. These are correctness checks, not a fresh 4,000-user CPU comparison.

## Host capacity for the full comparison

This macOS host originally allocates ephemeral ports only in 49152–65535. The full parallel
workload needs up to 40,000 simultaneous client connections; a pilot failed with OS error 49
(`Can't assign requested address`). That pilot is rejected, not performance evidence.
Using several destination ports did not avoid this host's allocator limit, so the scripts retain
the original single-origin workload. Before the full run, an administrator must temporarily run:

```sh
sudo sysctl -w net.inet.ip.portrange.first=10000
```

Restore the original value after benchmarking:

```sh
sudo sysctl -w net.inet.ip.portrange.first=49152
```

The mock uses a dedicated accept thread and four response/TLS worker threads; its CPU is
measured separately. This prevents handshake work from blocking accepts during ramps.
The runner records the actual range in metadata and waits 35 seconds between engines for the
host's 30-second TIME_WAIT interval. Client and server CPU/RSS are sampled separately, and
`vm_stat` snapshots before/after each run record memory-pressure counters. No unrelated apps
are stopped. Do not treat results as an isolated-host capacity test.

## Running

```sh
cargo build --release -p bt-cli -p bt-engine --bin bt --example mock_https
python3 benches/mixed-https/make_jmx.py
javac -cp "$(cat benches/users-https/results/2026-11-15-scripted-2500-drained/gatling-classpath.txt)" \
  -d benches/mixed-https/classes benches/mixed-https/src/Users.java
cp benches/mixed-https/src/logback.xml benches/mixed-https/classes/
python3 benches/mixed-https/run.py --out benches/mixed-https/results/NEW-RUN --report-rate-misses \
  --gatling-classes benches/mixed-https/classes \
  --gatling-classpath benches/users-https/results/2026-11-15-scripted-2500-drained/gatling-classpath.txt
```

The default is three interleaved runs per engine. For bounded validation add
`--users 1 --ramp 0 --seconds 35 --repeats 1 --asset-delay-ms 50`.
`--tools`, `--jmeter-home`, `--bt-binary` and `--seconds` allow targeted runs.
The YAML template contains placeholders and an absolute deadline is generated afresh by the
runner; do not rerun an old generated YAML without updating its deadline.

[Original six-request comparison](RESULTS-2026-11-15.md) · [Historical profile](PROFILE-2026-11-15.md) ·
[Removed cache experiment](GZIP-CACHE-RESULTS.md)

## Stored benchmark evidence

Scripts, reports, per-run JSON/resource samples, exported profile stacks and allocation
analyses are versioned. Large JMeter `.jtl` and Gatling `simulation.log` sample logs are
kept as lossless `.gz` archives beside their original paths; use `gzip -dk FILE.gz` to
restore them when needed. Instruments `.trace` bundles stay local; their exported stacks
and analyses are retained. Generated `variant-*.gz` bodies from historical cache experiments
are omitted and can be regenerated by the runner's `--body-variants` option.

## HTTP/2 comparison

Use the same build commands above, then run:

```sh
python3 benches/mixed-https/run.py --out benches/mixed-https/results/NEW-H2-RUN \
  --http-version 2 --tools bt,k6,gatling,jmeter --users 4000 \
  --seconds 115 --ramp 26 --steady-start 55 --steady-duration 52 \
  --repeats 3 --report-rate-misses \
  --gatling-classes benches/mixed-https/classes \
  --gatling-classpath benches/users-https/results/2026-11-15-scripted-2500-drained/gatling-classpath.txt
```

The runner requires every workload request to use HTTP/2 and exactly one workload
connection per VU. A one-user validation with `--asset-delay-ms 100` verifies ten
overlapping asset streams. Locust is omitted because the existing FastHttpUser
implementation does not support HTTP/2. Use a freshly built current BreakTest JMeter
fork: the older installed JAR lacked the shared HTTP/2 reactor. See the
[HTTP/2 report](HTTP2-RESULTS.md) for build provenance and separate historical results.
