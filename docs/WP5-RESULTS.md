> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# WP5 results — 2026-11-11

Base: WP0 `d8738c7`. Implementation branch: `parity/wp5-templates-data`.

## Delivered

- 29 registered native template functions, compiled function dispatch, nested arguments,
  optional JMeter output-variable assignments, and templated profile initialization.
- Native short-circuit conditions, compiled literal regex matching, and JavaScript fallback.
- CLI `--param` / `--params`, including parameter-name reporting in `bt check`.
- Native counters, seeded random variables, and CSV header/quoting/order/sharing/EOF controls.
- JMX mappings for supported functions and data generators, with review notes for behavior
  the engine cannot reproduce. No private corpus files or credentials are included.

The syntax and compatibility boundaries are in FEATURES.md (removed with the YAML format; see git history).

## Corpus

Same 440 files and 92,756 emitted requests before and after; this checks conversion and
static validity, not live execution against the recorded sites.

| Measure | WP0 | WP5 |
|---|---:|---:|
| Files read and converted | 440 | 440 |
| Plans passing `bt check` | 262 | 318 |
| Plans with nothing left to review/convert/translate | 85 | 91 |
| Files with native-function diagnostics | 139 | 2 |
| Individual native-function diagnostics | 13,190 | 4 |
| Files with incompatible regexes | 93 | 93 |
| Files with missing referenced files | 7 | 19 |

The missing-file increase is expected: random CSV sources previously left pending are now
converted and their real files checked. They are not replaced with dummy data.
464 distinct scripts (2,642 uses) still require translation; WP5 does not implement WP7.

[Before](corpus-scoreboard-wp5-before.md) · [After](corpus-scoreboard.md).

## Functional verification

88 tests passed with:

```sh
cargo test -p bt-plan -p bt-engine -p bt-cli -p bt-import -p bt-recorder -p bt-writer-csv -p bt-writer-db
```

The new HTTP tests cover functions/profile initialization/parameters without V8, native
if/while conditions, counter wrapping and scope, deterministic random values, CSV quoting
and multiline records, all/user/workload cursor scopes, shuffled rows and stop-user/test.
CLI tests cover parameter files and overrides. Importer/parser tests cover nested calls,
output-variable assignments, escaped quotes/backslashes/commas and literal JSONPath `$`.
Schema generation was checked locally; generated schemas are integrated on main separately.

## Performance

Linux aarch64 in Docker on Apple M4 Pro, target pinned to cores 0–3 and load generator to
4–7. These are local regression measurements, not published hardware throughput claims.
The budget file was not changed.

The longer startup/CPU confirmation passed all 16 measured budget entries, with no failed
requests. It uses the rig's normal duration; the highest-rate and memory budget entries
are not covered by that run.

| Protocol | CPU µs/request at ~1,000 target RPS | CPU µs/request at ~10,000 target RPS |
|---|---:|---:|
| http | 58.20 | 25.89 |
| https | 72.25 | 28.88 |
| h2 | 88.76 | 32.94 |
| h3 | 108.33 | 36.31 |

Achieved rates were about 952–957 and 9,530–9,575 RPS, including ramp-up.
The first short run overlapped with compilation and exceeded four budgets; it is retained
as `initial-quick` evidence. The quiet short rerun still exceeded the HTTPS and HTTP/2 CPU budgets. A fresh build of
unmodified WP0, run with the same short duration, exceeded HTTP, HTTPS and HTTP/2 budgets.
All matched short CPU measurements are within the existing 25% regression tolerance
relative to WP0. This distinguishes an inherited short-run calibration mismatch from a
WP5 regression; **the quick absolute-budget gate is not green**. No budgets were weakened.
The normal-duration run passes the measured absolute budgets. Highest-rate/full-memory
coverage and recalibrating short-run budgets remain follow-up work.

CPU µs/request at a 1,000 RPS target (short duration):

| Protocol | WP0 short | WP5 short | Change |
|---|---:|---:|---:|
| http | 108.12 | 73.14 | -32.4% |
| https | 104.93 | 91.89 | -12.4% |
| h2 | 112.94 | 119.94 | +6.2% |
| h3 | 138.72 | 140.78 | +1.5% |

The quiet quick run's measured memory budgets all pass, with 0.00/9.91/39.03/46.13 KB
per-user growth for HTTP/HTTPS/H2/H3 between 1,000 and 3,000 users. Zero request errors in
all recorded WP5 runs. Commands used:

```sh
benches/rig/linux.sh /tmp/wp5-linux-quick --quick --check benches/rig/budgets.json
# Same pinned-container setup, normal duration:
# --suites startup,cpu --rates 1000,10000 --check benches/rig/budgets.json
# Same setup, final quiet quick run:
# --quick --check benches/rig/budgets.json
# Same setup, WP0 d8738c7:
# --quick --suites startup,cpu --check benches/rig/budgets.json
```

Docker excludes git metadata. `wp0-quick` is built from `git archive d8738c7`;
`quiet-quick` uses image `b1d68dffd793`, the WP5 implementation before the schema-only
CSV alias correction. `confirm` predates the final parser edge-case fixes; those fixes
are covered by the functional tests and the quiet quick run.

[Raw measurements](../benches/rig/results/2026-11-11-linux-arm64-wp5/).

## Memory and remaining boundaries

No new fields in `User`. With no user/workload data source there is no cursor allocation.
A user-scoped data source adds an 8-byte cursor, plus one reserved 8-byte workload index
per user. Workload-only CSV reserves 16 bytes; if compiled before user-scoped sources it can
reserve one extra 8-byte slot. CSV rows and parameters are program-wide;
shared counters use atomics and workload CSV uses shared cursors. Random draws derive
from the seed and indices instead of adding a per-user RNG.

Date patterns support the documented Java subset and English names, not every Java locale
or format token. String lengths/indexes count Unicode scalars, not Java UTF-16 units.
Random sequences are reproducible in this engine, not identical to Java's RNG. Random CSV
plugins retain an ordering review note. Computed counter bounds, reset-on-thread-group-
iteration, non-zero-padding formats, loop-index variables and complex Groovy/JEXL
translation remain explicit review or later-package work. Template input errors produce
failed samples; they currently share the existing expression renderer's continue behavior.
