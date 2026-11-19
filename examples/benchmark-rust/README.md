# Synthetic HTTP benchmark

A TypeScript example with 97 requests in 11 transactions. Ten fixture pages each fetch one
response and eight assets in two parallel groups. The flow extracts a marker from the mock
response and sends it with an invented order. The bundled target serves a fixed body over
HTTP/1.1, HTTP/2, and HTTP/3 on loopback.

Start the target in one terminal:

```sh
cargo run -p bt-engine --example bench_target
```

In another terminal:

```sh
bt check examples/benchmark-rust --typecheck
bt validate examples/benchmark-rust --test purchase --insecure
bt run examples/benchmark-rust --test purchase --insecure
```

The target generates its own TLS certificate. Set `--param HTTP_VERSION=1.1`, `2` or `3`
to force a protocol. The default is `auto`. Use `--param baseUrl=...` to select another
instance of the mock server. It must serve a body containing at least eight consecutive
lowercase `x` characters for the extraction to succeed.

See [validation.json](validation.json) for the loopback validation results.
