# Performance reports

Open a saved result in Studio, choose **Export** and select **HTML report…**.
After saving, choose **Open report** to explore the charts in your browser.
The HTML file includes the viewer, font, charts and aggregate data. It works
offline in browsers with JavaScript and gzip `DecompressionStream` support.
The embedded viewer and aggregate data are compressed separately. Drag across a chart to zoom the timeline,
double-click to reset the zoom, or select a statistics row to focus its charts.
Hover over a chart or focus a control inside it and press **V** to expand it.
Press **V** again or **Esc** to close it.
Click a legend row to isolate a series, then click it again to restore all series.
Shift-click to toggle additional series.
In the **Errors by Type** legend, click a row to filter both error charts. Shift-click
to add or remove types. **Clear selection** restores the default charts.
The legend shows totals and percentage shares for all categorized errors across the full run.

Reports exported from Studio use the date format, time format and time zone chosen under
**Studio settings… → Display**. Reports from the CLI use the machine's time zone.

Every chart shows full-run averages and
maxima with units. Gauges and rates use interval duration to weight averages,
excluding missing readings. Timing averages use sample counts.
Crosshairs follow the same elapsed time and relative height on each plot. Only
the active plot shows a tooltip. Choose **Stack** on CPU, memory or network charts to
add visible lines within each run. Hover for the combined value at that time.
The Total row shows the time-weighted average and the highest simultaneous sum
of the visible readings. Browser memory uses the platform's recorded measure.
Summed process memory can include shared pages more than once.
The combined CPU chart shows the load generator, Studio and locally measured
browsers as percentages of total machine capacity. If a CPU count is missing,
the chart uses per-core percentages for all lines. The separate browser detail
chart always uses per-core percentages.

In Studio's comparison view, choose **Export HTML report…**. The offline
file opens with A as the baseline (solid line) and B as the comparison (dashed).
Select a request or transaction to see its average time and rate for both runs.
Percentage changes are relative to A. Higher counts and lower errors or timings
are green. Shading reaches full strength at 25%. A missing value or a change
from zero to a nonzero value displays an em dash. **Test A** and **Test B** open each full report. New local runs
save their scenario settings when the run starts. Older runs without a snapshot
show that the settings were unavailable.

Studio and offline comparisons flag differences in the recorded workload, user lifecycle,
profile, timing precision, generator count, controller and HTTP settings. The comparison
matches workloads by name. Concurrent workloads can appear in either order. Missing
snapshots are marked unavailable. These warnings help you assess whether a change was
intentional. They do not block the comparison or change any verdict.

For runs with more than 50 series, use **Show all** to expand the selection.
The sortable legends show saved response times in milliseconds and rates per
second. Maximum rates use the saved chart intervals. Clock labels retain the
exporter's local UTC offset at the start of the run.
The threshold badge is independent of execution status. A stopped run can
have passing thresholds. See **Test Details** for the execution outcome. The summary and
tables describe the full saved run, including when you zoom a chart.

Choose **BreakTest result…** to preserve retained raw samples in a `.btresult`
archive for reopening in Studio. Studio and the CLI use the same HTML renderer.
JSON and Markdown exports are available through the CLI. Exporting a run you imported into
Studio works even if you don't have the original project.

## CLI

```bash
bt run ./performance --test checkout \
  --report artifacts/report.html \
  --report artifacts/report.json \
  --report artifacts/summary.md \
  --export-result artifacts/checkout.btresult
```

Choose only the files you need. Output directories are created automatically.
Each file replaces an existing report at that path. Use distinct filenames
for different tests and parallel jobs. For extensionless paths, use an explicit
format such as `--report markdown:summary`, `--report html:report` or
`--report json:metrics`. The console and `--events` streams keep their usual formats.

To regenerate reports without running the workload again, use the saved run
ID from `bt results` or a single-run archive.

```bash
bt results report RUN_ID ./performance --output report.html -o summary.md
bt results report RUN_ID --results-dir ./saved -o report.json
bt results report artifacts/checkout.btresult -o checkout.html
bt results report RUN_A ./performance --compare RUN_B -o compare.html
bt results report baseline.btresult --compare candidate.btresult -o compare.html
```

The archive command validates and extracts the run to a temporary directory.
Allow space for the uncompressed result. For a multi-run archive, first use
`bt results import runs.btresult --results-dir ./saved`, then report each run by ID.

## Sample counts and percentile warnings

Request and transaction thresholds show how many samples were used. Percentiles and
peak RPM count successful samples. Other sample metrics count all matching completed
samples. Test-wide and server limits have no request sample count. Older results
without a recorded count show it as unavailable.

P90 below 10 successes, P95 below 20 and P99 below 100 show **Limited samples**.
These are advisory cutoffs for interpreting the tail, not statistical confidence
guarantees. They do not change the verdict or CI exit code. With zero successful
samples a percentile cannot be evaluated and the rule fails as before.

## CI behavior

- `--github-summary` appends Markdown to the path in `GITHUB_STEP_SUMMARY`. It
  requires that variable. The equivalent explicit destination is
  `--report "markdown:$GITHUB_STEP_SUMMARY"`. A standalone `--report summary.md`
  works in other CI systems. Markdown export is available through the CLI only.
- The summary includes the run name, test, optional run description, and start
  and end times with the exporting machine's UTC offset. Overall and transaction
  timings show Avg, P50, P95 and Max. Configured P99 thresholds remain visible.
- Markdown includes up to 50 threshold outcomes (failures first), 30 server metrics,
  20 transactions and 50 workloads. Error counts are grouped by type across saved intervals.
  The 20 most common types are listed individually and the rest are grouped
  under Other. Older runs without a scenario snapshot indicate that it is unavailable.
- See the [GitHub Actions example](../README.md#reports-and-github-actions).
  Install the [browser runtime](INSTALL.md) in the image for browser workloads.
  No BreakTest-specific GitHub Action or network access to a report service is needed.
- Reports and portable archives require local results. Use `--results-dir` to
  choose a writable directory on the runner. These options conflict with
  `--no-db` and remote DB storage (`--db-url` or `BT_DB_URL`).
- BreakTest writes outputs after sealing the run. A failed threshold still
  produces reports and exits with code 1. Each output is attempted independently.
  An output error also fails the command and is reported on stderr. A configuration
  error or a hard stop can leave no sealed result to report.
- `bt results report` reports whether generation succeeded. It does not rerun
  the test or fail just because the saved run failed.

## Servers

Runs with [system monitoring](MONITORING.md) have a **Servers** section with CPU,
memory, load, disk space, network traffic, the chosen processes and the JVM heap.
A comparison report shows both runs in one table and in the same charts. Limits on
these metrics appear with the thresholds. `bt results show` prints their average,
percentiles and maximum, also for a `--from`/`--to` window. The full set of metrics is in
Studio. Machine, process, interface and mount names are part of the report.

## Data and sharing

HTML and JSON contain the aggregate report. The Markdown file is a summary.
These formats omit individual samples, recorded request and response details,
logs and screenshots. Markdown and GitHub job summaries include the first
500 characters of the saved run description (`--description`). HTML and JSON
omit it. Avoid secrets in run descriptions, names, metric labels, paths and
threshold names.
A `.btresult` archive includes the underlying saved data and can contain sensitive
diagnostics. Restrict its distribution and retention accordingly.

JSON schema version 1 includes:

| Field | Meaning |
| --- | --- |
| `schemaVersion` | Numeric version of the report format |
| `run` | ID, name, test, status, UTC start in Unix milliseconds, duration in seconds and available execution metadata |
| `run.metadata` | When recorded, BreakTest version, controller OS, architecture, CPU count and memory, generator count, project Git commit and default HTTP/TLS settings. These settings describe configuration, not negotiated connections. |
| `scenario` | Saved workload summaries, order, profile name and duration limit. Null on older runs without this snapshot |
| `totals` | Final request/sample and transaction aggregates, including available percentiles in milliseconds |
| `thresholds` | Recorded rules with condition, limit, observed value, verdict and optional reason, `sampleCount` and `limitedBelow` |
| `servers` | Server metrics with machine, metric, label, unit, optional device, `min`, `avg`, `p50`, `p75`, `p90`, `p95`, `p99`, `max`, reading interval in seconds and `points` as `[seconds, value]`. Absent without monitoring |
| `finalStatistics` | Requests and transactions by name, with optional parent transaction |
| `intervalSeconds` | Nominal saved chart interval, adapted to run length and series count |
| `series` | Array of `[kind, name, parent]` labels |
| `ticks` | Interval ends in elapsed seconds, cumulative request and error counters, VUs, bytes, grouped errors, resource gauges and series rows |
| `ticks[].rows` | `[seriesIndex, count, errors, averageMs, minMs, maxMs]` for each observed series in that interval |

Missing timings can be null. Percentiles come from finalized statistics.
The graphs use saved intervals, so zooming cannot reveal individual samples.
Clearing raw samples preserves saved aggregate statistics. Clearing error details
can remove error breakdowns. Available charts depend on the workload and recorded
metrics.

As in Studio, `totals.requests` includes custom samples, such as browser page
timings. Request thresholds exclude custom samples. Percentile thresholds use the same
successful timings and interpolation as the table for the same scope. A pooled threshold
can differ from an individual row. Older saved runs retain their original verdicts and baselines. See
[threshold evaluation](TYPESCRIPT.md#end-of-run-thresholds).
