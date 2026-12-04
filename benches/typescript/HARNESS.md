# Running the harness against current code (M1, 2026-12-04)

Proved with one audited pair of `run.py` and one of `cheap.py` for baseline `origin/main`
(`ca63a402`) against candidate `origin/codex/h2-tls-read-ahead` (`d5c7bdd6`, PR 80 and PR 82).
These were audit proofs, not measurements: one pair, one run each, no conclusion on performance.

## Worktrees (under `<main checkout>/.claude/worktrees/`, git-ignored)

| Path | Contents |
|---|---|
| `bt-benchmarks` | branch `benchmarks`: the harness. Run the scripts from here. |
| `bt-bench-main` | detached at `origin/main` (`ca63a402`): baseline `bt`. |
| `bt-bench-cand` | detached at `origin/codex/h2-tls-read-ahead` (`d5c7bdd6`): candidate `bt` and both fixtures. |

The benchmarks branch's own `crates/` is the old engine and is not built. The harness only uses
its Python and TypeScript files. The shared sccache setup applies to worktrees in that folder
(Cargo reads the main checkout's `.cargo/config.toml`), so builds took under two minutes.

## Build (each worktree has its own `target/`)

Candidate, with both fixtures (about 114 s):

    cp bt-benchmarks/crates/bt-engine/examples/mock_https.rs bt-bench-cand/crates/bt-engine/examples/   # untracked
    cd bt-bench-cand && BREAKTEST_CARGO_BUDGET=off cargo build --release --locked -p bt-cli -p bt-engine --bin bt --example mock_https --example bench_target

- `mock_https.rs` exists only on `benchmarks`; the candidate has no such file, so it is copied in
  unmodified and left untracked. It compiled without changes.
- `bench_target.rs` is already tracked on the candidate (identical to the benchmarks copy apart
  from rustfmt), so the candidate's own file is used. Do not overwrite it.

Baseline (about 106 s), `bt` only:

    cd bt-bench-main && BREAKTEST_CARGO_BUDGET=off cargo build --release --locked -p bt-cli

Artifacts:

- `bt-bench-main/target/release/bt` (baseline)
- `bt-bench-cand/target/release/bt` (candidate)
- `bt-bench-cand/target/release/examples/mock_https` (HTTP/2, started with `BENCH_HTTP_VERSION=2` by `run.py`)
- `bt-bench-cand/target/release/examples/bench_target`

Update, later on 2026-12-04: the two example binaries disappeared from `bt-bench-cand/target`
between M3 and C2 (later builds in that worktree, and the build cache pruner, do not keep them).
Do not rely on a `target/` folder for fixtures. Copies built from `d5c7bdd6` are kept in
`<worktrees>/bench-fixtures/` (`mock_https`, `bench_target`); pass those to `--server`. Their
checksums differ from the fixtures used in M2 and M3, so compare runs only within one fixture.
For measured comparisons use `bt-bench-cand/target-cli/release/bt` as the `d5c7bdd6` baseline.

## Commands that passed

Run from `bt-benchmarks` (`W` = the worktrees folder). `--out` must not exist. Check first that no
`bt`, `mock_https`, `bench_target` or Gatling process runs and that ports 18443, 18080 and 18444 are free.

Mixed HTTP/2, full size (about 7 minutes: warmup pair, then one measured pair):

    python3 benches/typescript/run.py --out OUT/mixed-full \
      --baseline $W/bt-bench-main/target/release/bt --baseline-revision ca63a402 \
      --binary $W/bt-bench-cand/target/release/bt \
      --server $W/bt-bench-cand/target/release/examples/mock_https \
      --users 4000 --workers 4 --seconds 115 --ramp 26 --pairs 1 --cooldown 3

Quick proof: the same with `--users 200 --seconds 40 --ramp 5 --warmup-seconds 30` (about 3 minutes).
It needs `--seconds` above 26 so every user reaches the audited requests.

Cheap HTTP/1.1, default size (1,000 users, 30 s), two cases:

    python3 benches/typescript/cheap.py --out OUT/cheap-full \
      --baseline $W/bt-bench-main/target/release/bt --baseline-revision ca63a402 \
      --binary $W/bt-bench-cand/target/release/bt \
      --server $W/bt-bench-cand/target/release/examples/bench_target \
      --pairs 1 --cases native saturation --startup-runs 2

Quick proof: `--users 100 --seconds 10 --pairs 1 --cases native saturation --saturation-requests 50000 --startup-runs 2 --cooldown 2`.
For a real measurement drop `--pairs 1`, `--cases` and `--startup-runs` (defaults: 5 pairs, four cases, 20 startup runs).

## Changes to the harness

1. `mixed.ts`: `newUserEachIteration:false` on the flow entry of the test (next to `pacing`).
   Without it `main`'s default of true creates a new user per iteration, so the audited user count
   and the local ports break.
2. `cheap.py`: `newUserEachIteration:false` on the flow entry of the generated plan, for all cases.

The key is accepted on the test's flow entry (`crates/bt-plan/src/model/workload.rs`) and also as a
flow option (`flow({name, newUserEachIteration:false}, ...)`). Nothing else needed changing: the
CLI flags (`--format json run --test --workers --insecure --quiet`) and the summary fields the
scripts read still exist.

## Caveats

- `ROOT` in the scripts is the benchmarks worktree. The recorded `gitHead`, `currentRevision`,
  `gitStatus`, `sourceHashes` and `source.tar.gz` therefore describe the benchmarks branch, not the
  built binaries. The binaries are identified by `binarySha256`. `--baseline-revision` is only
  checked to be a known commit and is recorded as given. Note the real revisions in the result document.
- The candidate was built with `-p bt-cli -p bt-engine` and the example targets (the documented
  command) and the baseline with `-p bt-cli` only. Checked afterwards: `cargo tree` gives tokio,
  hyper and hyper-util the same features with and without the example targets, because `bt-cli`
  already enables them. A `bt` built alone into a second target directory had the same size but
  a different checksum, so builds are not bit-for-bit reproducible across target directories and
  the checksum cannot settle it. For measured comparisons build both `bt` binaries with the same
  command (`cargo build --release --locked -p bt-cli`) and build the fixtures in a separate
  invocation.
- The 4,000-user mixed run completed without exhausting ephemeral ports on this Mac in this
  session, so no sysctl change was needed.
- Cleanup: the fixtures are started and stopped by the scripts. Nothing else is left running.
