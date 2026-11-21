# Loaded capacity after shrinking the HTTP request future

Both builds came from the current working tree on the same 14-core Apple M4 Pro. The
before binary has SHA-256 `7dd4744fb45b5a67bcafbc3d9431a610ee82fd267907adb3fd1d16dd4e544259`;
the optimized binary has `5bbea2f79d08c6c010d437447cecb56af09d30bf196cd1f2a02012dcaaa2e70d`.
The changes return the Tokio retry-scope future directly and box the HTTP/3 setup future
at both connection sites.

## CPU and stability

Each paired trial gave both clients the same work, alternating before/after order.
All numbers below are changes in the mean across six pairs per case. CPU time includes
startup and teardown, user and system time. Hardware counters cover the whole client.
The second series used macOS `time -l`.

| Workload | CPU time, first series | CPU time, second series | Cycles, second series | Instructions, second series |
|---|---:|---:|---:|---:|
| Loaded (1,536 then 3,000 VUs) | +0.40% | +0.10% | +0.01% | −0.74% |
| 1,024 fresh HTTP/3 connections | +0.29% | +0.72% | −0.41% | −0.23% |
| 131,072 HTTPS requests in retry scopes | −1.65% | −0.85% | −0.76% | −1.19% |

Every loaded trial checked the simultaneous six-socket barrier and five branch completions
per VU. The other trials checked client errors and independent peer request/connection
counts. The retry CPU workload uses a successful request inside a retry scope. The
functional suites also cover failed attempts. All 6 HTTP/3, 13 retry and 60 TypeScript
flow release tests passed. Measurements on this shared host cannot resolve an absolute
zero CPU difference.

To reproduce, save the release client from each revision as `/tmp/bt-before` and
`/tmp/bt-after`. From the repository root run

```sh
cargo build --release -p bt-engine --example bench_target
python3 benches/vu-capacity/cpu_compare.py /tmp/bt-before /tmp/bt-after --out /tmp/cpu.json
python3 benches/vu-capacity/cpu_compare.py /tmp/bt-before /tmp/bt-after --users 3000 --hardware-counters --out /tmp/counters.json
python3 benches/vu-capacity/run.py --bt /tmp/bt-after --profiles loaded --out /tmp/capacity.json
```

## Capacity

| Client | 500 MB peak RSS | 1 GB peak RSS |
|---|---:|---:|
| BreakTest before, original search | 1,792 | 4,060 |
| BreakTest optimized, highest fit in search | 2,816 | 5,664 |
| BreakTest optimized, fit in all three trials | 2,675 | 5,664 |
| Gatling 3.14.3, original search | 1,600 | 10,827 |

At 500 MB the 2,816-VU trial peaked at 497.8 MB and its repeat at 502.4 MB.
At 2,675 VUs the three peaks were 479.6, 461.0 and 476.4 MB. At 1 GB the three
5,664-VU peaks were 958.5, 960.7 and 961.9 MB. The next count in the search,
5,888, peaked at 1,004.9 MB. The prior BreakTest and Gatling values are the previously
measured single-run fits on this host.

One single-listener 2,944-VU search trial encountered connection resets before the
barrier filled, causing the remaining requests to time out. The multi-listener repeat
completed with zero errors at 508.6 MB. All valid points use six distinct connections to
one origin per VU. The peer shares its barrier across listeners. CPU trials and memory
trials ran separately.

[Raw measurements](results-optimized-loaded-m4-pro.json) · [Earlier Gatling measurements](results-gatling-m4-pro.json)

## Receiving large bodies

On the same pair of workspace binaries, 32 VUs each received sixteen uncompressed
4 MiB responses from the local target, for 2 GiB per trial. The flow used
`response: "keep"` and checked the length and the first and last byte of every body
via `response.bytes()`. Across six alternating pairs, mean user plus system CPU time
was 1.245 s before and 1.203 s after for HTTP/1.1, and 1.200 s before and 1.133 s
after for HTTPS over HTTP/1.1. These short trials showed no increase in receive CPU.
Both builds used the same 64 KiB pooled socket read buffer.

[Per-run large-body measurements](results-large-body-m4-pro.json)

`large_body.py` runs this workload against `bench_target --body 4194304`. It was written
after these measurements and records CPU time only, without the hardware counters in the
file above. Compare its before and after figures with each other: absolute CPU times from
it need not match the recorded ones.

```sh
python3 benches/vu-capacity/large_body.py /tmp/bt-before /tmp/bt-after --out /tmp/large-body.json
```
