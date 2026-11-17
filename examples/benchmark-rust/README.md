# BenchMark Rust reference flow

TypeScript project for the `UC1_Purchase` flow in the supplied `~/jmeter/Demo/BenchMark_Rust.jmx`.
The source is a ZIP-packaged JMX; only its current `testplan.jmx` was translated, not its
embedded historical versions. The original archive is unchanged.
Source SHA-256: `65a4f7af2f349ba1998148b613590e957e77150de363b36a3e9fcfbd416529a0`.

Open the folder in Studio (`bt studio examples/benchmark-rust`), or run:

```sh
bt check examples/benchmark-rust --typecheck
bt validate examples/benchmark-rust --test purchase
bt run examples/benchmark-rust --test purchase
```

The project negotiates the protocol automatically; `--param HTTP_VERSION=1.1`, `2` or `3`
forces one (the JMX had one HTTP profile for each). The test uses one user and one
iteration and sends requests to the demo benchmark site, including its simulated payment
and order endpoints.

## Mapping

| Reference behavior | Native representation |
|---|---|
| 97 HTTP samplers, including assets | 97 requests; method, path, query, body and headers retained |
| 11 transactions | Same names and order; think time included in transaction duration |
| 20 parallel controllers | Same groups and limits (6, or 100: the default, not written) |
| Random transaction delay | `vu.sleep({ random: { min: "2500ms", max: "7500ms" } })` at the start of each transaction |
| Common request headers | the profile's `headers` |
| Request-specific headers | `request.headers`, including dynamic CSRF headers |
| Four CSRF regex extractors over headers | Native `header: x-csrf-token` extractors |
| Payment token and order number | JSONPath and regex extraction; missing values fail the request |
| 11 substring assertions | Native `contains` assertions with the original patterns |
| Card-number Groovy preprocessor | `typescript/card.ts`, Luhn-valid 16-digit numbers and generated expiry/CVV values |
| Previous-response logging preprocessor | Preceding quote response saved to `previousResponse`; logged before checkout validation |
| Next iteration on failure | the flow's `onError: "stop"`, the default |
| Cookies | Per-user cookie jar; the reference workload runs one iteration |

The card number is generated before the payment request is built. As in the source, expiry
and CVV are generated but the request sends the recorded `12/30` and `123`. Generated
payment values are not logged. The quote response is kept and read with `response.text()`
in `after`; other responses use native checks and extraction.

This is a native equivalent of this reference test, not a general JMX importer or
proof of every JMeter feature.

## Verification

On 2026-11-11, automatic-protocol validation against the demo site completed 97 requests
and 11 transactions in 60.07 seconds, with zero failed requests or transactions. No static
asset failures were ignored. This establishes functional replay, not equal throughput or
latency to JMeter; a side-by-side performance comparison has not been run.

Forced HTTP/1.1, HTTP/2, and HTTP/3 also completed all 97 requests and 11 transactions
with zero failures (59.62 s, 59.45 s, and 59.97 s). Each request reported the requested
protocol. The first HTTP/1.1 attempt hit a connection timeout; a standalone retry succeeded.
Compact results are in `validation.json`.

Offline regression tests inventory the flow and all protocol variants, and
exercise the actual JavaScript preprocessor through V8 for 100 generated card numbers,
checking the Luhn checksum, per-call generation, and outgoing request body:

```sh
cargo test -p bt-engine --test benchmark_reference
```

## Notes

`HTTP_VERSION` accepts `auto`, `1.1`, `2`, or `3`. `--param baseUrl=...` changes the
destination. Configuration `env()` reads explicit `--param`/`--params` inputs, not ambient OS
environment variables; those inputs are serialized and must not contain secrets. The demo
credentials remain example data from the reference. No performance parity with JMeter is
claimed.
