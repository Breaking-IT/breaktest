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
