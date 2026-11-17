# TypeScript benchmarks

These harnesses run TypeScript projects (`breaktest.config.ts`) with a release binary against
local fixtures. Each measures `--binary` alone, or compares it with `--baseline` (a binary built
from `--baseline-revision`) on the same rendered project in alternating pairs. `gatling_cpu.py`
compares the same TypeScript workloads with Gatling. Earlier results in this directory compared
the former YAML plans with TypeScript in one binary; that comparison ended when YAML plans were
removed, and those result files are kept as history. The preserved Phase 0 source and evidence
remain in `../typescript-phase0`.

Build and finish tests before measuring. Do not run builds or other benchmarks concurrently.

```sh
cargo build --release -p bt-cli -p bt-engine --bin bt --example mock_https --example bench_target
python3 benches/typescript/run.py --out benches/typescript/results/mixed
python3 benches/typescript/cheap.py --out benches/typescript/results/cheap
# two binaries on the same projects
python3 benches/typescript/run.py --out DIR --baseline OLD/bt --baseline-revision COMMIT
```

`run.py` uses the audited mixed HTTPS HTTP/2 workload: 4,000 users, four workers,
26 requests per iteration, gzip, extraction/checks, two transactions, bounded parallel
assets and 26-second pacing, from the template `mixed.ts` (users, ramp, deadline and hard stop
are filled in per run). One warmup run (or pair) precedes the measured runs (or alternating
pairs). The fixture checks request counts, protocol, user headers, extracted token and
transaction sequence.

`cheap.py` measures native-only, synchronous hook, body read and unpaced throughput cases
against a 256-byte HTTP/1.1 target. Timed paced cases use a finite matching iteration count
(ten iterations per second per user) with a later safety deadline, so forced deadline
cancellation does not corrupt the comparison. Paced multi-user runs use a matching two-second
ramp to avoid a simultaneous connection burst overflowing the local listener. Unpaced runs complete a fixed request count;
`--saturation-users` and `--saturation-requests` control that throughput point. A single point
is not proof of maximum saturation; compare several user counts or inspect CPU saturation.
Twenty one-request starts per binary report instrumented CLI-start-to-first-byte p95
(the engine clock starts at main(), not OS process creation). Optional `--soak-seconds 1800` runs
retained-body/dynamic-URL soaks for each binary and reports RSS growth from the first
steady ten-minute window to the last ten-minute window. Each iteration closes its response
scope; this does not demonstrate reclamation inside one arbitrarily long invocation.

For long macOS runs, use `caffeinate -i python3 cheap.py ...` to inhibit idle sleep only
for the benchmark process. The cheap harness rejects a wall/monotonic clock gap over five
seconds; it does not bypass a user closing the lid or forcing sleep. Soaks allow deadline
headroom for finite iterations and use the actual final ten minutes for the RSS window.

Both harnesses preserve commands, plans, summaries, resource samples, fixture audits, binary
hashes and a source archive including new untracked implementation files. CPU is child
user+system CPU from `wait4`; peak RSS uses the platform-specific `ru_maxrss` unit; sampled
RSS comes from `ps`. JSON progress/summary reporting is enabled. Load runs do
not emit every sample (validation does), so this measures the usual aggregate reporting path.

`quick/` holds hand-run diagnostics: `quick/run.sh <bt> <project>` prints CPU per request of
one run of a small project from `quick/plans/` (`cheap-fixed.ts` and call-site variants
against `bench_target`); `quick/workers.sh` runs a mixed template with a fresh deadline;
`flat.py` and `tree.py` summarize `sample` call graphs; `quick/e2e/` is a functional check
against `quick/e2e/server.py` (`python3 server.py 18431 &` then `bt validate quick/e2e --test smoke`).

Report CPU/request, RSS, throughput, startup and request p99 separately. Do not combine them
into a single score. Scheduler lateness, allocation profiling and native Linux x86-64/ARM
platform gates need their own evidence; a local macOS run does not pass those gates.
