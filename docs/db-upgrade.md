# BreakTest DB 0.5.2 upgrade checks

## 0.5.2 performance results

The baseline is published 0.5.1. Both versions use canonical v2 columns,
automatic writer lanes, the 128 KiB loader threshold and `bt-ingest` 0.2.0.
These are alternating-order medians on an Apple M4 Pro. All measured trials
passed their data checks. Tagged and untagged results also passed archive
checks in both directions with 0.5.0 and 0.5.1.

| Embedded writer, 24 pairs | 0.5.1 | 0.5.2 |
| --- | ---: | ---: |
| Million rows/s | 44.58 | 44.98 |
| Live chart p95, ms | 0.576 | 0.582 |
| Seal, ms | 73.03 | 73.01 |
| Write plus seal, ms | 162.81 | 163.02 |
| Sealed chart, ms | 0.977 | 0.982 |
| Bundle, MB | 17.64 | 17.64 |

Throughput was higher in 12 of 24 pairs. Combined write and seal time
changed by 0.13%, calculated by adding both times within each trial.

| CLI, ms | 500k, 0.5.1 | 500k, 0.5.2 | 2M, 0.5.1 | 2M, 0.5.2 |
| --- | ---: | ---: | ---: | ---: |
| Run through seal | 302.30 | 312.33 | 811.35 | 809.32 |
| Statistics | 9.22 | 9.92 | 9.41 | 9.76 |
| Dashboard rebuild | 15.48 | 15.88 | 31.40 | 32.10 |
| Export | 14.90 | 15.24 | 18.38 | 18.52 |
| Import | 71.80 | 72.50 | 70.19 | 71.21 |

Each size used 12 pairs. The 500k run took 3.3% longer initially.
In a further 24 pairs it took 305.58 vs 304.38 ms (−0.4%). Dashboard
rebuilds remained slightly slower (15.64 vs 16.00 ms). CLI operations
run in separate processes, so histogram reuse across calls is unavailable.

### Historical queries on 14.4 million rows

Each process loads the bounds of the same sealed 0.5.1 fixture. It reads
a one-hour histogram, repeats it on the same handle, then moves both edges
forward 30 seconds. The driver compares all three serialized histogram
digests across versions and checks 7.2 million requests per window.
The remaining 24 queries each run once to warm up and once for timing.
These timings cover embedded DB calls and exclude Studio rendering.

With BreakTest's release settings (thin LTO, one codegen unit), the medians
over 24 pairs show a large gain for repeated and overlapping histograms.
The first request changed by less than 1%. All six raw windows were faster.

| Embedded query, ms | 0.5.1 | 0.5.2 | Change |
| --- | ---: | ---: | ---: |
| First histogram, 1 h | 28.500 | 28.681 | +0.6% |
| Exact repeat, 1 h | 29.436 | 0.105 | −99.6% |
| Shift by 30 s, 1 h | 18.051 | 1.836 | −89.8% |
| Repeat, 2 h | 44.906 | 0.117 | −99.7% |
| Scatter, 2 h | 14.305 | 14.271 | −0.2% |
| One-second chart, 10 min | 1.654 | 1.692 | +2.3% |
| One-second chart, 2 h | 20.980 | 20.829 | −0.7% |
| Raw, 10 min | 8.861 | 5.932 | −33.1% |
| Raw, 2 h | 128.969 | 106.756 | −17.2% |

Raw scan results depend on compiler settings. With Cargo's default release
profile, the ten-minute scan was slower in two runs (+11.6% over 12 pairs
and +16.0% over 30 pairs). The two-hour scan changed by +4.0% and −0.9%.
Remove the three profile overrides below to reproduce that comparison.
Histogram repeat and pan gains held in both profiles. Studio uses raw
timings for subsecond buckets or when including failed requests.

## 0.5.1 performance results

The comparison uses published DB 0.5.0 and 0.5.1 with the same `bt-ingest`
0.2.0 codec. New 0.5.1 runs use canonical v2 columns. The benchmark also
measures 0.5.0 with its optional v2 layout to separate the storage change
from other changes in the patch.

These are medians on an Apple M4 Pro with Rust 1.98.1 and the release profile
with thin LTO. Both binaries ran on the same host in alternating order after
compilation finished. All measured trials passed their data checks.

| Embedded writer, 24 rounds | 0.5.0 default | 0.5.1 default | Change | 0.5.0 with v2 |
| --- | ---: | ---: | ---: | ---: |
| Million rows/s | 43.17 | 43.50 | +0.8% | 42.54 |
| Live chart p95, ms | 0.317 | 0.428 | +35.0% | 0.544 |
| Seal, ms | 77.80 | 88.27 | +13.5% | 87.84 |
| Write plus seal, ms | 170.34 | 177.27 | +4.1% | 181.21 |
| Sealed chart, ms | 0.935 | 0.915 | −2.2% | 0.933 |
| Bundle, MB | 16.38 | 17.64 | +7.7% | 17.64 |

Sealing was slower in 20 of 24 pairs and bundles were larger in all 24.
Using v2 on 0.5.0 brought sealing time and size within 0.5% of 0.5.1.
This points to the change in column layout as the main trade-off. The
deprecated setting cannot restore the compact writer on 0.5.1. Automatic
lanes reached 43.50M rows/s versus 19.76M, 21.28M and 43.95M with one, two
and four lanes respectively. Keep the automatic setting.

| CLI, 12 pairs per size | 500k, 0.5.0 | 500k, 0.5.1 | 2M, 0.5.0 | 2M, 0.5.1 |
| --- | ---: | ---: | ---: | ---: |
| Run through seal, ms | 268.24 | 283.03 | 695.62 | 693.85 |
| Statistics, ms | 8.97 | 9.35 | 9.29 | 9.30 |
| Dashboard rebuild, ms | 15.35 | 15.57 | 31.06 | 31.66 |
| Export, ms | 14.70 | 15.47 | 18.57 | 19.23 |
| Import, ms | 70.63 | 69.98 | 76.25 | 73.59 |
| Bundle, kB | 100.42 | 100.77 | 374.06 | 376.45 |
| Archive, kB | 87.07 | 86.98 | 310.40 | 311.25 |

### Repeat checks

A separate 32-pair writer run with `--defaults-only --rounds 32` measured
43.65 vs 44.94 million rows/s (+2.9%). Sealing took 69.18 vs 75.04 ms
(+8.5%) and bundles grew 7.7%. Across both tests, 0.5.1 sealed more slowly
in 49 of 56 pairs and wrote larger bundles in all 56. Adding each trial's
writer and seal times before taking the median gave a 2.0% slowdown on
repeat (161.59 vs 164.87 ms). Live chart p95 rose from 0.426 to 0.455 ms
on repeat, but only 17 of 32 pairs were slower. The magnitude is uncertain.

At 500,000 samples a further 16 CLI pairs gave 272.33 vs 272.95 ms (+0.2%).
The initial 5.5% slowdown did not repeat. Statistics, dashboard and export
remained slightly slower by 0.47, 0.48 and 0.74 ms respectively. The size
penalty in the writer test applies to varied HTTP records. The CLI's regular
custom samples produced nearly identical archive sizes.

## Historical reads and the loader threshold

**Keep the 128 KiB threshold for historical charts.** The two-hour chart
used five batches of compressed ranges. Lowering the threshold increased the
background loaders for these batches from 1–2 to 5–8. Chart time fell in
all 30 paired comparisons with the 0.5.1 control. For the ten-minute chart
the same change took a single scan from zero to three background loaders.

Median embedded query time in milliseconds, across 18 rounds and a 12-round
repeat on an Apple M4 Pro. The control changed only `BYTES_PER_LOADER` in
0.5.1 to the 0.5.0 value. Negative percentages mean less time.

| Query and window | 0.5.0, 512 KiB | 0.5.1, 512 KiB control | 0.5.1, 128 KiB | vs 0.5.0 | vs control |
| --- | ---: | ---: | ---: | ---: | ---: |
| One-second chart, 2 h | 31.069 | 30.863 | 22.044 | −29.0% | −28.6% |
| One-second chart, 10 min | 4.206 | 4.250 | 1.913 | −54.5% | −55.0% |
| One-second chart, 4 min | 1.620 | 1.612 | 1.450 | −10.5% | −10.1% |
| One-series scatter, 2 min | 0.710 | 0.710 | 0.296 | −58.3% | −58.3% |
| Statistics, 30 s | 1.309 | 1.319 | 0.755 | −42.3% | −42.8% |
| Statistics, 2 h | 54.955 | 54.975 | 55.300 | +0.6% | +0.6% |
| One-series scatter, 2 h | 20.670 | 20.455 | 20.813 | +0.7% | +1.7% |
| Raw timings, 2 h | 167.544 | 160.190 | 168.251 | +0.4% | +5.0% |
| Raw timings, 10 min | 10.982 | 9.552 | 10.936 | −0.4% | +14.5% |
| Raw timings, 2 min | 4.425 | 4.728 | 2.472 | −44.1% | −47.7% |

The full statistics and scatter scans took a separate parallel block path
that bypassed this threshold. Raw scans of ten minutes and two hours reached
the eight-loader cap in all three builds. Their slower times relative to the
control deserve caution, especially the ten-minute scan. They used identical
loader counts and were within 1% of 0.5.0. No consistent full-scan benefit
emerged. The most useful predictor is the compressed data per scan, which
depends on block layout, series selection and chart batching.

### Reproduce historical queries

Use an unused output directory for the fixture. The example creates a sealed
v2 bundle with 14.4 million requests over two simulated hours at 2,000
requests/s, 32 samplers and 1% errors. The same files are opened read-only by
all readers. Worker scheduling can change block boundaries between fixtures.

```sh
cargo run --locked -p bt-results --example bench_db -- "$PWD/target/history-store"
CARGO_PROFILE_RELEASE_LTO=thin CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
  CARGO_PROFILE_RELEASE_STRIP=symbols \
  python3 tools/bench_history.py target/history-store --rounds 24
python3 tools/bench_history.py target/history-store --loader-control --rounds 18 --output target/loaders.json
python3 tools/bench_history.py target/history-store --loader-control --skip-build --rounds 12 \
  --output target/history-repeat.json
```

The Python driver builds isolated Cargo release projects under
`target/history-readers` with server features disabled. The default compares 0.5.1 and 0.5.2.
With `--loader-control`, all three builds from the older experiment use the
same optional tracing code. A separate diagnostic pass records range counts,
compressed bytes and acquired loaders. An empty trace means the query bypassed
the loader selector. The timed passes use all six reader orders, opening each
reader in a fresh process and warming each query before timing it. Results
include counts, errors and response-time sums checked across all three builds.
The 24 combinations cover 30, 60, 120, 240, 600 and 7,200 seconds centered on
the same midpoint. Measurements exclude startup, cold disk access and UI
rendering. The chart case calls `visit_request_seconds` directly. Studio can
use a different query for wider buckets.

## Reproduce

Run from the repository root on macOS or Linux. Use separate build directories
to keep Cargo from reusing workspace crates across checkouts. Both builds use the
workspace release profile with thin LTO.

```sh
baseline=$(mktemp -d)
git archive HEAD | tar -xf - -C "$baseline"
(
  cd "$baseline"
  sed -i.bak '/^breaktest-db =/s/=0.5.2/=0.5.1/' Cargo.toml
  sed -i.bak '/^pub const VERSION:/s/0.5.2/0.5.1/' crates/bt-local-db/src/lib.rs
  cargo update -p breaktest-db --precise 0.5.1
)
cargo build --locked --release --manifest-path "$baseline/Cargo.toml" \
  --target-dir "$baseline/target" -p bt-cli --bin bt
previous="$baseline/target/release/bt"
cargo build --locked --release -p bt-cli --bin bt
candidate=target/release/bt
cargo test --locked -p bt-local-db -p bt-results -p bt-writer-db
cargo test --locked -p bt-cli --test process
python3 tools/check_result_compatibility.py "$candidate" --previous "$previous" \
  --server --server-path-file target/db-server
BREAKTEST_DB_BIN="$(cat target/db-server)" cargo test --locked -p bt-engine \
  --test breaktest_db --test metric_tags -- --test-threads=1
python3 tools/bench_results.py "$previous" "$candidate" --pairs 12 \
  --output target/db-benchmark.json
```

Use `--rows 2000000` for the larger CLI workload.

The compatibility check reads v2 archives in both directions between
0.5.1 and 0.5.2. Use a 0.5.0 baseline to exercise compact v4 archives.
The check verifies that the sealed files are unchanged,
then checks that tagged results retain their device breakdown after import
and dashboard reconstruction. See [rolling upgrades](REPORTS.md#rolling-upgrades).
The server check uses the locked DB source and fetches matching fixtures if
the published crate omits them.

## End-to-end CLI benchmark

Each CLI gets a fresh temporary project and store per trial. One virtual user
emits 500,000 custom samples across ten series with 1% errors. The test checks
counts, failures, mean and p95 for each series in both statistics and the
rebuilt dashboard. It also checks the catalog and statistics after archive
import. Any mismatch fails the run. Use `--rows` in multiples of 20,000 to
preserve the exact per-series p95 of 95 ms.

One warmup per binary is discarded. Measured pairs alternate execution order.
Times include process startup. Run time includes script execution, writing and
sealing. The dashboard check removes the Studio cache but leaves the OS file
cache warm. Size measurements cover the DB data directory and the exported
ZIP separately. The JSON file retains each observation and the bundle format.
Use `--max-regression-pct N` to fail when any median time or size increases by
more than N percent. Choose a tolerance based on repeated runs on the same host.

This local workload excludes network transport, concurrent producers, live chart
polling and tagged ingestion. The separate server tests check delivery correctness.

## Embedded writer with concurrent reads

Use the same example source in each checkout. Run this after the commands above
and let both builds finish before measuring.

```sh
cargo build --locked --release --manifest-path "$baseline/Cargo.toml" \
  --target-dir "$baseline/target" -p bt-results --example bench_db
cargo build --locked --release -p bt-results --example bench_db
python3 tools/bench_db_writer.py "$baseline/target/release/examples/bench_db" \
  target/release/examples/bench_db --rounds 24 --defaults-only --output target/db-writer.json
```

Four worker threads generate four million synthetic HTTP request records with
32 sampler names, varying sizes and timings, and 1% failures. Each worker sends
chunks of 8,192 rows through the production writer. The run covers 100 simulated
seconds at 40,000 requests per second, sent as fast as possible. Throughput
includes row generation, the queue, typed ingestion and writer finish. It
excludes DB provisioning and final sealing. A separate thread queries the first
two seconds of aggregates, sleeping 1 ms between requests. Live p95 uses
nonempty responses. After sealing, the benchmark checks the counts and failures
in every second of the full chart. It measures the sealed inventory in bytes.

Each case uses a fresh temporary store. One warmup per case is discarded and
rounds alternate forward and reverse order. Omit `--defaults-only` for lane controls.
For a 0.5.0 baseline, pass `--previous-compact` to also test it with compact
columns disabled. Fixed lane cases use the candidate defaults and
vary only the writer lane limit. Output includes flush counts by active lane
count. This exercises the embedded typed path. Network compression, JavaScript,
error bodies and tagged traffic are outside this measurement.

## Applying the DB tuning guide

- The [run profile](../crates/bt-writer-db/src/run-profile.json) matches the
  [0.5.0 native run recommendations](https://github.com/Breaking-IT/breaktest-db/blob/v0.5.0/docs/performance-settings.md#native-breaktest-runs).
  It uses 10-second blocks and checkpoints, 512 MiB buffer and exposure
  thresholds and 2 seconds of grace. Keep the existing checkpoint policy.
  Acknowledgement can precede durability. See [producer replay](metric-tags.md#recovering-from-a-database-restart).
- Local runs hand typed batches to the DB directly. Remote writers negotiate
  native binary batches and use v2 for tagged data. Keep high-cardinality
  IDs in metadata so they do not split series.
- Studio already uses the embedded timing visitors and aggregate chart queries.
  The tag breakdown is cached with the dashboard. Leave tag rollups off by
  default. They cost storage and ingestion time, and only accelerate queries
  with covered keys and aligned windows. See [tag performance controls](https://github.com/Breaking-IT/breaktest-db/blob/v0.5.0/docs/run-tags.md#performance-controls).
- The [DB release measurements](https://github.com/Breaking-IT/breaktest-db/blob/v0.5.0/docs/release-notes/0.5.0.md)
  separate HTTP ingestion from generic continuous datasets. The latter's grouped
  rollups, buffered writes and WAL settings do not govern native BreakTest runs.

## Historical comparison of 0.4.0 and 0.5.0

This earlier comparison starts at `b8674c35`, the parent of PR #192 that uses
published DB 0.4.0. It includes the writer and metric tag changes from that PR.

Apple M4 Pro, macOS 27.3, Rust 1.98.1, release profile with thin LTO.
All measured runs passed their data checks. The embedded writer results below
are medians over 12 rounds. Live latency is the median of each trial's p95.

| DB and writer settings | Million rows/s | Live p95, ms | Seal, ms | Sealed chart, ms | Bundle, MB |
| --- | ---: | ---: | ---: | ---: | ---: |
| 0.4.0 auto | 39.72 | 1.097 | 77.40 | 0.912 | 17.64 |
| 0.5.0 auto | 44.11 | 0.274 | 69.41 | 0.905 | 16.39 |
| 0.5.0 auto, legacy columns | 43.68 | 0.317 | 72.88 | 0.895 | 17.63 |
| 0.5.0 one lane | 19.48 | 0.145 | 67.35 | 0.903 | 16.34 |
| 0.5.0 two lanes | 21.14 | 0.139 | 66.18 | 0.927 | 16.39 |
| 0.5.0 four lanes | 44.51 | 0.357 | 68.14 | 0.929 | 16.39 |

With 0.5.0 automatic lanes and compact columns the writer
processed 11.0% more rows per second, live query p95 fell 75.0%, sealing took
10.3% less time and the bundle shrank 7.1%. Throughput and live latency improved
in all 12 pairs. Both default writers used four payload lanes on 12 of 17 flushes
per run. Forcing four lanes gained less than 1% in median throughput over auto.
The legacy column control retained most of the speedup but lost the size saving.

These rates describe short bursts of generated records in memory. They do not
predict sustained HTTP request capacity. The live query repeatedly reads a fixed
two-second range. Moving windows and slower producers can give different results.

The end-to-end CLI measures a different workload. Medians over ten pairs show
small changes in either direction. A single JavaScript producer generating
regular custom samples leaves less room for parallel ingestion gains.

| CLI metric | 500k, 0.4.0 | 500k, 0.5.0 | 2M, 0.4.0 | 2M, 0.5.0 |
| --- | ---: | ---: | ---: | ---: |
| Run through seal, ms | 290.35 | 295.51 | 762.59 | 757.07 |
| Statistics, ms | 8.50 | 8.78 | 7.79 | 7.94 |
| Dashboard rebuild, ms | 14.49 | 14.83 | 28.47 | 29.07 |
| Export, ms | 14.44 | 14.10 | 17.11 | 16.89 |
| Import, ms | 67.38 | 69.75 | 69.19 | 69.53 |
| Bundle, kB | 100.37 | 100.48 | 373.92 | 374.02 |
| Archive, kB | 86.62 | 87.19 | 310.06 | 309.74 |
