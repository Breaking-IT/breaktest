# TypeScript / Gatling CPU acceptance

The user selected a prospective CPU target on 2026-11-16: TypeScript must consume at
least 20% less CPU per successful request than Gatling. Historical YAML-relative CPU
failures remain recorded; this comparison implements the amended target.

`gatling_cpu.py` runs a warmup pair followed by five alternating measured pairs for:

| Case | Completed work per engine/run | Transport | Load |
| --- | --- | --- | --- |
| Mixed | 4,000 users × 4 iterations × 26 requests = 416,000 | HTTPS HTTP/2 | 26-second ramp and iteration pacing; two page transactions; ten parallel assets per page |
| Cheap | 1,000 users × 300 iterations = 300,000 | HTTP/1.1 | Two-second ramp; 100 ms pacing; 256-byte response; native status check |

Both use existing frozen fixtures. Mixed pages perform the same timestamp/random/base64
work, body assertion, token extraction and token validation. Fixed completed iterations
avoid different deadline origins and preserve exact route counts. Gatling's HTTP/2 option
is enabled explicitly. All requests must succeed, every configured mixed user must reach
the audited endpoint, and mixed protocol/content/per-route counters must match exactly.
Cheap server totals must match the exact expected/client counts. The cheap fixture does
not provide per-user or per-route counters; this limitation is not a mixed-case audit claim.

Both clients emit aggregate console statistics, without per-request output files. Gatling
uses `gatling.conf` with only the console writer and analytics disabled; `logback.xml`
prevents accidental DEBUG logging. Request checks remain enabled. The harness checks zero
failed requests rather than enabling Gatling's global assertion processor, which requires
a per-request file. Clean process exit and no runtime/cleanup exceptions are required.

CPU is user + system time from `wait4` for the client process, including startup and
shutdown, divided by successful requests. Fixture/harness CPU is excluded for both.
Steady CPU is also measured from process CPU counters and server request counters, sampled
every 0.5 seconds and interpolated at fixed window boundaries. The mixed window covers two
26-second cycles, starting 30 seconds after the first observed request. The cheap window
covers seconds 5–25 after the first observed request. This prevents JVM startup from being
the sole source of an apparent CPU advantage. Every JVM is a fresh process; the separate
warmup pair does not warm the measured JVM's JIT. The within-run steady window provides
that distinction; it is not proof of an asymptotic JIT plateau.

Report median ratios and individual paired ratios. A conservative automatic pass requires
TS/Gatling <= 0.80 for both full-run and steady CPU, in every pair as well as the medians.
Otherwise inspect dispersion and report failure or inconclusive evidence; do not change
the target. This is a paced workload comparison, not a maximum-throughput benchmark.
TypeScript uses four workers for mixed and two for cheap; Gatling retains default executor
sizing. Neither process has CPU affinity or a CPU quota. RSS is reported separately and
this CPU decision does not waive the existing memory gate.

Build Java classes before measurement (Gatling 3.14.3 jars are listed in the saved classpath):

```bash
mkdir -p /tmp/bt-gatling-cpu-classes
javac -cp "$(cat benches/users-https/results/2026-11-15-scripted-2500-drained/gatling-classpath.txt)" \
  -d /tmp/bt-gatling-cpu-classes benches/typescript/gatling/*.java
cp benches/typescript/gatling/gatling.conf benches/typescript/gatling/logback.xml /tmp/bt-gatling-cpu-classes/
```

Invoke `gatling_cpu.py --help` for required frozen binary/fixture paths. Run `--pilot
--pairs 1` in a separate output directory first; pilot CPU numbers are not gate evidence.
Run full measurements under `caffeinate -i` on macOS, without concurrent builds or other
benchmarks. Sleep/clock discontinuity, a missing steady window, count mismatch or failed
audit invalidates a run. Hashes of binaries, Java sources/classes, config and dependency
jars are saved with commands, raw resource samples and audits. Runtime source provenance
is copied from `candidate-build.json` when present and its binary digest is verified.
