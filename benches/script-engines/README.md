> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# Script-engine benchmark

Which scripting language should plans use for the logic YAML cannot express? This benchmark
runs the same two scripts on each candidate and measures start-up, memory per virtual user,
speed and CPU cost.

The report with the results and the recommendation is [REPORT.md](REPORT.md).

## Candidates

| Label        | What runs                                                        |
|--------------|------------------------------------------------------------------|
| `quickjs`    | QuickJS-NG through `rquickjs`: JavaScript, bytecode interpreter   |
| `luau-jit`   | Luau through `mlua`, functions compiled to native code            |
| `luau`       | Luau, bytecode interpreter only                                   |
| `v8`         | V8 through the `v8` crate: JavaScript with the JIT tiers          |
| `v8-jitless` | V8 with `--jitless`                                               |
| `rust`       | the same scripts written in Rust: the floor, and the harness cost |
| `groovy`     | the synthetic Groovy workload on the JVM, compiled once as JSR223 does      |

## Scripts (`scripts/`)

- `iban`: generate an account-shaped identifier with a fictional prefix and issuer. It uses
  a weighted modulo-11 check digit and folds digits modulo 97. The JavaScript
  `iban-bigint` and Groovy variants use big-integer modulo 97.
- `glue`: parse a 20 KB JSON response, pick values, build a string, set a variable. This is
  what most scripts in a test plan do, and most of its time is spent in the engine's JSON
  parser rather than in script code.

Scripts call the host for `vars.put`, `log.info` and `response.body`. Variables live on the
Rust side, per user, as they will in the engine.

## Isolation models

Memory depends more on how users are isolated than on the language.

| Model | Meaning                                                                    |
|-------|----------------------------------------------------------------------------|
| `a`   | one VM per virtual user                                                    |
| `b`   | one VM per worker thread; every user has its own globals (context/sandbox) |
| `c`   | one VM and one set of globals per worker thread; only variables per user   |

## Measurements

| Mode         | What it measures                                                                 |
|--------------|----------------------------------------------------------------------------------|
| `check`      | every result is validated (IBAN check digits, eleven test) before anything counts |
| `startup`    | process start to first result, engine start plus compile, first and second run    |
| `memory`     | resident memory after all users ran once and after 20 more runs each              |
| `throughput` | runs per second back to back, on one thread and on several                        |
| `fixed`      | every user runs the script once per second; CPU time per run                      |

The fixed-load mode is the one that resembles a load test: scripts run now and then, not in
a tight loop, so a JIT gets little chance to warm up.

## Running

```bash
cargo build --release
```

```bash
benches/script-engines/run.py
```

`--quick` shortens the windows, `--engines`, `--modes` and `--users` narrow the matrix.
Results go to `results/<timestamp>/` (`results.jsonl`, `results.csv`, `summary.md`,
`env.txt`). The Groovy row needs a JDK and the Groovy 6 jars, found in the Gradle cache or
given as `GROOVY_JARS`.

One binary can be run on its own:

```bash
target/release/bench-quickjs --mode fixed --script iban --isolation b --users 5000
```
