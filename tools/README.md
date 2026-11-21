# Tools

Helpers for the JMeter import. Projects are TypeScript (`breaktest.config.ts`); the importer
itself is `bt import-jmx`.

- `jmx_survey.py [directory]` counts which JMeter elements, functions and settings a directory of
  JMX files (plain or BreakTest ZIP) uses. It prints counts only: no file names or contents.
- `corpus.py DIRECTORY [--out FILE]` runs `bt import-jmx` and `bt check` over a directory of JMX
  files and prints the import scoreboard (counts only, so it can be committed). See
  `docs/corpus-scoreboard.md` for an old result. Build `bt` first
  (`cargo build --release -p bt-cli`); `--bt` names another binary.
- `jmx-translations/` contains synthetic Groovy examples for reading JSON and HTML from a previous
  response. Use them to practice porting JMeter script hooks to TypeScript.

Removed on 2026-11-17 with the YAML plans, which they only made sense for:
`convert_breaktest_jmx.py` (a reviewed-subset converter of a private JMX fixture that wrote `plan.yaml`;
`bt import-jmx` converts JMX files to TypeScript projects), `replay_converted_jmx.py` (replayed the
recorded responses against a converted `plan.yaml`), and `optimize_header_groups.py` with its test
(compacted YAML header sets; the recorder and the TypeScript emitter write header sets as constants).
They are in git history.

## Lean Cargo worktrees

On macOS or Linux with Git, Cargo, Python 3 and `sccache` installed, run
`python3 tools/setup_worktree_cache.py` once per clone. Existing and new
worktrees then use ordinary `cargo build` and `cargo test`. Each keeps its own
`target/`, including the `bt` binary Studio looks up there. They reuse matching
compiler results from the machine's sccache. Use `sccache --show-stats` to see hits.

The setup installs cargo-autoprune 0.1.2 into the common Git directory. It prunes
obsolete build variants after builds and targets 12 GiB per build profile.
Builds can temporarily exceed that budget. Evicted crates may need to be
rebuilt. Incremental compilation is disabled to save space. To inspect a
worktree, run `"$(git rev-parse --path-format=absolute --git-common-dir)/breaktest-cache/bin/cargo-autoprune" status target`.

The repository-local post-checkout hook copies the defaults into each worktree.
You can edit its local `.cargo/config.toml` independently. The installer keeps
existing Cargo configs and stops if another post-checkout hook is installed.
