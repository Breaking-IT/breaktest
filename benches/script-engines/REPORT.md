# Script-engine benchmark: report

10 November 2026. Apple M4 Pro (14 cores), macOS 27 and Linux arm64 in Docker on the same
machine. Full tables: [macOS](results/macos-arm64/summary.md), [Linux](results/linux-arm64/summary.md).
The timings are historical. Account-shaped output samples were removed from the published results.
The current [README](README.md) describes the synthetic replacement workload.

## Recommendation

**JavaScript (with TypeScript typings for the editor), run on V8, with scripts shared per
worker thread and all per-user state in `vars`.**

- With shared scripts, memory no longer separates the engines: 5 MB to 55 MB in total,
  whatever the number of users.
- V8 then uses the least CPU on both scripts, on both systems: about half of QuickJS and Luau
  on the IBAN script at 5000 users, and 1.5 to 2 times less on the JSON script.
- JavaScript is the language testers and AI assistants already know. Luau is not faster than
  QuickJS where it matters (JSON), so there is no reason to ask users to learn it.
- QuickJS runs the same scripts. Keeping it behind the same `ScriptEngine` trait as a lean
  build option costs little, and it is the fallback if V8's size or build becomes a problem.

What V8 costs: 45 to 55 MB of fixed memory, a 59 to 66 MB binary (QuickJS: under 2 MB), a
large prebuilt dependency, and background threads for compilation and garbage collection.

## The numbers behind it

All rows below use the shared-script model (isolation `c`). Linux figures; macOS agrees
unless noted.

### CPU at a realistic rate: 5000 users, each runs the script once per second

| Engine            | IBAN, CPU per run | JSON glue, CPU per run | Memory (JSON glue) |
|-------------------|------------------:|-----------------------:|-------------------:|
| Rust (floor)      |            3.5 µs |                 111 µs |               4 MB |
| V8                |            6.0 µs |                  85 µs |              57 MB |
| V8 without JIT    |             12 µs |                  74 µs |              30 MB |
| Luau, JIT         |             11 µs |                 164 µs |              18 MB |
| Luau, interpreter |             12 µs |                 159 µs |              18 MB |
| QuickJS           |             13 µs |                 132 µs |               6 MB |
| Groovy (macOS)    |             10 µs |                  63 µs |             329 MB |

The floor row is the harness itself: 3.5 µs per run is the cost of waking threads every
10 ms, not of the script. Read the rows against each other.

### Speed back to back, one thread

| Engine            | IBAN    | IBAN with BigInt | JSON glue |
|-------------------|--------:|-----------------:|----------:|
| Rust (floor)      | 0.33 µs |                – |     66 µs |
| V8                | 0.52 µs |          0.49 µs |     25 µs |
| V8 without JIT    | 1.61 µs |          1.06 µs |     28 µs |
| Luau, JIT         | 1.62 µs |                – |    138 µs |
| Luau, interpreter | 1.83 µs |                – |    166 µs |
| QuickJS           | 3.14 µs |          2.59 µs |    102 µs |
| Groovy (macOS)    | 1.25 µs |    (the original) |     45 µs |

V8's JSON parser beats the Rust version, which parses into a generic `serde_json` value.

### Start-up, process start to first result

| Engine   | Linux  | macOS  |
|----------|-------:|-------:|
| QuickJS  | 0.7 ms | 3.5 ms |
| Luau     | 1.1 ms | 4.5 ms |
| V8       | 2.3 ms | 5.8 ms |
| Groovy   |      – | 612 ms |

### Memory by isolation model (macOS, IBAN script, idle after a collection)

| Engine            | Engine instance per user, 5000 users | Own globals per user, 1000 → 5000 | Shared script, 1000 → 5000 |
|-------------------|-------------------------------------:|----------------------------------:|---------------------------:|
| QuickJS           |                               925 MB |                      67 → 321 MB  |               4.3 → 5.4 MB |
| Luau, interpreter |                               2.6 GB |                       21 → 70 MB  |               8.3 → 9.6 MB |
| Luau, JIT         |                               2.4 GB |                      40 → 161 MB  |              9.3 → 10.1 MB |
| V8                |                               4.5 GB |                     204 → 936 MB  |                 23 → 33 MB |

Per-user script state is permanent memory for the life of the user. Shared scripts use memory
only while a script runs. A Luau instance is large (about 600 KB) because its allocator
commits a 16 to 32 KB page per object size class.

## What the results do not show

- **x86-64 was not measured.** Docker here is arm64. JIT back ends differ per architecture, so
  V8's and Luau's JIT figures should be repeated on an x86-64 Linux machine.
- **Two scripts.** One is arithmetic and string building, one is JSON. Scripts dominated by
  host calls (crypto, HTTP from script) were not measured; there the engines should converge.
- **The Groovy row is generous to Groovy.** It runs without JMeter around it: no thread per
  user, no JSR223 lookup. Its memory grew to 2 GB on the JSON script before a collection.
- **macOS thread scaling.** QuickJS on the JSON script scaled poorly to 8 threads on macOS
  (16,000 runs/s) and normally on Linux (70,000 runs/s); this looks like the macOS allocator
  under contention, not QuickJS.
- **Build time** was not measured.
- **Script cost against request cost.** Extraction and assertions will be native Rust steps,
  so most requests run no script at all. The difference between engines only matters for
  plans that script on most requests.

## Decision needed

1. Language: JavaScript/TypeScript (recommended) or Luau.
2. Engine: V8 by default with QuickJS as a lean option (recommended), or QuickJS only.
