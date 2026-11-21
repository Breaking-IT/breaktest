# Benchmark rig

One command that measures what BreakTest Engine is built for, per protocol (HTTP, HTTPS,
HTTP/2, HTTP/3), against a local target:

| Suite | What runs | Numbers |
|---|---|---|
| `startup` | 1 user, 1 request, median of 9; with and without generating a fictional account reference header before the request | time from the first line of `main` to the first byte sent; whole process time |
| `cpu` | 1,000 / 10,000 / 50,000 requests/s for 20 s; every user sends 10 requests/s on a kept-alive connection | CPU microseconds per request (user + system, whole process, start-up included), achieved rate, errors, peak memory |
| `memory` | 1,000 / 10,000 / 50,000 mostly idle users (one request per 10 s each) | peak memory, and growth per extra user |

```bash
cargo build --release -p bt-cli && cargo build --release -p bt-engine --example bench_target
python3 benches/rig/run.py --out /tmp/rig              # this machine
python3 benches/rig/run.py --out /tmp/rig --quick      # a few minutes, small sizes
benches/rig/linux.sh                                   # Linux in Docker, pinned cores
```

`--k6` repeats the CPU suite with k6 (on PATH; no HTTP/3) at the same arrival rate.
`--suites`, `--protocols`, `--rates` and `--users` narrow a run. Results go to
`results.json` and `results.md` in the output directory, next to every generated TypeScript
project (one directory with a `breaktest.config.ts` per measurement).

The [VU capacity benchmark](../vu-capacity/README.md) measures how many sleeping VUs,
or VUs with six open HTTPS connections and five background tasks each, fit within 500 MB and 1 GB.

## Budgets

`--check benches/rig/budgets.json` fails the run when a number is more than the file's
tolerance over its budget, or when any request failed. Start-up times, which are well
under a millisecond, also get an absolute margin (`startupMarginMs`). Budgets are the last accepted
numbers of the Linux run; lower them when a change makes something better, and raise one
only with a reason in the commit message. The current budgets were measured with the former
YAML plans, where the `plain` start-up ran no JavaScript at all; every plan is now a TypeScript
project, so re-baseline the start-up budgets (and check the others) with the next Linux run.

```bash
benches/rig/linux.sh /tmp/rig-check --check benches/rig/budgets.json
```

## Reading the numbers

Archived runtime scripts use fictional account references. Their accompanying timing data
records the original runs.

- The target (`crates/bt-engine/examples/bench_target.rs`) is a separate process on
  `127.0.0.1`, 1 KB body. On Linux the target and the load generator are pinned to different
  cores with `taskset`; on macOS they share the machine and CPU numbers vary by 10 to 20%.
- CPU per request includes start-up and shutdown, so short runs at low rates look worse.
- Memory per user is the slope between the smallest and largest user count, which leaves
  out the fixed cost of the process.
- 50,000 users to one address and port need a wide local port range and a high file limit;
  `linux.sh` sets both. On macOS the memory suite stops at about 15,000 users.
- Linux in Docker on a Mac runs in a virtual machine. Use it to compare commits; numbers to
  publish need a real Linux host.

Not in the rig yet: the same plan through the JMeter fork, runs with the BreakTest DB
writer on, and large or compressed bodies.
