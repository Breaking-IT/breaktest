# breaktest-rs (working name)

A performance testing tool built for low memory and low CPU per request: a headless Rust
engine (HTTP/1.1, HTTP/2, HTTP/3), git-friendly YAML plans with JavaScript for the logic YAML
cannot express, results written to BreakTest DB, and a Tauri Studio on top.

The plan and the decisions behind it are in [docs/PLAN.md](docs/PLAN.md).

## Status

| Phase | State |
|---|---|
| 0. Scripting language | Done: JavaScript on V8. [Report](benches/script-engines/REPORT.md) |
| 1. Plan format | `bt check` and `bt schema` work; `bt fmt` waits for the comment-preserving YAML editing needed by the Studio |
| 2. Engine core | First slice runs: `bt run` and `bt validate` over HTTP/1.1 and HTTP/2, closed and open workloads. [Measurement](benches/http/README.md). HTTP/1.1 uses a lean connection: 1.5 KB per idle user over HTTP, 10 KB over HTTPS. Not yet: lean HTTP/2, HTTP/3 |
| 3. Scripting | JavaScript on V8 runs: `script` steps, `before`/`after` hooks, `if`, `while`. Not yet: browser-style globals (`atob`, `crypto`, `URL`), script time limits |

## Try it

```bash
cargo run -p bt-cli -- check examples/shop/shop.yaml
```

```bash
cargo run -p bt-engine --example shop_server
```

```bash
cargo test
```

`bt check` reads a plan and the files it includes and reports everything it can find wrong
without running it, each with file, line and column. `--format json` gives the same list to
tools; `--strict` fails on warnings too.

## Layout

```
crates/bt-plan           plan format: YAML model, loading with includes, static checks, JSON Schema
crates/bt-engine         the load engine: plan compiler, HTTP client, step executor, runner, results
crates/bt-cli            the `bt` command
schemas/                 generated JSON Schema for editors (`bt schema`)
examples/shop            example plan with an included flow, a CSV file and a script
benches/script-engines   scripting-language benchmark
benches/http             CPU and memory next to a raw hyper + rustls client
```

Planned crates: `bt-http` (split out of the engine with the lean buffers), `bt-script`, `bt-metrics`, `bt-writer-db`,
`bt-control`, `bt-recorder`, and `apps/studio`.
