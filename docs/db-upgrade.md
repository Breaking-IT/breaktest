# BreakTest DB 0.6.0 upgrade checks

## 0.6.0 performance results

The embedded writer sustained similar throughput on both versions. Each
release build used Rust 1.98.1, thin LTO, one codegen unit, automatic lanes
and `bt-ingest` 0.2.0. Both produced v2 bundles. The figures below are
medians from 48 alternating pairs after warmup, with four concurrent workers
and a live chart reader. Throughput was higher on 0.6.0 in 24 of 48 pairs.

| Embedded writer | 0.5.3 | 0.6.0 | Change |
| --- | ---: | ---: | ---: |
| Million request rows/s | 44.36 | 44.82 | +1.0% |
| Write and seal 4M rows, ms | 173.39 | 172.53 | −0.5% |
| Seal, ms | 82.21 | 82.79 | +0.7% |
| Live chart p95, ms | 0.427 | 0.399 | −6.7% |
| Sealed chart, ms | 0.936 | 0.931 | −0.6% |
| Bundle, MB | 17.64 | 17.64 | <0.1% |

Raw historical scans took roughly half the time. Each writer generated a
separate 14.4M-row fixture. Both readers ran all 27 query cases on each
fixture for 24 alternating pairs. All result checks matched within each
fixture. The 0.6.0 reader was faster in every pair at all six raw window
lengths from 30 seconds to two hours. Times are medians in milliseconds.

| Fixture writer | Query | 0.5.3 reader | 0.6.0 reader | Change |
| --- | --- | ---: | ---: | ---: |
| 0.5.3 | Raw, 10 min | 7.113 | 3.758 | −47.2% |
| 0.6.0 | Raw, 10 min | 8.144 | 3.761 | −53.8% |
| 0.5.3 | Raw, 2 h | 160.686 | 79.966 | −50.2% |
| 0.6.0 | Raw, 2 h | 163.984 | 80.178 | −51.1% |
| 0.5.3 | Aggregate chart, 10 min | 1.442 | 1.491 | +3.4% |
| 0.6.0 | Aggregate chart, 10 min | 1.448 | 1.483 | +2.4% |
| 0.5.3 | Aggregate chart, 2 h | 18.072 | 18.251 | +1.0% |
| 0.6.0 | Aggregate chart, 2 h | 18.354 | 18.055 | −1.6% |

The largest relative slowdown was the 120-second statistics query on the
older fixture (+11.5%, about 11 microseconds). It increased 3.4% on the
newer fixture. No slower query reached p < 0.05 in a two-sided paired sign
test on either fixture. These local measurements cover embedded calls and
exclude network transport, Studio rendering and cold disk reads.

## Sealed gauge overviews in Studio

The macOS Studio monitoring panel opened faster in all 20 measured pairs.
The rendered SVG series paths, chart titles and SVG text matched exactly.
The same native binary and Svelte panel ran with the overview request
enabled or omitted. Each test opened 12 charts for a two-hour sealed run
with 86,400 Prometheus readings, collector connection events, polling
jitter, exact bucket boundaries and occasional spikes.

| Bucket | Raw → overview rows | Panel load, ms | Studio peak RSS, MiB | WebContent sampled peak RSS, MiB |
| --- | ---: | ---: | ---: | ---: |
| 30 s | 86,400 → 2,880 | 176.5 → 105.5 (−40.2%) | 171.9 → 139.0 | 121.4 → 77.0 |
| 5 s | 86,400 → 17,280 | 179.5 → 127.0 (−29.2%) | 173.0 → 153.1 | 130.4 → 107.7 |

These are medians of ten alternating pairs at each width after one warmup
pair. A local benchmark page mounted `Monitoring.svelte` in a fresh
Studio Tauri window for each trial, using the production frontend build
and real `monitoring_read` IPC. The native dev build used opt-level 3 for
the DB, bt-results and serde_json, and 2 for bt-studio. Timing started at
mount and ended one animation frame after all 12 SVG paths had data.
It excludes application startup. Studio RSS came from wait4. WebContent
RSS was sampled with ps at roughly 25 ms intervals through the final
render and can miss brief peaks. These process measurements include
runtime overhead. They exclude the GPU process and do not measure memory
while recording. Other builds were active on this host.

### Reader and chart data checks

The [Rust example](../crates/bt-results/examples/bench_overview.rs) and
[Node driver](../tools/bench_overview.mjs) exercise the production reader,
`series`, `charts` and `plotSeries`. This separate comparison measures
selection, JSON encoding, parsing and plot preparation without IPC or
rendering. Each row is the median of five alternating pairs on fresh
processes after warmup. Studio displays a page at a time, while this
driver prepares every selected line.

| Streams, duration, bucket | Raw → overview, ms | Backend MiB | Node MiB | Payload reduction |
| --- | ---: | ---: | ---: | ---: |
| 4, 323 s, 30 s | 4.69 → 4.31 | 8.05 → 7.66 | 88.78 → 88.33 | 82.3% |
| 16, 2 h, 30 s | 157.77 → 32.42 | 36.27 → 13.06 | 146.09 → 91.06 | 91.7% |
| 16, 2 h, 5 s | 181.28 → 57.81 | 37.14 → 26.41 | 146.53 → 108.47 | 58.0% |
| 64, 2 h, 30 s | 517.58 → 112.58 | 96.78 → 20.30 | 251.36 → 101.05 | 91.8% |
| 64, 2 h, 5 s | 468.21 → 224.37 | 94.67 → 51.20 | 255.47 → 155.41 | 58.5% |

All 25 measured pairs matched the reference plot digest. Separate checks
recomputed bucket counts and extrema from raw readings. Small selections,
full resolution, missing samples, nulls, counters and outages returned the
original raw snapshot. At 1,292 input rows, backend time alone increased
from 2.23 to 2.75 ms. The main gain comes from sending fewer points to the
client. The reader caps simultaneous groups at 8,192 because one large
query increased backend memory in the initial 5-second prototype.

Use Node 22.18+ and a fresh output directory to reproduce the data checks.

```sh
cargo build --locked --release -p bt-results --example bench_overview
node tools/bench_overview.mjs target/overview 5
```

## Recurring series in Studio charts

Both builds use DB 0.6.0. The comparison changes only the raw chart
accumulator in `bt-results`. It keeps one active bucket per cached label,
checks both sampler and transaction on every hit, and falls back to the
ordered map after four unsuccessful probes. The cache holds up to 256 entries and at most
256 bytes of label text per entry. A new label, different bucket or miss
costs one credit. A repeat in the same bucket restores one, up to 256.
When credits run out the cache drains into the maps and stays off for
the rest of that query. Aggregate charts and deep zoom bypass the cache.

The table shows median chart time and peak resident memory on macOS.
Each case used 12 alternating pairs after warmup, with a separate process
per measurement. Both binaries produced identical serialized chart digests
in every pair. Time covers chart construction. Peak RSS includes opening
the store, constructing the chart and serializing it for the digest.
The 32-series fixture has 14.4M requests. The other fixtures each have
240,000 requests over two minutes. Inclusive cases include failed timings.

| Series | Window and bucket | Before, ms | Cached, ms | Time change | Before, MiB | Cached, MiB |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 32 | 10 min at 250 ms | 143.87 | 115.66 | −19.6% | 184.27 | 184.86 |
| 32 | 2 h at 5 s, inclusive | 732.79 | 347.85 | −52.5% | 146.66 | 146.45 |
| 256 | 2 min at 250 ms | 139.01 | 136.45 | −1.8% | 269.31 | 268.45 |
| 4,096 | 2 min at 250 ms, inclusive | 290.98 | 298.38 | +2.5% | 525.62 | 524.49 |
| 4,096 | 2 min at 5 s, inclusive | 156.74 | 156.53 | −0.1% | 231.68 | 231.28 |
| 32 | 5 s at 10 ms, deep zoom | 25.53 | 25.40 | −0.5% | 39.63 | 39.05 |
| 32 | 2 h at 5 s, aggregate | 67.05 | 66.20 | −1.3% | 153.33 | 152.87 |

The sparse 4,096-series case was slower in the first 12 pairs. Another
36 pairs gave 279.00 vs 276.18 ms. Across all 48 pairs the median was
280.59 vs 278.32 ms (−0.8%), with peak RSS of 524.89 vs 523.66 MiB.
The cached build was faster in 28 of 48 pairs. The initial slowdown did
not persist. The cache bounds its own storage. The chart output itself
still grows with the number of populated series and buckets.

### Reproduce the cache comparison

Build the same examples in both checkouts. For the baseline use the
uncached `dashboard.rs` with DB 0.6.0. Set `previous` to that build's
`bench_chart` executable. Use fresh fixture paths.

```sh
cargo build --release --locked -p bt-results --example bench_db --example bench_chart
examples=target/release/examples
"$examples/bench_db" "$PWD/target/history-060"
"$examples/bench_db" "$PWD/target/medium" 256 120
"$examples/bench_db" "$PWD/target/high" 4096 120
cp -R target/history-060 target/history-inclusive
for fixture in history-inclusive high; do
  echo '{"includeFailedTimings":true}' > "target/$fixture/bench/run.json"
done
python3 tools/bench_chart.py "$previous" "$examples/bench_chart" target/history-060 600 0.25
python3 tools/bench_chart.py "$previous" "$examples/bench_chart" target/history-inclusive 7200 5
python3 tools/bench_chart.py "$previous" "$examples/bench_chart" target/medium 120 0.25
python3 tools/bench_chart.py "$previous" "$examples/bench_chart" target/high 120 0.25
python3 tools/bench_chart.py "$previous" "$examples/bench_chart" target/high 120 5
```

## Query changes on 0.5.3

The following tests keep DB 0.5.3 fixed and compare two versions of the
BreakTest reader on the same M4 Pro. The version comparison further below
measures the DB independently.

| BreakTest operation | Before | After | Time saved |
| --- | ---: | ---: | ---: |
| Server metrics, 60 s of 2 h | 32.94 ms | 3.10 ms | 90.6% |
| Request chart, 10 min at 250 ms | 154.55 ms | 127.34 ms | 17.6% |
| Include failed timings, 2 h at 5 s | 1117.16 ms | 747.03 ms | 33.1% |

- **Monitoring windows.** `monitoring::servers` passes the time range to the
  sealed dataset query, with a lookback of 1.6 times the longest polling
  interval. This keeps the preceding reading for rate calculations. The
  final inclusive check, outage detection, and restart handling stay in
  BreakTest. The CLI uses this for windowed server metrics. Full snapshots
  and live monitoring still use the full range. Medians over 10 reads of
  16 synthetic Prometheus streams at 1 Hz with one warmup per build.
- **Request charts.** The typed raw visitor now reuses lookup strings
  when accumulating a series in a bucket. This keeps minima, maxima and
  byte totals. A reduced request query omits the extrema. Chart timings
  cover `bt_results::chart_window` through JSON value construction, excluding
  transport and rendering. With a 14.4M-row 0.5.3 fixture, the 250 ms chart
  improved in 12 of 12 pairs. With `includeFailedTimings` enabled, the 5 s
  chart improved in 5 of 5 pairs. All six serialized chart digests matched
  in every pair. Ordinary wide aggregate charts and five-second deep zoom
  showed little change. This does not speed up the DB scan itself.

### Monitoring overview experiment

0.5.3 supports `max_points` and `panels` on dataset aggregates. These options
apply to monitoring datasets. Native request charts use the run API.
For 115,200 gauge samples, grouping by stream with `max_points: 240`
returned 3,840 rows at 30-second intervals. Two queries for count/average
and minimum/maximum took 23.54 ms combined. Fusing them with `panels` took
13.37 ms (43% less). A single aggregate for all four measures took 13.20 ms.
The benchmark verifies every bucket against the synthetic input.

Use one grouped aggregate for a future gauge overview. Use panels when
several views share a table, filters and grouping. Studio already fetches
selected streams together, so the two-query comparison is experimental.
The current view needs exact times for gaps, counter resets and aligned
sum/count pairs. Averaging buckets first would also change percentiles.
Keep raw samples for those operations, report limits and exact cursor data.

### Reproduce the application benchmarks

Use an unused monitoring directory on the first run. For chart comparisons,
reuse the same history directory created by the [history benchmark](#reproduce-historical-queries).
The chart example prints seconds, bucket width, elapsed milliseconds and
a SHA-256 digest. Compare builds with the same example source and alternate
their order, discarding the first pair. For the inclusive case use a copy
of the synthetic fixture with `{"includeFailedTimings":true}` in `bench/run.json`.

```sh
cargo build --locked --release -p bt-results --example bench_chart --example bench_monitoring
target/release/examples/bench_chart target/history-store
target/release/examples/bench_monitoring target/monitor-053
```

## 0.5.3 performance results

Writing and aggregate charts were essentially unchanged. Raw historical
scans regressed on the saved fixture, with smaller two-hour regressions
on two newly generated fixtures. Studio calls `visit_raw_timings` for
subsecond buckets or when including failed requests. The scan timings
below exclude UI rendering and Studio's own per-row work.

Both builds used BreakTest at `b31b0355`, Rust 1.98.1 on an Apple M4 Pro,
thin LTO and one codegen unit. Only the DB package changed in Cargo.lock.
Both used canonical v2 columns, automatic writer lanes, 128 KiB per loader
and `bt-ingest` 0.2.0. All measured trials passed their data checks.
Tagged and untagged archives passed in both directions. The 0.5.3 server
passed sealed-run checks.

| Workload, median | Pairs | 0.5.2 | 0.5.3 |
| --- | ---: | ---: | ---: |
| Burst, million request rows/s | 48 | 44.38 | 44.31 |
| Write and seal 4M rows, ms | 48 | 169.23 | 169.18 |
| Live chart p95, ms | 48 | 0.320 | 0.369 |
| Seal, ms | 48 | 77.71 | 77.73 |
| Sealed chart, ms | 48 | 1.135 | 1.110 |
| Bundle, MB | 48 | 17.64 | 17.64 |
| CLI run through seal, 500k, ms | 36 | 317.80 | 322.01 |
| CLI run through seal, 2M, ms | 12 | 839.93 | 844.41 |
| Dashboard rebuild, 2M, ms | 12 | 31.42 | 31.73 |

The burst rate excludes sealing and measures under 100 ms of local writing.
Sustained throughput remains untested. Live p95 was higher in only 25 of
48 pairs, so its increase is uncertain. The 500k export slowdown (+7.6%
in 12 pairs) fell to +0.3% in a further 24 pairs.

### Historical queries on 14.4 million rows

Both readers opened each fixture in alternating order. All 27 checks
matched per fixture. Medians in milliseconds on the saved 0.5.1 fixture
combine two runs of 24 pairs each.

| Query | 0.5.2 | 0.5.3 | Change |
| --- | ---: | ---: | ---: |
| First histogram, 1 h | 28.544 | 28.437 | −0.4% |
| Pan by 30 s, 1 h | 1.806 | 1.805 | −0.1% |
| Repeated histogram, 2 h | 0.115 | 0.115 | +0.1% |
| Scatter, 2 h | 14.091 | 14.144 | +0.4% |
| One-second chart, 2 h | 20.842 | 21.034 | +0.9% |
| Raw, 10 min | 6.234 | 7.804 | +25.2% |
| Raw, 2 h | 110.053 | 122.800 | +11.6% |

The two-hour raw scan was slower in 42 of 48 pairs. For a cross-check,
run each release's `bench_db` with a separate unused destination and repeat
the [historical comparison](#reproduce-historical-queries) on each directory.
These are 24 pairs per fresh fixture. Block boundaries can vary between
runs, so compare readers within each row. The writer version alone cannot
explain the differences between fixtures.

| Fixture writer | Raw window | 0.5.2 reader, ms | 0.5.3 reader, ms | Change |
| --- | --- | ---: | ---: | ---: |
| 0.5.2 | 10 min | 6.942 | 8.130 | +17.1% |
| 0.5.2 | 2 h | 159.514 | 165.833 | +4.0% |
| 0.5.3 | 10 min | 7.954 | 7.477 | −6.0% |
| 0.5.3 | 2 h | 156.892 | 159.703 | +1.8% |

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
`target/history-readers` with server features disabled. The default compares 0.5.3 and 0.6.0.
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
  sed -i.bak '/^breaktest-db =/s/=0.6.0/=0.5.3/' Cargo.toml
  sed -i.bak '/^pub const VERSION:/s/0.6.0/0.5.3/' crates/bt-local-db/src/lib.rs
  cargo update -p breaktest-db --precise 0.5.3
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
0.5.3 and 0.6.0. Use a 0.5.0 baseline to exercise compact v4 archives.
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
