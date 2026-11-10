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
| 2. Engine core | Not started |

## Try it

```bash
cargo run -p bt-cli -- check examples/shop/shop.yaml
```

```bash
cargo test -p bt-plan
```

`bt check` reads a plan and the files it includes and reports everything it can find wrong
without running it, each with file, line and column. `--format json` gives the same list to
tools; `--strict` fails on warnings too.

## Layout

```
crates/bt-plan           plan format: YAML model, loading with includes, static checks, JSON Schema
crates/bt-cli            the `bt` command
schemas/                 generated JSON Schema for editors (`bt schema`)
examples/shop            example plan with an included flow, a CSV file and a script
benches/script-engines   scripting-language benchmark
```

Planned crates: `bt-http`, `bt-script`, `bt-engine`, `bt-metrics`, `bt-writer-db`,
`bt-control`, `bt-recorder`, and `apps/studio`.
