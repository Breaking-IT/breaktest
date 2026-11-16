# TypeScript versus native YAML

This suite compares the two authoring/execution paths in the **same release binary**.
The YAML inputs use the former native step engine, including its existing JavaScript hooks.
This controls native HTTP engine/compiler changes; it is not a comparison with an unidentified
historical binary. The preserved Phase 0 source and evidence remain in `../typescript-phase0`.

Build and finish tests before measuring. Do not run builds or other benchmarks concurrently.

```sh
cargo build --release -p bt-cli -p bt-engine --bin bt --example mock_https --example bench_target
python3 benches/typescript/run.py --out benches/typescript/results/mixed
python3 benches/typescript/cheap.py --out benches/typescript/results/cheap
```

`run.py` uses the audited mixed HTTPS HTTP/2 workload: 4,000 users, four workers,
26 requests per iteration, gzip, extraction/checks, two transactions, bounded parallel
assets and 26-second pacing. One warmup pair precedes five measured alternating pairs.
The fixture checks request counts, protocol, user headers, extracted token and transaction
sequence. TS uses its VU ID where the YAML script creates a random user label; the required
wire semantics are equivalent, but this small CPU-work difference is disclosed.

`cheap.py` measures native-only, synchronous hook, body read and unpaced throughput cases
against a 256-byte HTTP/1.1 target. Timed paced cases use a finite matching iteration count
(ten iterations per second per user) with a later safety deadline, so forced deadline
cancellation does not corrupt the comparison. Paced multi-user runs use a matching two-second
ramp to avoid a simultaneous connection burst overflowing the local listener. Unpaced runs complete a fixed request count;
`--saturation-users` and `--saturation-requests` control that throughput point. A single point
is not proof of maximum saturation; compare several user counts or inspect CPU saturation.
Twenty one-request starts per frontend report instrumented CLI-start-to-first-byte p95
(the engine clock starts at main(), not OS process creation). Optional `--soak-seconds 1800` runs
retained-body/dynamic-URL soaks for both frontends and reports RSS growth from the first
steady ten-minute window to the last ten-minute window. Each iteration closes its response
scope; this does not demonstrate reclamation inside one arbitrarily long invocation.

For long macOS runs, use `caffeinate -i python3 cheap.py ...` to inhibit idle sleep only
for the benchmark process. The cheap harness rejects a wall/monotonic clock gap over five
seconds; it does not bypass a user closing the lid or forcing sleep. Soaks allow deadline
headroom for finite iterations and use the actual final ten minutes for the RSS window.

Both harnesses preserve commands, plans, summaries, resource samples, fixture audits, binary
hashes and a source archive including new untracked implementation files. CPU is child
user+system CPU from `wait4`; peak RSS uses the platform-specific `ru_maxrss` unit; sampled
RSS comes from `ps`. JSON progress/summary reporting is enabled on both paths. Load runs do
not emit every sample (validation does), so this measures the usual aggregate reporting path.

Report CPU/request, RSS, throughput, startup and request p99 separately. Do not combine them
into a single score. Scheduler lateness, allocation profiling and native Linux x86-64/ARM
platform gates need their own evidence; a local macOS run does not pass those gates.
