# Importing NeoLoad results

In Studio, choose **Import → NeoLoad project** and pick an `.nlp` or project ZIP that includes
the project's `results/` directory. Studio checks the saved runs and shows how many it can read.
The progress bar counts processed folders during both the check and the import, including skipped runs.
Select **Also import results** to include them. The option defaults to off.
The importer creates a separate Breaktest DB run for each readable `result_*` folder, including
runs with only VU data. Repeating an import creates new runs. The conversion report lists
skipped folders. The importer copies nonempty original error files, error dictionaries and third-party data
shards into the local run folder with a `neoload-` prefix. These can contain sensitive URLs,
headers, bodies, screenshots and trace values. Review them before sharing a project. These
extra files are local copies outside the DB and may be omitted by export or trim operations.

## Project conversion

Before importing results, Studio shows the current conversion stage and elapsed time.
Counters track User Paths, recorded exchanges and project files separately. The counter
starts over when the unit changes. New requests with recordings use a generated
`nl-` ID that links the request to its entry in `recorded/history/`. Earlier imports
keep their existing IDs and links.

## What the charts mean

The observed NeoLoad 9.0.1 and 2026.2.0 files contain individual container samples and interval statistics
for requests. Breaktest DB derives RPS from request rows. The converter emits the observed number
of requests at each interval's start, retaining the minimum and maximum and dividing the remaining
duration total evenly across the other rows in whole milliseconds. This preserves counts and
mean response times per source interval. **Request percentiles, scatter plots and rates over
shorter windows are estimates.** A one-second source interval supports one-second counts.
Stored failures use their recorded offsets and durations. Missing failure details leave counts
in the corresponding interval. VU starts and finishes reflect net changes between active VU
observations, so simultaneous departures and arrivals can cancel out.

For generated HTTP names such as `http_request_`, Studio uses the request path from
the saved project and keeps its enclosing transaction. Imported timing statistics include
failures. Overall RPS and TPS use the test period recorded in the summary, while charts
extend through the final observations, including late timeouts.

Controller and load generator CPU, JVM memory and OS memory are separate percentage
charts. Each generator retains its instance label. Missing samples are left blank.

The import report flags negative transaction offsets or durations that cannot be replayed.
Positive durations longer than the test are retained and flagged because they can distort
timing statistics. Request diagnostics outside a matching failure interval stay in the
original error file. Other matched diagnostics remain available in Studio.

## Failures and custom data

* Request error details include the original request and response lines, headers, bodies,
  assertions, population, user path, VU, generator and timing when available. The reader
  reconciles details with failed interval counts by object ID and time bucket. If the file
  cannot be decoded or reconciled, Studio reports a warning and keeps the original file
  and interval counts. Previous exchanges and screenshots remain in the original file.
* Failed containers have their own diagnostics with the stored error reference, generator,
  VU and available trace values. A generic container failure does not identify a single
  causal request. A transaction diagnostic does not add another request to RPS.
* Third-party numeric observations go into the DB runtime metrics table. Studio charts
  the last value per bucket and uses a numeric ID when a label cannot be resolved.
  If a timestamp falls before the run starts or beyond the 31-day limit, the importer
  skips that observation, reports the count and keeps the original shard.
  Metric failures appear separately in the error list. Native units are not inferred.
  This path was tested with synthetic observations. The local runs had empty metric shards.
  Custom action timings use Breaktest custom samples. Other infrastructure counters and textual
  monitor streams are outside this mapping.

## Observed binary layout

This mapping comes from local files. The reader accepts 9.0.1 and 2026.2.x headers. Integers and doubles
are big endian. Each DB starts with a version string. Strings use a 32-bit count of UTF-16
code units followed by UTF-16BE data, with all bits set in the count for a missing string.

| File under a run | Fields used |
| --- | --- |
| `summary.db` | UUID, 28 bytes of statistics, epoch start in ms, secondary start time and optional description, epoch end and finish times in ms, then run, project and scenario names |
| `project.zip` | `project.xml` maps numeric object IDs to types and UIDs and gives the aggregation period. `repository.xml` supplies historical names and parent relationships. |
| `monitors_db/monitors_dbN.db` | Monitor ID, offset in ms, value type and value. UserLoad, CPU and memory monitors use shard ID modulo 10. |
| `rawresults_db/rawresults_dbN.db` | Object, VU and generator IDs, 32-bit offset in ms, time to first byte, duration, bytes, 16-bit error reference and trace count followed by trace strings. Named basic containers become transactions. Synthetic path phases and HTTP pages are excluded. |
| `results_db/results_dbN.db` | Object ID, offset in ms, flag (0 or 1), error-code counts, then failed and successful statistics. Nonempty groups have nine doubles including sum, minimum, maximum and bytes. Container intervals are used only when raw samples are absent. |
| `errors.db` | Request ID, sequence, offset and context, then diagnostic fields and timing. Current and preceding exchange strings, generator, population, user, page, container, durations, bytes, assertions and screenshot data. |
| `thirdpartydata_db/thirdpartydata_dbN.db` | Object ID, 64-bit time, value presence, double, status, code, message, URL and instance. |

The reader requires a completed summary and ten shards each for results and raw results.
It limits each input file to 256 MiB, each snapshot XML to 64 MiB, and each run to 31 days
and 100 million output samples. Source records are sorted in memory per run. A staged DB
is published only after finalization. Missing required files or unsupported core record formats can cause a run to be skipped.
