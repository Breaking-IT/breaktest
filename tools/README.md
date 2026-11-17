# Tools

Helpers for the JMeter import. Projects are TypeScript (`breaktest.config.ts`); the importer
itself is `bt import-jmx`.

- `jmx_survey.py [directory]` counts which JMeter elements, functions and settings a directory of
  JMX files (plain or BreakTest ZIP) uses. It prints counts only: no file names or contents.
- `corpus.py DIRECTORY [--out FILE]` runs `bt import-jmx` and `bt check` over a directory of JMX
  files and prints the import scoreboard (counts only, so it can be committed). See
  `docs/corpus-scoreboard.md` for an old result. Build `bt` first
  (`cargo build --release -p bt-cli`); `--bt` names another binary.
- `jmx-translations/` holds the original Groovy sources (`*.groovy`) of the reviewed ticket loggers
  of the `stl_sample.jmx` fixture. They are the reference for porting such scripts by hand to
  TypeScript (the JavaScript translations written for the removed YAML script API were deleted on
  2026-11-17).

Removed on 2026-11-17 with the YAML plans, which they only made sense for:
`convert_breaktest_jmx.py` (a reviewed-subset converter of `stl_sample.jmx` that wrote `plan.yaml`;
`bt import-jmx` converts JMX files to TypeScript projects), `replay_converted_jmx.py` (replayed the
recorded responses against a converted `plan.yaml`), and `optimize_header_groups.py` with its test
(compacted YAML header sets; the recorder and the TypeScript emitter write header sets as constants).
They are in git history.
