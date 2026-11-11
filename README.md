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
| 2. Engine core | First slice runs: `bt run` and `bt validate` over HTTP/1.1 and HTTP/2, closed and open workloads. [Measurement](benches/http/README.md). HTTP/1.1 uses a lean connection: 1.5 KB per idle user over HTTP, 10 KB over HTTPS. Not yet: lean HTTP/2 |
| 3. Scripting | JavaScript on V8 runs: `script` steps, `before`/`after` hooks, `if`, `while`. Not yet: browser-style globals (`atob`, `crypto`, `URL`), script time limits |
| 4. BreakTest DB writer | `bt run --db-url ...` writes requests, transactions, failed-request details and virtual users, verified by reading a run back from the real store. Not yet: generator CPU/memory metrics, live results stream for the Studio |
| 5. HTTP/3 | Works: `version: "3"` forces it, `auto` upgrades after a server advertises it (Alt-Svc). Uses quinn and h3 untuned: about 69 KB per user |
| 6. Studio | First version runs: outline, YAML-mode with live checks, UI-mode forms that write back to the YAML, Validate with a request inspector, Run with live results, shortcuts and a command palette. Not yet: adding/moving steps, forms for headers/body/checks, multi-file editing, installers |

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

Writing results to BreakTest DB:

```bash
bt run plan.yaml --db-url http://localhost:8099 --db-run-id RUN --db-token TOKEN
```

The platform supplies the run and its producer token. For a stand-alone run, give
`--db-admin-token` instead and `bt` creates the run itself. The test that writes to a real
store and reads it back needs the store's binary:

```bash
BREAKTEST_DB_BIN=/path/to/breaktest-db cargo test -p bt-engine --test breaktest_db
```

The Studio (needs Node and pnpm):

```bash
cd apps/studio && pnpm install && pnpm tauri dev
```

A stand-alone app: `pnpm tauri build --bundles app` (a plain `cargo build` of the Studio
loads the interface from the dev server and shows a blank window without it).

It starts the `bt` engine as a separate process for Validate and Run, so build that first
(`cargo build --release -p bt-cli`). `pnpm dev` alone serves the interface in a browser with
stand-in data, for interface work.

`bt check` reads a plan and the files it includes and reports everything it can find wrong
without running it, each with file, line and column. `--format json` gives the same list to
tools; `--strict` fails on warnings too.

## Layout

```
crates/bt-plan           plan format: YAML model, loading with includes, static checks, JSON Schema
crates/bt-engine         the load engine: plan compiler, HTTP client, step executor, runner, results
crates/bt-writer-db      BreakTest DB writer (`breaktest-db-v1`)
crates/bt-cli            the `bt` command
apps/studio              the Studio: Tauri 2 shell (Rust) and Svelte 5 interface
schemas/                 generated JSON Schema for editors (`bt schema`)
examples/shop            example plan with an included flow, a CSV file and a script
benches/script-engines   scripting-language benchmark
benches/http             CPU and memory next to a raw hyper + rustls client
```

Planned crates: `bt-http` (split out of the engine with the lean buffers), `bt-script`, `bt-metrics`,
`bt-control`, `bt-recorder`.
