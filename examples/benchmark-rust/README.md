# BenchMark Rust reference flow

Native plan for the `UC1_Purchase` flow in the supplied `~/jmeter/Demo/BenchMark_Rust.jmx`.
The source is a ZIP-packaged JMX; only its current `testplan.jmx` was translated, not its
embedded historical versions. The original archive is unchanged.
Source SHA-256: `65a4f7af2f349ba1998148b613590e957e77150de363b36a3e9fcfbd416529a0`.

Open `benchmark.yaml` in Studio, or run:

```sh
cargo run -p bt-cli -- check examples/benchmark-rust/benchmark.yaml
cargo run -p bt-cli -- validate examples/benchmark-rust/benchmark.yaml
cargo run -p bt-cli -- run examples/benchmark-rust/benchmark.yaml --test purchase
```

`benchmark.yaml` negotiates the protocol automatically. `http1.yaml`, `http2.yaml`, and
`http3.yaml` force HTTP/1.1, HTTP/2, and HTTP/3 respectively. All four include the same
`purchase.yaml`; the protocol-specific entry points stand in for the JMX HTTP profiles.
Each uses one user and one iteration. They send requests to the demo benchmark site,
including its simulated payment and order endpoints.

## Mapping

| Reference behavior | Native representation |
|---|---|
| 97 HTTP samplers, including assets | 97 request steps; method, path, query, body and headers retained |
| 11 transactions | Same names and order; think time included in transaction duration |
| 20 parallel controllers | Same groups and limits (6, or 100: the default, not written) |
| Random transaction delay | `think` at the start of each transaction, 2500–7500 ms |
| Common request headers | the profile's `headers` |
| Request-specific headers | `request.headers`, including dynamic CSRF headers |
| Four CSRF regex extractors over headers | Native `header: x-csrf-token` extractors |
| Payment token and order number | JSONPath and regex extraction; missing values fail the request |
| 11 substring assertions | Native `contains` assertions with the original patterns |
| Card-number Groovy preprocessor | `scripts/card.js`, Luhn-valid 16-digit numbers and generated expiry/CVV variables |
| Previous-response logging preprocessor | Preceding quote response saved to `previousResponse`; logged before checkout validation |
| Next iteration on failure | the flow's `onError: stop`, the default |
| Cookies | Per-user cookie jar; the reference workload runs one iteration |

The card script explicitly updates the prepared request body, because native `before`
hooks run after request templates are rendered. As in the source, expiry and CVV are
generated but the request sends the recorded `12/30` and `123`. Generated payment
values are not logged.

The think-time bounds are resolved from the source's `thinkTimeMin`/`thinkTimeMax` at
translation time. To change delays, edit the `think` steps in `purchase.yaml`; changing
those profile variables alone does not change them. The protocol is a profile setting
(`http.version`); each entry-point file has one profile with its own.

This is a native equivalent of this reference test, not a general JMX importer or
proof of every JMeter feature. Multi-iteration cookie-reset policy and arbitrary Groovy
translation are outside the single-iteration reference coverage.

## Verification

On 2026-11-11, automatic-protocol validation against the demo site completed 97 requests
and 11 transactions in 60.07 seconds, with zero failed requests or transactions. No static
asset failures were ignored. This establishes functional replay, not equal throughput or
latency to JMeter; a side-by-side performance comparison has not been run.

Forced HTTP/1.1, HTTP/2, and HTTP/3 also completed all 97 requests and 11 transactions
with zero failures (59.62 s, 59.45 s, and 59.97 s). Each request reported the requested
protocol. The first HTTP/1.1 attempt hit a connection timeout; a standalone retry succeeded.
Compact results are in `validation.json`.

Offline regression tests inventory the translated flow and all protocol variants, and
exercise the actual JavaScript preprocessor through V8 for 100 generated card numbers,
checking the Luhn checksum, per-call generation, and outgoing request body:

```sh
cargo test -p bt-engine --test benchmark_reference
```

## TypeScript counterpart

`breaktest.config.ts` now imports `purchase.ts` and the typed card generator. The counterpart
retains all 97 requests, 11 transactions and 20 parallel groups with their original limits.
The card value is generated before constructing the payment request, so the script no
longer needs to mutate an already prepared body. Generated expiry/CVV remain unused in
the payment body, matching the reference. The quote response is explicitly retained and
read with `response.text()` in `after`; other responses use native checks/extraction.

```sh
bt check examples/benchmark-rust --typecheck
bt validate examples/benchmark-rust --test purchase --param HTTP_VERSION=2
```

These validation commands send traffic to the demo site, including simulated order creation;
the migration checks themselves were offline. `HTTP_VERSION` accepts `auto`, `1.1`, `2`, or
`3`. `--param baseUrl=...` changes the destination. Configuration `env()` reads explicit
`--param`/`--params` inputs, not ambient OS environment variables; those inputs are serialized
and must not contain secrets. The demo credentials remain example data from the reference.

The TypeScript think times use native seeded `vu.sleep({ random: { min: "2500ms",
max: "7500ms" } })` over the same interval. No external replay or performance parity is
claimed for this counterpart. The YAML variants and historical validation evidence above
are retained unchanged and remain the baseline for exact reference comparisons.
