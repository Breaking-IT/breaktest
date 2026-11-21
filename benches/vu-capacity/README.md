# VU capacity by memory budget

From the repository root, build the release client and run the benchmark on macOS or Linux.
The runner uses Python 3.9 or later, Node.js and OpenSSL. The loaded case needs at least six available
file descriptors and local TCP ports per VU in each trial. The runner raises its soft
descriptor limit as far as the system allows, up to 65,536, and tests the largest feasible count before reporting a
descriptor-limited lower bound (`overBudgetVUs: null`). Give the client and server enough
host memory to finish a trial above 1 GB.

```sh
cargo build --release -p bt-cli
python3 benches/vu-capacity/run.py --out /tmp/vu-capacity.json
```

- **Idle** starts all TypeScript VUs with zero ramp, sleeps each for three seconds and counts
  each wake-up. A passing run finishes in under six seconds, so all sleep intervals overlap.
- **Loaded** ramps up one VU every five milliseconds. Each VU starts five real
  `vu.background` branches that sleep and wake every 250 ms. After all five enter their loops,
  the VU sends six parallel HTTPS requests. The loopback HTTP/1.1 peer waits until all
  `6 × VUs` distinct sockets have pending requests, holds them together for one second,
  then replies. Each VU joins its branches. The runner checks all six responses and five
  branch completions per VU, as well as engine and script errors.

Each trial uses a fresh release client with the default worker count. The operating system
reports the client's lifetime peak resident set size, including startup and teardown. The
peer runs in another process. Kernel socket buffers and peer memory are outside this budget.
The thresholds are decimal 500,000,000 and 1,000,000,000 bytes.

The runner increases the VU count to cross each budget, then bisects until the passing and
over-budget counts differ by at most 5% of the passing count (or one VU). Counts are measured
once per profile and reused across the two searches. The JSON retains peak bytes for each
count. A trial that does not complete its workload is retried, up to three attempts, and
listed under `excludedTrials`. After an interruption, `--resume` continues with the peaks
already in `--out`, preserving other profiles and prior exclusions. Checkpoints are replaced
atomically. Resume requires the same host (machine ID digest, platform and logical CPU count), a matching engine name and,
for BreakTest, a matching binary SHA-256; for k6 and Gatling, a matching tool version. Start a
new file for older results without this identity. A fresh search can run when the machine ID,
Gatling version, or JVM version cannot be determined, but its checkpoint cannot be resumed. With a higher
descriptor limit, resume can extend an earlier lower bound. These brackets describe a single run on this machine. Allow headroom for run-to-run
variation when picking a deployment limit.

## Measured capacity on Apple M4 Pro

macOS 27.0.1, 14 logical CPUs, 48 GiB RAM. The idle rows and the rows marked "before" come
from a release build of the working tree at `d2edfa0`, before the HTTP request future was
made smaller. That search used `--profiles idle loaded`
([raw peaks and brackets](results-m4-pro.json)). The current loaded rows come from the
optimized build ([raw peaks](results-optimized-loaded-m4-pro.json),
[details](LOADED-OPTIMIZATIONS.md)): the fit is the highest count within the budget in all
three of its trials, shown with the highest of those peaks. The over-budget count is the
lowest with a trial above the budget. Idle was not measured again.

| Case | Budget | Highest measured fit | Peak RSS | Next measured over budget | Peak RSS |
|---|---:|---:|---:|---:|---:|
| Idle | 500 MB | 23,552 VUs | 488.5 MB | 24,576 VUs | 513.7 MB |
| Idle | 1 GB | 52,224 VUs | 999.8 MB | 53,760 VUs | 1,026.3 MB |
| Loaded | 500 MB | 2,675 VUs | 479.6 MB | 2,816 VUs | 502.4 MB |
| Loaded | 1 GB | 5,664 VUs | 961.9 MB | 5,888 VUs | 1,004.9 MB |
| Loaded, before | 500 MB | 1,792 VUs | 490.5 MB | 1,856 VUs | 503.5 MB |
| Loaded, before | 1 GB | 4,060 VUs | 993.0 MB | 4,176 VUs | 1,037.2 MB |

## Gatling and k6 comparison

The comparison uses the same TLS peer, one-second hold, decimal RSS budgets and search
resolution. Every measured trial launches a fresh client. Compilation and dependency
resolution run outside the measured process.

```sh
python3 benches/vu-capacity/compare.py --tool k6 --out /tmp/vu-k6.json
python3 benches/vu-capacity/compare.py --tool gatling --out /tmp/vu-gatling.json
```

Gatling needs Maven and a JDK supporting the repository's launcher flags (this run used
OpenJDK 27 and Gatling 3.14.3). To reuse an already resolved dependency classpath, pass
`--gatling-classpath FILE`. The JVM uses G1 and `-Xmx1G` for both RSS budgets. Peak RSS
includes the JVM, native allocations and Gatling's end-of-run assertion processing.
k6 used v2.3.0 with the per-VU-iterations executor and one iteration per VU.

- **Idle** uses a three-second Gatling pause or k6 sleep. For Gatling above two million
  users the pause is 12 seconds, increasing to 45 seconds above six million so the last
  user can start before the first one wakes. Gatling checks that all sessions
  were inside the pause together and that all completed. k6 checks that the last VU entered
  sleep before the first VU woke and that every iteration completed.
- **Loaded** uses five independent 250 ms timers per VU in both clients. Gatling schedules
  tasks on the session's Netty event loop, then cancels and counts each timer after the
  requests finish. A parent GET triggers six parallel HTTP resources, adding one setup
  request per VU. Its injection ramp rounds up to whole seconds. k6 uses five async
  functions waiting on timers alongside six concurrent `http.asyncRequest` calls. Every VU
  awaits its requests and all five background functions. The peer requires all six sockets
  per VU to coexist, and each client checks successful requests and task completions.

For Gatling trials above 6,600 VUs the peer listens on multiple loopback ports.
Above 9,000, it uses both IPv4 and IPv6 loopback to expand the local port pool. Gatling
assigns a single base URL to each VU. All listeners share one barrier, so every socket
across every origin must be live at once. Failed setup, incomplete overlap or requests that
timed out invalidate the trial.

| Engine | Workload | Budget | Highest tested fit | Peak RSS | Next tested over budget | Peak RSS |
|---|---|---:|---:|---:|---:|---:|
| gatling | idle | 500 MB | 1,277,952 | 494.0 MB | 1,310,720 | 509.4 MB |
| gatling | idle | 1,000 MB | 5,406,720 | 990.4 MB | 5,570,560 | 1,042.5 MB |
| gatling | loaded | 500 MB | 1,600 | 445.1 MB | 1,650 | 553.5 MB |
| gatling | loaded | 1,000 MB | 10,827 | 998.9 MB | 11,343 | 1,071.7 MB |
| k6 | idle | 500 MB | 2,944 | 473.6 MB | 3,072 | 502.5 MB |
| k6 | idle | 1,000 MB | 5,888 | 921.1 MB | 6,144 | 1,005.0 MB |
| k6 | loaded | 500 MB | 640 | 452.3 MB | 672 | 513.5 MB |
| k6 | loaded | 1,000 MB | 1,344 | 966.5 MB | 1,386 | 1,060.9 MB |

These trials ran on the same M4 Pro as the BreakTest measurements. Some searches ran
concurrently and macOS was using swap. The figures describe observed resident memory for
short runs. A container hard limit or a sustained workload needs a separate measurement.
The Gatling idle scenario contains only session control and a pause.

[Raw Gatling results](results-gatling-m4-pro.json) · [Raw k6 results](results-k6-m4-pro.json)

## Profile live requests on macOS

```sh
python3 benches/vu-capacity/profile_waiting.py --users 1024 --out /tmp/bt-waiting
```

The profiler runs the loaded workload twice, first normally and then with malloc stack
logging. The peer signals when all six HTTP/1.1 requests per VU are pending and waits for
the profiler to release them. The runner collects RSS, `vmmap`, `heap`, and (in the second
run) live allocation stacks. It verifies the socket count before release and every response
and background completion afterward. Each output directory includes the exact generated
`breaktest.config.ts` and CLI summary. Pass `--bt /path/to/bt` to compare builds. The waits
for the barrier and for the client to finish grow with `--users`.

[Measured allocation breakdown and prototype results](WAITING-PROFILE.md).

[Loaded capacity, repeated CPU checks and stability results after the engine optimizations](LOADED-OPTIMIZATIONS.md).
