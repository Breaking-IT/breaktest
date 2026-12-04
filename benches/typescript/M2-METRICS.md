# M2: instruction and cycle counters, noise floor, PR 80 and PR 82 (2026-12-04)

Card M2 of `reports/cpu-memory-optimization-plan.md`. Host: Apple M4 Pro, macOS 27.0.1, same Mac that is
used for development. Paired runs, three pairs per comparison. Nothing was committed.

## Binaries (identified by commit; the harness records only the `benchmarks` branch revision and the checksum)

| Name | Commit | Built from | Path | sha256 (first 12) |
|---|---|---|---|---|
| main | `ca63a402` (`origin/main`) | `bt-bench-main` | `bt-bench-main/target/release/bt` | 2cee9101acc1 |
| PR 80 | `f1bbce72` (`origin/codex/compact-async-frames`) | `bt-bench-pr80` | `bt-bench-pr80/target/release/bt` | 0ff9bf9488ca |
| PR 82 (candidate) | `d5c7bdd6` (`origin/codex/h2-tls-read-ahead`, contains PR 80 and PR 82) | `bt-bench-cand` | `bt-bench-cand/target-cli/release/bt` | 96a9e7e8dbc9 |

All three: `cargo build --release --locked -p bt-cli` (PR 80 with `BREAKTEST_CARGO_BUDGET=off`). "PR 82" below means the
candidate `d5c7bdd6`, so "main to PR 82" is PR 80 plus PR 82, and "PR 80 to PR 82" isolates PR 82. Fixtures:
`mock_https` and `bench_target` from `bt-bench-cand/target/release/examples/`.

## What was added to the harness

`run.py` gained a `Counters` class, used by `run.py` and `cheap.py`. It calls `proc_pid_rusage(pid, RUSAGE_INFO_V4)` from
libproc through `ctypes` and keeps the last reading (`ri_instructions`, `ri_cycles`). The existing loop is unchanged
(same `ps -o rss=,time=` call, same 0.5 s sleep, same checks). Only `os.wait4(pid, WNOHANG)` became `counters.wait4(pid)`:
it first peeks with `os.waitid(P_PID, pid, WEXITED|WNOHANG|WNOWAIT)`, reads the counters (of the live process, or of the
exited but not yet reaped one) and then calls `wait4`. Reading the unreaped process matters: it works on macOS and
avoids losing the last up to 0.5 s of work, including shutdown. No extra `ps` call and no extra sampled process.

Written per run to `runs.json` and `usage.json`: `instructions`, `cycles`, `instructionsPerRequest`, `cyclesPerRequest`
(raw counts, not scaled; CPU stays in µs per request). The summaries (`comparison.json`) carry medians and relative
percent for the two per-request fields. `m2_pairs.py` prints per-run values and paired differences from a result folder.

### Cross-check against `/usr/bin/time -l`

- The reader was run on the same process that `time -l` ran (the grandchild, read while alive): `python3` loop, three runs,
  instructions ratio 0.9987 to 0.9999, cycles 0.9979 to 0.9995 (the reader misses only the last milliseconds).
- `bt` native cheap run (300 users, 10 s, 30,000 requests), `time -l` against the same process read live: ratio 1.0000.
  Harness-style reader (unreaped process) on a second run of the same plan: 131,846 and 133,172 instructions per request,
  against 132,914 and 132,827 from `time -l` runs: within 0.8%.
- Kernel work is included in both counters. `dd if=/dev/zero of=/dev/null bs=1 count=1000000` (2,000,000 syscalls): user
  0.108 s, system 0.765 s, 14.3 G instructions (about 7,150 per syscall), 3.7 G cycles. User code of `dd` cannot account for 14 G
  instructions, so the kernel's share is counted. The counters follow user plus system CPU, not user alone.
- Instructions are steady, cycles and time are not: three identical runs of the python loop gave 22.5, 23.2 and 23.9 G
  instructions (6% spread, on the same CPU time spread), so a pure compute loop can vary too; the same-binary `bt` runs
  below are much tighter.

## Settings

- Mixed HTTP/2: `--users 4000 --workers 4 --seconds 115 --ramp 26 --pairs 3 --cooldown 3`, one warmup pair excluded.
- Cheap HTTP/1.1: `--pairs 3 --cases native saturation --startup-runs 2`, default size (1,000 users, 2 workers), warmup excluded.
  `newUserEachIteration:false` as set in M1.
- All runs passed the harness audits (zero errors, protocol and count audits for the mixed workload; exact server counts for cheap).
  No run was repeated or aborted.
- Pair order alternates: pair 1 and 3 run the first binary first, pair 2 the second first.
- Paired difference of pair i = 100 * (second_i / first_i - 1). "Max abs" is the largest absolute difference in the
  three pairs; it is the yardstick used for the verdicts below. Three pairs is a small sample: the noise floor itself is
  only roughly known.

## Noise floor: the same binary (`d5c7bdd6`) against itself

Per-pair values are listed in pair order (pair 1 / 2 / 3). The spread of the paired differences is the smallest
effect each metric can resolve.

### Noise floor, mixed
| metric | first per pair | second per pair | paired difference % per pair | median | mean | sd | max abs |
|---|---|---|---|---|---|---|---|
| CPU µs/request | 88.08 / 90.50 / 92.59 | 89.78 / 88.61 / 91.23 | +1.93 / -2.08 / -1.47 | -1.47 | -0.54 | 2.16 | 2.08 |
| instructions/request | 419,507 / 419,684 / 419,208 | 419,821 / 419,891 / 418,529 | +0.07 / +0.05 / -0.16 | +0.05 | -0.01 | 0.13 | 0.16 |
| cycles/request | 226,931 / 222,197 / 220,646 | 227,061 / 230,282 / 225,003 | +0.06 / +3.64 / +1.97 | +1.97 | +1.89 | 1.79 | 3.64 |
| average RSS MiB | 375.1 / 347.4 / 363.6 | 344.9 / 340.5 / 367.8 | -8.05 / -1.99 / +1.16 | -1.99 | -2.96 | 4.68 | 8.05 |
| peak RSS MiB | 442.9 / 429.3 / 435.5 | 434.4 / 428.9 / 423.9 | -1.91 / -0.11 / -2.66 | -1.91 | -1.56 | 1.31 | 2.66 |

### Noise floor, cheap native
| metric | first per pair | second per pair | paired difference % per pair | median | mean | sd | max abs |
|---|---|---|---|---|---|---|---|
| CPU µs/request | 29.19 / 30.53 / 30.34 | 29.75 / 30.41 / 30.05 | +1.91 / -0.41 / -0.95 | -0.41 | +0.18 | 1.52 | 1.91 |
| instructions/request | 113,171 / 113,894 / 113,706 | 113,513 / 113,853 / 113,859 | +0.30 / -0.04 / +0.13 | +0.13 | +0.13 | 0.17 | 0.30 |
| cycles/request | 76,229 / 75,858 / 76,098 | 74,720 / 74,907 / 76,418 | -1.98 / -1.25 / +0.42 | -1.25 | -0.94 | 1.23 | 1.98 |
| average RSS MiB | 86.8 / 87.4 / 83.9 | 87.0 / 83.9 / 85.1 | +0.23 / -4.02 / +1.39 | +0.23 | -0.80 | 2.85 | 4.02 |
| peak RSS MiB | 104.2 / 102.2 / 102.1 | 106.9 / 100.9 / 97.5 | +2.61 / -1.28 / -4.53 | -1.28 | -1.07 | 3.57 | 4.53 |

### Noise floor, cheap saturation
| metric | first per pair | second per pair | paired difference % per pair | median | mean | sd | max abs |
|---|---|---|---|---|---|---|---|
| CPU µs/request | 15.76 / 15.95 / 15.82 | 15.71 / 15.27 / 15.42 | -0.31 / -4.24 / -2.58 | -2.58 | -2.38 | 1.97 | 4.24 |
| instructions/request | 107,325 / 107,370 / 107,483 | 107,342 / 107,562 / 107,504 | +0.02 / +0.18 / +0.02 | +0.02 | +0.07 | 0.09 | 0.18 |
| cycles/request | 59,239 / 59,729 / 59,212 | 58,831 / 58,121 / 58,033 | -0.69 / -2.69 / -1.99 | -1.99 | -1.79 | 1.02 | 2.69 |
| average RSS MiB | 108.8 / 95.1 / 109.3 | 110.2 / 106.2 / 113.4 | +1.25 / +11.67 / +3.68 | +3.68 | +5.53 | 5.45 | 11.67 |
| peak RSS MiB | 211.3 / 216.7 / 208.1 | 199.1 / 215.9 / 227.3 | -5.80 / -0.38 / +9.26 | -0.38 | +1.03 | 7.63 | 9.26 |

Summary of the noise floor (sd of the paired differences, max abs in brackets):

| metric | mixed | cheap native | cheap saturation |
|---|---|---|---|
| CPU µs/request | 2.16% (2.08) | 1.52% (1.91) | 1.97% (4.24) |
| instructions/request | **0.13% (0.16)** | **0.17% (0.30)** | **0.09% (0.18)** |
| cycles/request | 1.79% (3.64) | 1.23% (1.98) | 1.02% (2.69) |
| average RSS | 4.68% (8.05) | 2.85% (4.02) | 5.45% (11.67) |
| peak RSS | 1.31% (2.66) | 3.57% (4.53) | 7.63% (9.26) |

Instructions per request resolve about 0.3% in every workload; CPU time and cycles resolve only about 2 to 4%;
RSS about 4 to 12%.

## Comparisons

### main to PR 82, mixed
| metric | main per pair | PR 82 per pair | paired difference % per pair | median | mean | sd | max abs |
|---|---|---|---|---|---|---|---|
| CPU µs/request | 96.12 / 97.69 / 97.77 | 95.87 / 96.50 / 97.66 | -0.26 / -1.22 / -0.11 | -0.26 | -0.53 | 0.60 | 1.22 |
| instructions/request | 424,935 / 427,595 / 427,761 | 419,175 / 417,405 / 419,030 | -1.36 / -2.38 / -2.04 | -2.04 | -1.93 | 0.52 | 2.38 |
| cycles/request | 235,499 / 228,762 / 232,283 | 203,829 / 205,807 / 224,302 | -13.45 / -10.03 / -3.44 | -10.03 | -8.97 | 5.09 | 13.45 |
| average RSS MiB | 368.3 / 384.4 / 400.3 | 372.3 / 371.2 / 381.0 | +1.08 / -3.42 / -4.83 | -3.42 | -2.39 | 3.09 | 4.83 |
| peak RSS MiB | 452.1 / 437.0 / 477.1 | 446.2 / 440.9 / 457.1 | -1.32 / +0.91 / -4.20 | -1.32 | -1.53 | 2.56 | 4.20 |

### PR 80 to PR 82, mixed
| metric | PR 80 per pair | PR 82 per pair | paired difference % per pair | median | mean | sd | max abs |
|---|---|---|---|---|---|---|---|
| CPU µs/request | 96.14 / 96.69 / 97.59 | 94.89 / 96.12 / 98.35 | -1.30 / -0.59 / +0.78 | -0.59 | -0.37 | 1.06 | 1.30 |
| instructions/request | 421,410 / 421,138 / 420,898 | 418,685 / 419,048 / 418,796 | -0.65 / -0.50 / -0.50 | -0.50 | -0.55 | 0.09 | 0.65 |
| cycles/request | 236,874 / 214,931 / 205,649 | 241,662 / 216,971 / 206,245 | +2.02 / +0.95 / +0.29 | +0.95 | +1.09 | 0.87 | 2.02 |
| average RSS MiB | 369.6 / 378.8 / 375.9 | 363.9 / 375.1 / 369.3 | -1.55 / -0.96 / -1.75 | -1.55 | -1.42 | 0.41 | 1.75 |
| peak RSS MiB | 437.4 / 463.0 / 449.5 | 444.3 / 451.5 / 443.5 | +1.57 / -2.48 / -1.36 | -1.36 | -0.75 | 2.09 | 2.48 |

### main to PR 82, cheap native
| metric | main per pair | PR 82 per pair | paired difference % per pair | median | mean | sd | max abs |
|---|---|---|---|---|---|---|---|
| CPU µs/request | 33.43 / 32.77 / 32.24 | 32.59 / 30.68 / 30.70 | -2.52 / -6.35 / -4.75 | -4.75 | -4.54 | 1.93 | 6.35 |
| instructions/request | 120,216 / 120,081 / 119,104 | 113,918 / 111,831 / 113,092 | -5.24 / -6.87 / -5.05 | -5.24 | -5.72 | 1.00 | 6.87 |
| cycles/request | 71,510 / 69,589 / 68,069 | 69,829 / 62,892 / 65,831 | -2.35 / -9.62 / -3.29 | -3.29 | -5.09 | 3.96 | 9.62 |
| average RSS MiB | 99.2 / 100.8 / 97.9 | 93.2 / 85.1 / 88.7 | -6.06 / -15.56 / -9.41 | -9.41 | -10.34 | 4.82 | 15.56 |
| peak RSS MiB | 111.8 / 111.0 / 110.2 | 107.2 / 101.0 / 108.2 | -4.14 / -9.06 / -1.84 | -4.14 | -5.01 | 3.69 | 9.06 |

### main to PR 82, cheap saturation
| metric | main per pair | PR 82 per pair | paired difference % per pair | median | mean | sd | max abs |
|---|---|---|---|---|---|---|---|
| CPU µs/request | 16.44 / 16.64 / 16.22 | 15.76 / 15.75 / 15.88 | -4.13 / -5.33 / -2.06 | -4.13 | -3.84 | 1.66 | 5.33 |
| instructions/request | 114,151 / 114,251 / 113,432 | 107,711 / 107,425 / 107,633 | -5.64 / -5.97 / -5.11 | -5.64 | -5.58 | 0.43 | 5.97 |
| cycles/request | 62,862 / 62,495 / 61,016 | 59,590 / 59,527 / 60,741 | -5.21 / -4.75 / -0.45 | -4.75 | -3.47 | 2.62 | 5.21 |
| average RSS MiB | 117.0 / 115.4 / 115.2 | 113.8 / 93.1 / 114.7 | -2.68 / -19.29 / -0.49 | -2.68 | -7.49 | 10.28 | 19.29 |
| peak RSS MiB | 200.8 / 214.9 / 204.0 | 200.9 / 211.2 / 226.1 | +0.05 / -1.72 / +10.81 | +0.05 | +3.05 | 6.78 | 10.81 |

### Verdicts

Rule: a metric is "outside the noise" when all three pair differences have the same sign and each exceeds the
max abs of the same metric in the matching noise-floor table above. Otherwise it is "inside", and no gain or loss is claimed.

| Comparison | CPU µs/req | instructions/req | cycles/req | average RSS | peak RSS |
|---|---|---|---|---|---|
| mixed, main to PR 82 | inside (median -0.26%) | **outside: -1.4, -2.4, -2.0% (median -2.04%)** | inside (-13.5, -10.0, -3.4%; one pair under the 3.64 band; direction consistent but not resolved) | inside | inside |
| mixed, PR 80 to PR 82 | inside | **outside: -0.65, -0.50, -0.50% (median -0.50%)** | inside | inside (-1.5%) | inside |
| cheap native, main to PR 82 | outside by the rule (-2.5, -6.4, -4.8%; band 1.91) | **outside: -5.2, -6.9, -5.1%** | outside by the rule (-2.4, -9.6, -3.3%; band 1.98) | outside by the rule (-6.1, -15.6, -9.4%; band 4.02) | inside |
| cheap saturation, main to PR 82 | inside (-4.1, -5.3, -2.1%; band 4.24) | **outside: -5.6, -6.0, -5.1%** | inside (-0.45% in pair 3) | inside | inside |

What this says, in plain terms:

- PR 82 on the mixed HTTP/2 workload: instruction count falls by about 0.5% beyond PR 80, and PR 80 plus PR 82 together
  by about 2% against main. That is real but small. CPU time cannot confirm or deny it. Cycles fell more
  (median -10%) but one pair was inside the band and the cycle noise is large, so the cycle number is not a result.
- The HTTP/1.1 cheap workload shows a 5 to 6% instruction reduction from main to the candidate. This workload does not use
  TLS or HTTP/2 reads, so PR 82's read-ahead cannot be the cause; the syscall table shows identical call counts on both
  binaries. The reduction comes from PR 80 or other differences between `ca63a402` and `f1bbce72`. PR 80 alone was not measured on
  cheap (not requested), so the split is not known.
- For native cheap, CPU time and RSS fell in all three pairs beyond the noise floor of three pairs. Treat those two as
  probable, not established: the noise floor comes from three pairs and the saturation CPU difference (-2 to -5%) stays inside its band.
- Reproducing the plan's question ("is PR 82's gain real"): measured as instructions, PR 82 saves about 0.5% on the mixed
  HTTP/2 workload. No gain in CPU time, cycles or RSS is established.

## Syscall counts (instrumented runs, not timing evidence)

Probe: `m2-tools/count2.c`, an extended copy of `benches/mixed-https/results/2026-11-17-h2-read-ahead/count.c`
(the archived file is untouched). `nm -u` on `bt` shows it imports `recv recvfrom recvmsg readv read send sendto sendmsg write
writev kevent` (no `kevent64`), so these are interposed, each counted on its own, per call site inside the `bt` executable's `__TEXT`
as before. Window logic is unchanged: seconds 55 to 107 after process start for mixed (default); seconds 8 to 27 for cheap
(set with `BT_RX_FROM` and `BT_RX_TO`). New: every call is also counted over the whole process life (scope "all"), so calls per request
use the harness's audited request total. `memcpy`/`memmove` counting was kept (window only) and did not fail any audit. No `memcpy`
rows appeared in the output, only `memmove`; the reason was not investigated.
Windowed requests come from the client ticks at 55 and 107 s (8 and 27 s for cheap), so windowed per-request values are good to a
fraction of a percent; the "all" columns are exact. Bytes per call is the mean return value; for `kevent` it is events returned per call;
`short` is the share of calls returning less than asked. `write` and `read` are mixed with a few file and stdout calls (about 0.016 and 0.06 per request over the whole run, ~0 in the window).

Mixed HTTP/2 (453,687 / 453,674 / 453,700 requests; the whole-run column is the one to compare; window values agree):

| op | main calls/req | main bytes/call | PR 80 calls/req | PR 80 bytes/call | PR 82 calls/req | PR 82 bytes/call |
|---|---|---|---|---|---|---|
| recv | 4.795 | 6,736 | 4.566 | 7,073 | **1.274** | **25,347** |
| writev | 0.373 | 114 | 0.373 | 114 | 0.373 | 113 |
| kevent | 1.405 | 1 | 1.334 | 1 | 1.677 | 1 |
| send, sendto, sendmsg, readv, recvmsg, recvfrom | 0 | | 0 | | 0 | |
| read | 0.059 | 50 | 0.059 | 51 | 0.055 | 52 |
| write | 0.016 | 182 | 0.016 | 182 | 0.016 | 184 |
| EAGAIN on recv | 0 | | 0 | | 0 | |

Window size distribution of `recv` (counts in the window: <=1 KiB, <=4, <=8, <=16, <=32, >32 KiB):
main 64k / 611k / 14k / 109k / 182k / 0; PR 80 56k / 556k / 14k / 110k / 195k / 0; PR 82 23k / 18k / 4k / 24k / 106k / 86k.
Share of short reads in the window: main 17%, PR 80 17%, PR 82 89% (large reads return what is available, as intended).

PR 82 cuts `recv` calls per request by 73% against main (and against PR 80: 4.57 to 1.27) and reads about 25 KiB per call
instead of 7. `kevent` calls rise by 19% against main (1.40 to 1.68 per request): the saved reads are partly paid for by more
poll wakeups. `writev` is unchanged. Instrumented `instructions/request` for reference (the probe adds work, so only the ordering
is informative): main 439,176, PR 80 430,953, PR 82 429,551, the same order and the same relative gaps (-1.9%, -0.3%) as the paired
runs. The paired runs showed -0.5% for PR 82 over PR 80, the instrumented single runs -0.3%; neither contradicts the other.

Cheap native, HTTP/1.1 (300,000 requests each):

| op | main calls/req | main bytes/call | PR 82 calls/req | PR 82 bytes/call |
|---|---|---|---|---|
| recv | 1.997 | 187 | 1.997 | 187 |
| send | 1.000 | 68 | 1.000 | 68 |
| kevent | 0.239 (window 0.160) | 8 (12 in window) | 0.247 (0.168) | 8 (12) |
| EAGAIN on recv | 0.997 | | 0.997 | |
| read, write | 0.012, 0.003 | | 0.013, 0.003 | |

Both binaries make the same calls: two `recv` per request (one returns the response, one returns EAGAIN, the wasted `recv` of card H1), one `send`.
Instrumented instructions/request: main 126,233, PR 82 119,458 (-5.4%, in line with the paired runs).

## Reproduce

`W` is the worktrees folder. Run from `bt-benchmarks`. Scratch scripts used here are copied to `benches/typescript/m2-tools/`.
Check first with `m2-tools/preflight.sh` that no benchmark process runs and ports 18443, 18080, 18444 are free.

    MAIN=$W/bt-bench-main/target/release/bt; PR80=$W/bt-bench-pr80/target/release/bt; CAND=$W/bt-bench-cand/target-cli/release/bt
    MOCK=$W/bt-bench-cand/target/release/examples/mock_https; BENCH=$W/bt-bench-cand/target/release/examples/bench_target
    # PR 80 build: git worktree add --detach $W/bt-bench-pr80 f1bbce72
    #   cd $W/bt-bench-pr80 && BREAKTEST_CARGO_BUDGET=off cargo build --release --locked -p bt-cli
    mixed() { python3 benches/typescript/run.py --out OUT/NAME --baseline $1 --baseline-revision $2 --binary $3 --server $MOCK \
      --users 4000 --workers 4 --seconds 115 --ramp 26 --pairs 3 --cooldown 3; }
    mixed $CAND d5c7bdd6 $CAND       # noise floor (same path for both labels)
    mixed $MAIN ca63a402 $CAND       # main to PR 82
    mixed $PR80 f1bbce72 $CAND       # PR 80 to PR 82
    cheap() { python3 benches/typescript/cheap.py --out OUT/NAME --baseline $1 --baseline-revision $2 --binary $3 --server $BENCH \
      --pairs 3 --cases native saturation --startup-runs 2; }
    cheap $CAND d5c7bdd6 $CAND; cheap $MAIN ca63a402 $CAND
    python3 -I benches/typescript/m2_pairs.py OUT/NAME [native|saturation]

The harness accepted the same binary path for both labels, so no copy was needed. Folders:
`results/2026-12-04-m2-{noise-mixed,noise-cheap,main-vs-pr82-mixed,pr80-vs-pr82-mixed,main-vs-pr82-cheap}` and
`results/2026-12-04-m2-syscalls-{main,pr80,pr82}-mixed`, `...-{main,pr82}-cheap` (each with `rx/` holding the raw probe TSVs: two
files per folder, the earlier one from the warmup run, the later one measured). Each `m2-pairs*.json` has the per-pair values.

Syscall probe:

    clang -O2 -fno-builtin -dynamiclib m2-tools/count2.c -o count2.dylib
    # wrapper (m2-tools/wrap-pr82-mixed.sh is an example): export BT_RX_DIR=<existing dir> BT_RX_FROM=55 BT_RX_TO=107
    #   exec env DYLD_INSERT_LIBRARIES=<abs>/count2.dylib <real bt> "$@"
    python3 benches/typescript/run.py --out OUT/NAME --binary WRAPPER --server $MOCK --users 4000 --workers 4 --seconds 115 --ramp 26 --pairs 1 --cooldown 3
    python3 benches/typescript/cheap.py --out OUT/NAME --binary WRAPPER --server $BENCH --pairs 1 --cases native --startup-runs 0   # window 8..27
    python3 -I m2-tools/sc.py     # aggregates the TSVs; paths inside are the ones used here

The wrapper `exec`s the client, so the process the harness samples is the client itself. The harness records the wrapper's checksum
as `binarySha256` for these runs, not the client's.

## What was running on the host

Throughout all runs: the owner's Studio dev session (`target/debug/bt-studio`, idle), two `bt check-server` processes, a `page-stats`
`bt-studio`, and a `page-stats` `bt validate` (all debug builds, about 0% CPU at each preflight), plus LM Studio and Cursor.
No `bt`, `mock_https`, `bench_target` or Gatling run was present at any preflight, and all three ports were free. No builds ran during
measurement. The PR 80 build and the cross-checks ran before the first measured run.

## Limits of the evidence

- Three pairs per comparison and one noise-floor sample of three pairs: sd and max abs are rough. The verdict rule is
  deliberately simple and strict on the sign; it is not a significance test.
- Instructions are an effort measure, not time. A 0.5% or 2% instruction drop does not imply the same time gain; time and cycles
  could not confirm it. Cycles per request depend on which core type runs the work and are noisy (up to 4% same-binary).
- Counters include kernel work. They do not separate user and kernel instructions.
- The main to PR 82 comparison bundles PR 80 and PR 82; cheap results cannot attribute the 5% instruction drop to either. No PR 80 against
  main run was made.
- `proc_pid_rusage` readings may differ from `time -l` by up to about 1% (checked on one short workload).
- The binaries were built in different target directories; builds are not bit-identical across directories (see HARNESS.md), but the same
  commit gives the same code. PR 82 (`bt-bench-cand/target-cli`) was built alone, as were main and PR 80.
- Syscall runs are single runs with the interposer loaded; they show counts, not cost. The probe sees calls from the `bt` executable only,
  not calls made inside other loaded images. The interposer raised instructions per request by roughly 3% (mixed) and 5% (cheap) compared with the uninstrumented runs.
- RSS: average RSS is a mean of 0.5 s `ps` samples after the ramp. Same-binary differences reach 8 to 12%, so RSS differences below that are not resolved.
