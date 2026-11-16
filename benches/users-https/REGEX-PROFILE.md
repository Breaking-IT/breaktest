# Regex early stopping and follow-up CPU investigation

15 November 2026. Production change: regex extraction only. The baseline includes
the previously implemented UTF-8 fast path and zlib-rs backend. Decoder buffering,
worker defaults and native libraries were investigated without changing them.

## Implemented semantics

- First selection stops after one participating capture; nth stops after n.
- Both ordinary captures and JMeter-style templates use bounded iterators.
- Optional unmatched capture groups remain skipped when extracting a group;
  absent template groups remain empty. This preserves existing nth semantics.
- All/random and JMeter numbered-match variables retain the complete match set.
  JMeter counts, numbered values and removal of stale variables are unchanged.
- Both the linear regex engine and fancy-regex (look-around/backreferences) use
  the bounded paths. Missing nth matches still use the default/required behavior.
- Existing public all-match methods remain available and delegate to the new
  bounded methods with an unlimited bound.

Code: [bounded pattern methods](../../crates/bt-plan/src/pattern.rs),
[extractor selection](../../crates/bt-engine/src/exec/extract.rs).
**21 targeted tests passed**: seven pattern tests plus fourteen extraction/assertion
integration tests. New coverage includes optional captures, templates, zero-width
matches, first/nth/missing selections, fancy patterns, random templates and JMeter
numbered-variable cleanup. Build and Python syntax/diff checks passed.

## Regex A/B measurements

Three runs per binary, interleaved before/after, after/before, before/after. Same
2,500 VUs, thirty seconds including five-second ramp, 64 KiB decoded / 28,057 gzip
bytes, one HTTPS request per user per second, full scripting/assertion workload.
All six passed zero-error, exact request-count and 2,500-connection checks.

| Median | Before early stop | After early stop |
|---|---:|---:|
| Steady CPU | 48.78% | 46.96% |
| Average load CPU | 47.68% | 45.72% |
| CPU µs/request | 205.24 | 197.08 |
| Requests/s | 2330.70 | 2330.67 |

The median suggests 3.7% lower steady CPU and 4.0% lower CPU/request, but **the pairs
are mixed and the machine was noisy**. The first after run was slower. Do not treat
those percentages as a confidently isolated regex saving; reducing the unnecessary
scan is correct and bounded, while a precise whole-process gain needs quieter runs.

| Pair | Binary | Steady CPU | CPU µs/request |
|---|---|---:|---:|
| 1 | before | 57.34% | 212.92 |
| 1 | after | 57.40% | 219.68 |
| 2 | after | 46.96% | 197.08 |
| 2 | before | 48.78% | 205.24 |
| 3 | before | 46.53% | 195.75 |
| 3 | after | 45.62% | 196.70 |

## Current CPU profile

Apple Instruments Time Profiler, attached twelve seconds after launch for a
fifteen-second steady capture, with total run extended to forty seconds. The
instrumented run passed all workload checks. Only running samples are counted;
these shares are approximate symbol-based attribution, not latency or an A/B CPU
measurement. No build/probe ran concurrently with measured workloads.

| Category | Default 14 workers | One worker |
|---|---:|---:|
| gzip decoding | 67.9% | 77.2% |
| other HTTP/runtime/system | 16.7% | 9.2% |
| TLS/crypto | 9.0% | 8.3% |
| scripting/V8 | 3.6% | 2.1% |
| assertions | 1.1% | 1.5% |
| regex | 0.9% | 0.6% |
| UTF-8 validation | 0.7% | 1.1% |

Default profile: 6,506 running samples. One-worker profile: 6,466 running samples.
These independently instrumented sample totals must not be used to estimate the
worker-count saving; the uninstrumented comparisons below do that.

The largest leaf is `zlib_rs::inflate::inflate_fast_help` (42.0% self), followed by
match copying (8.1%) and history-window copying (4.6%). Socket/event-loop and timer
work are the other substantial costs. UTF-8 is down to 0.7%, regex to 0.9%, and V8
is only 3.6%. The old 61% decoder share versus today's 68% does **not** imply a
regression: removing other work changes the denominator, and the sessions differ.

## Worker count: real CPU saving, real latency tradeoff

Two rotating thirty-second runs per configuration, all using the newly optimized
binary and identical workload. All six passed exact counts, 2,500 connections and
zero errors. Default is the machine's available parallelism: fourteen workers.

| Workers | Steady CPU | CPU µs/request | Requests/s | Average RSS MiB | Request p95 ms |
|---|---:|---:|---:|---:|---:|
| 14 (default) | 47.38% | 196.95 | 2330.4 | 154.5 | 0.609 |
| 4 | 46.23% | 195.14 | 2329.8 | 133.3 | 0.739 |
| 1 | 38.78% | 168.88 | 2330.6 | 128.1 | 2.333 |

One worker lowers steady CPU by **18.2%**, but raises median per-run p95 from
**0.61 to 2.33 ms** and p99 from **1.24 to 5.22 ms**. These are client-observed request
times over the full run, not server-only service times or merged histogram percentiles.
Less concurrency can add scheduling delay and reduce headroom for higher rates or
longer scripts. Four workers mostly helps memory and gives little CPU improvement.
The smaller runtime/system share in the one-worker profile is consistent with
reduced scheduling overhead; it does not identify all causes of the saving.
**No worker default was changed.** Automatically using one worker would risk latency
fidelity in a load-testing tool. Any adaptive policy should be evaluated across
rates, response sizes and script costs, with generator-induced latency limits.

## Decoder probes: the most promising next implementation experiment

Same exact compressed response, three rounds of 10,000 decodes, output checked
against the complete expected body each time. The Rust probe uses the current
zlib-rs backend. Capacities and decoder wrappers are isolated below.

| Path | Output capacity | Median µs/body |
|---|---:|---:|
| flate2 Read wrapper | 0 | 99.497 |
| flate2 BufRead over borrowed slice | 0 | 98.810 |
| flate2 Read wrapper | 64 KiB | 93.958 |
| flate2 BufRead over borrowed slice | 64 KiB | 93.793 |
| macOS native zlib 1.2.12, direct inflate | 64 KiB + 1 | 61.337 |

Borrowing the input removes an unnecessary buffer but improves this fixture by
less than 1%. Preallocating the output improves the Rust probe by about 6%, at a
memory-allocation tradeoff. Neither is the large gain implied by a 68% decoder share.

The native zlib probe is **about 35% faster than preallocated zlib-rs** on this body.
It allocates and initializes a stream each iteration, validates gzip CRC through
inflate, checks full input consumption/output length, and compares every decoded
byte. However it uses a direct single-member `inflate` call with known output
capacity, versus flate2's multi-member streaming wrapper. It is not a drop-in
production change, a complete compatibility test, or a measured end-to-end saving.
Native and Rust rounds were run sequentially on an interactive machine, not an
isolated randomized benchmark. This is evidence for a candidate worth testing.

**Next priority:** test flate2's native zlib backend under the existing
`MultiGzDecoder` API, preserving concatenated members, x-gzip, corruption/truncation
errors, decoded-size limits, and raw/zlib deflate fallback. Repeat the established
compatibility tests and interleaved end-to-end benchmark. That tests the actual
backend opportunity without rebuilding gzip semantics around a benchmark fixture.
Assess cross-platform builds and backend feature unification before adopting it.
The sample share suggests room for a useful gain; no 35% whole-process speedup is
claimed here. The script engine and further regex tweaks are lower priorities.

## Interpreting the Gatling comparison

The last fresh interleaved table measured BreakTest at 51.3% versus Gatling at 58.1%
steady CPU. BreakTest was already lower there, but both are paying for real response
processing. Here 100% means one core, so ~50% is about half a core, not half the Mac.
Gatling's native inflater is a plausible efficiency advantage within that work;
this local native-zlib probe supports investigating it, not assigning Gatling's
exact cost without profiling Gatling. These newer standalone BreakTest figures
must not be compared directly to older Gatling figures to claim a new ranking.
The [last three-tool table](RESULTS.md) remains unchanged.

## Evidence and reproduction

- [Regex A/B summary](results/2026-11-15-regex-early-stop/summary.json), [raw runs](results/2026-11-15-regex-early-stop/runs.json), [patch](results/2026-11-15-regex-early-stop/change.patch), [tests](results/2026-11-15-regex-early-stop/tests.log), [binary hashes](results/2026-11-15-regex-early-stop/binaries.json).
- [Default profile analysis](profiles/regex-optimized/analysis.json), local Instruments trace (`profiles/regex-optimized/cpu.trace`; not versioned), [one-worker profile](profiles/one-worker/analysis.json).
- [Worker-count summary](profiles/worker-counts/summary.json), [latencies](profiles/worker-counts/latency.json), [all worker runs](profiles/worker-counts/runs.json).
- [Buffering probe source](decode-probe/examples/buffer_paths.rs), [raw timings](profiles/regex-optimized/buffer-paths.csv), [native probe source](decode-probe/native_zlib.c), [raw native timings](profiles/regex-optimized/native-zlib.csv).

```bash
python3 benches/users-https/compare_binaries.py --before /tmp/bt-regex-comparison/bt-before --after /tmp/bt-regex-comparison/bt-after --out /tmp/regex-compare-new
python3 benches/users-https/profile.py --out /tmp/regex-profile-new
python3 benches/users-https/profile.py --workers 1 --out /tmp/one-worker-profile-new
python3 benches/users-https/worker_probe.py --out /tmp/worker-probe-new
cargo run --offline --release --manifest-path benches/users-https/decode-probe/Cargo.toml --no-default-features --features zlib-rs --example buffer_paths -- PAYLOAD.gz
clang -O3 benches/users-https/decode-probe/native_zlib.c -lz -o /tmp/native-probe
/tmp/native-probe PAYLOAD.gz PAYLOAD.txt
```

Follow-up: [native zlib implemented and measured through MultiGzDecoder](NATIVE-ZLIB-RESULTS.md); [refreshed k6/Gatling table](RESULTS.md).
