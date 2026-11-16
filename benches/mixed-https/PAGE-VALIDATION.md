# Parallel page validation — 16 November 2026

The gzip decoded-body cache and its dedicated tests were removed by reversing only the
isolated cache patch. Previous UTF-8, regex and native-zlib changes remain. Release `bt` and
the HTTPS fixture were rebuilt. Engine library / extraction / end-to-end tests: **77 passed**.

All five engines passed the same single-user functional test: 35 seconds, two 26-request
iterations, 50 ms validation-only asset delay. The server independently observed ten asset
requests in flight at once. Each run completed **52 requests**, exactly two on every route,
with zero client errors or script-audit failures and matching client/server counts. Each used
**ten TLS connections total**, demonstrating reuse across the four page transactions.
These low-load delayed runs are not CPU benchmark results.

| Engine | Requests | Errors | Peak concurrent assets | TLS connections |
| --- | ---: | ---: | ---: | ---: |
| BreakTest Rust | 52 | 0 | 10 | 10 |
| k6 | 52 | 0 | 10 | 10 |
| Gatling | 52 | 0 | 10 | 10 |
| Locust | 52 | 0 | 10 | 10 |
| BreakTest JMeter fork | 52 | 0 | 10 | 10 |

The first JMeter pilot was rejected: its controller launched ten branches but the installed
HttpClient5 pool allowed only five connections. Explicit pool configuration fixed this;
embedded resource parsing stays disabled, with all ten asset requests explicitly listed.
The rejected evidence remains in the initial validation folder and is not counted as a pass.

A separate wire check verified size, status and Content-Encoding for all twenty asset routes:
five gzip and five uncompressed per page, ranging from 4 to 128 KiB. Static requests have no
explicit assertions or extractors. BreakTest has two inline script blocks per iteration.

Evidence:

- [Accepted summary](results/2026-11-16-page-validation/accepted-summary.json)
- [Initial five-engine validation, including rejected JMeter pilot](results/2026-11-16-page-validation/runs.json)
- [Corrected JMeter validation](results/2026-11-16-page-jmeter-validation/runs.json)
- [Asset wire validation](results/2026-11-16-page-validation/asset-wire-validation.json)
- [Current workload and timing methodology](README.md)

The earlier CPU comparison and cache savings are historical, not measurements of this new
page workload. A full 4,000-user interleaved performance comparison has not been rerun here.

A separate 20-user, 45-second run with a five-second ramp and **no artificial delay** passed:
1,040 requests, zero errors, 200 reused TLS connections, and **20.0 requests/s** over the full
26-second measurement cycle. This verifies one RPS per user at this small scale; it does not
establish capacity or CPU costs at 4,000 users. [Raw result](results/2026-11-16-page-cycle-validation/runs.json).
