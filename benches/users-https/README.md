# Scripted, compressed HTTPS comparison

> New workload: [4,000-user mixed HTTPS comparison with Locust and the BreakTest JMeter fork](../mixed-https/RESULTS.md). The results below retain the earlier workload.


Extends Claude's original 5,000-user benchmark, found in
`.claude/worktrees/wp14-retry-3f728c/benches/users-https`. Its original evidence is in
`/private/tmp/claude-501/-Users-jvangaalen-git-breakingit-breaktest-rs--claude-worktrees-wp14-retry-3f728c/78fa8ada-a70b-4e1e-a278-1d644c8fbd2c/scratchpad/gatling/users-full`.
A copy of its original summary, run records and metadata is preserved in
[original-5000](original-5000/summary.json).
The original numbers included a five-second ramp inside the thirty-second test.

## Workload

- 2,500 users, five-second linear ramp, thirty seconds total, one HTTPS GET per
  second per user on a private HTTP/1.1 keep-alive connection.
- 65,536-byte deterministic ASCII response, gzip-compressed once before testing.
  Repeated record labels plus seeded varied hexadecimal values give a realistic
  compression ratio without charging compression CPU to the mock per request.
- Every iteration reads a per-user counter and the previous extracted token,
  increments the counter, generates a random integer, formats the current UTC time
  with millisecond precision, base64-encodes their concatenation, and saves the
  counter, timestamp and encoded string back to per-user state.
- Each response is decoded, checked for HTTP 200 and an end-of-body marker, and
  regex-extracted using `token=(benchmark-token-[0-9]+)`. The extracted value is
  checked and saved for the next iteration. BreakTest runs the TypeScript project
  in [`project/`](project/breaktest.config.ts) and k6 executes JavaScript; Gatling
  executes native Java callbacks with session variables. These compare typical
  custom-code execution in each tool, not identical language runtimes. Results
  recorded before November 2026 ran the former YAML plan with an inline script.
- No CPU limits; Gatling retains its original launcher settings including a 1 GiB
  maximum Java heap. No external target or metrics database.

## Measurement and validation

Three fresh processes per tool in rotating order: bt/k6/gatling,
k6/gatling/bt, gatling/bt/k6. Process CPU and RSS sampled every 0.5 seconds;
peak CPU is the busiest approximately one-second sampled window, including startup.
100% CPU is one core. OS `wait4` supplies whole-process CPU and peak RSS.
CPU/request includes startup and shutdown. Load averages cover the observed
request-producing interval (server polled once per second); steady CPU covers
approximately seconds 15–25 after requests start. These are sampled estimates.
The mock runs separately and is excluded from client measurements.

The runner rejects failed assertions, HTTP errors, unequal client/server request
counts, and any connection count other than exactly the user count. Control
connections are subtracted. Invalid runs cannot produce a successful summary.
k6 gets two seconds to finish in-flight iterations after the load deadline, avoiding
uncounted server-completed requests at abrupt shutdown. No new iterations start
during this grace period. Gatling checks its deadline after pacing, fixing the original extra final request.
The load window ends when server counts last increase, fixing inclusion of idle
shutdown time in the original harness.

## Reproduce

```bash
cargo build --release -p bt-cli
cargo build --release -p bt-engine --example mock_https
# Supply a Gatling 3.14.3 runtime classpath (one colon-separated line).
# pom.xml can resolve it using Maven dependency:build-classpath.
mkdir -p benches/users-https/classes
javac -proc:none -d benches/users-https/classes -cp "$(cat CLASSPATH)" benches/users-https/src/Users.java
cp benches/users-https/src/logback.xml benches/users-https/classes/
python3 benches/users-https/run.py --out /tmp/scripted-https-results \
  --gatling-classes benches/users-https/classes --gatling-classpath CLASSPATH
```

`run.py` passes `--users`, `--ramp-up` and `--duration` to `bt run`, so the project itself
stays unchanged; a copy of it is stored with the results. `compare_binaries.py` and
`worker_probe.py` repeat `run.py` for two binaries or several worker counts; `ablate.py`
runs variants of the project without the per-user script work or without the regex
extraction, and with stored (uncompressed) gzip; `profile.py` attaches a profiler to a run.

The output directory must be new. k6 and Java must be on PATH. The recorded run
uses Gatling 3.14.3 with locally available netty-tcnative 2.0.61.Final (including
macOS arm64 native library), as Claude's original benchmark did. The exact
classpath, source snapshots, binary hashes, generated payload, samples and run
summaries are saved with results. Current BreakTest is rebuilt from this checkout;
it is not the old WP14 binary.

This is an interactive developer Mac, not an isolated host or maximum-throughput
test. Background applications can influence results. Metadata records power state
and background processes; compare these numbers only within this workload.

Follow-up: [implemented UTF-8 fast path and measured before/after results](UTF8-RESULTS.md).

Follow-up: [zlib-rs compatibility and A/B results](ZLIB-RESULTS.md); [fresh three-tool comparison](RESULTS.md).

Follow-up: [regex early stopping, refreshed profiles, worker and native-decoder experiments](REGEX-PROFILE.md).

Follow-up: [native zlib implemented and measured through MultiGzDecoder](NATIVE-ZLIB-RESULTS.md); [refreshed k6/Gatling table](RESULTS.md).

## Stored benchmark evidence

Scripts, reports, per-run JSON/resource samples, exported profile stacks and allocation
analyses are versioned. Large JMeter `.jtl` and Gatling `simulation.log` sample logs are
kept as lossless `.gz` archives beside their original paths; use `gzip -dk FILE.gz` to
restore them when needed. Instruments `.trace` bundles stay local; their exported stacks
and analyses are retained. Generated `variant-*.gz` bodies from historical cache experiments
are omitted and can be regenerated by the runner's `--body-variants` option.
