# breaktest-rs (working name)

A performance testing tool built for low memory and low CPU per request: a headless Rust
engine (HTTP/1.1, HTTP/2, HTTP/3), git-friendly YAML plans with a real scripting language,
results written to BreakTest DB, and a Tauri Studio on top.

## Status

Phase 0: choosing the scripting language. See
[benches/script-engines](benches/script-engines/README.md) for the benchmark of QuickJS,
Luau and V8 and its report.

## Layout

```
benches/script-engines   scripting-language benchmark (QuickJS, Luau, V8, Rust floor, Groovy reference)
```

Planned crates: `bt-plan`, `bt-http`, `bt-script`, `bt-engine`, `bt-metrics`, `bt-writer-db`,
`bt-control`, `bt-recorder`, `bt-cli`, and `apps/studio`.
