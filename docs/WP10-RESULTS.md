> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# WP10 agent interface — 2026-11-11

> The original Ask AI launcher and proposal review described below have been replaced
> by [attached agent chat](AGENT-CHAT.md), with direct live-buffer edits and unsaved validation.

Base: `5be1110`. Branch: `codex/wp10-agent`. WP6/WP7 were being implemented separately.

## Implemented

`bt mcp --root /absolute/plan/folder` serves MCP over newline-delimited stdio JSON-RPC,
negotiating protocol `2025-06-18`. It advertises 29 working tools: plan opening, outline,
checks/search, scalar and block edits, exact text patches, Studio proposal status,
validation and validation from a top-level step, stopping/status, response search,
reviewed correlation application and JSON token suggestions, HAR/JMX import, script
read/write/probes, and schema/function/feature/script references. `--allow-load` adds
`run_start`; `--allow-scripts` permits trusted scripts in validation or script probes.
Neither option is enabled by default. Script execution is **not an OS sandbox**.

Projects (a folder with `breaktest.yaml`, flows in `flows/`, shared blocks in `shared/`; since
then the manifest names them with `include`, see PLAN-FORMAT-V3.md):
`plan_open` takes the folder and lists its files; the node, patch, search and correlation
tools take `file` to work on one of them, with paths inside that file; `file_create` and
`file_delete` add and remove flow and shared block files. Checks, file-reference preflight
and validation cover the whole project as Studio shows it, unsaved text included;
validation runs it as one temporary plan file in the project folder, and run events carry
`sourceFile`/`sourceFilePath` for steps written in flow and shared files. With Studio open,
the file in its editor is edited live; other files are saved and Studio reloads them, unless
Studio holds unsaved text for them.

`bt guide` explains the workflow. `bt init-agent [folder]` creates AGENTS.md, CLAUDE.md
and Claude-compatible .mcp.json, refusing existing files; other clients can use the
printed command/arguments. `--allow-scripts` adds that flag to the configured server, which
imported plans with script placeholders need in order to validate. Global `--format json` preserves JSON check/schema output,
returns structured guide/import summaries, and selects execution JSON events.

File tools canonicalize paths, reject traversal and outside-root symlinks, and preflight
**typed** include/CSV/script/body/upload/certificate references before engine loading.
Checks do not mistake JSON request-body keys for file paths. Changes require exact
`expectedText`; file writes use an atomic replacement. Document edits splice selected
ranges instead of serializing the whole plan, preserving unrelated comments and text.

Validation uses the existing engine process and returns its wire request/response,
assertion failures and logs. A watchdog terminates children without requiring client
polling. Defaults: 30 seconds (5 for script probes), maximum 120 seconds. Capture is
bounded to 2,000 events and 4 MiB; request frames are at most 16 MiB, files 8 MiB.
Reader completion is tracked before reporting finished. Child processes are reaped on
stop and server shutdown. No-scenario plans get a temporary one-iteration scenario;
`validate_from` uses a temporary selected-flow suffix and restores original source
indexes in returned events. It starts a fresh user: skipped requests do not supply
variables/cookies. Temporary plans are removed when the run is replaced or server closes.

`script_run` executes a JavaScript file against supplied response headers/body/status
and variables in a watchdog-controlled child, returning updated variables and errors.
Correlation suggestions only propose JSON response strings reused by later requests;
application requires explicit source, extractor, variable and target field paths.

Studio publishes its live buffer, selected node, diagnostics and validation on an
authenticated loopback bridge. Its discovery token/context/log files are private and
Git-ignored. Agent edits appear as before/after proposals with accept/reject, stale-buffer
protection and undo. Accepted proposals change the buffer; saving remains explicit.
Ask AI discovers Codex/Claude and injects BreakTest MCP configuration using Studio's
resolved engine binary. Codex runs with a read-only workspace sandbox; Claude's direct
tools are restricted to Read alongside BreakTest MCP. Both are told to edit through MCP. The unchecked-by-default trusted-script checkbox
explicitly enables `--allow-scripts` for that agent session.
Normal exit removes only this Studio instance's token-owned discovery file.

## Evidence

- `cargo test -p bt-agent -p bt-cli`: agent protocol/document/security/runtime tests and
  existing CLI tests pass. Agent coverage includes full-node moves/removals, Unicode and
  block scalars, malformed JSON/params/IDs, handshake/notification handling, stale edits,
  traversal and symlinks, recursive include confinement, script opt-in for includes,
  watchdog termination without polling, cancellation, HAR/JMX boundaries, correlations,
  and validation suffix/source-index handling.
- Independent real CLI MCP smoke: initialize → open/outline → comment-preserving edit →
  reject stale edit → check → local HTTP validation → response search → traversal refusal
  → clean EOF. Separate script probe extracts `abc` from supplied JSON into variables.
- Studio: `cargo check -p bt-studio`, six bridge tests, `pnpm check` and frontend tests pass.
  Bridge tests cover authentication, proposals/conflicts, launch argument construction,
  private runtime files and owned discovery cleanup.
- Protocol reviewed against the official MCP 2025-06-18 lifecycle, stdio transport and
  tools specification. Full-repository/corpus/performance evidence belongs to integration.

## Boundaries and remaining acceptance

- WP7 translation cache/pending-translation tools are not advertised until their contracts
  exist. WP8 added `import_curl` (files named with `@file` are not read) and rule matches,
  with their extractor, in `correlation_suggest`. The bundled script declarations reflect the baseline
  engine; replace them with WP6's actual `bt.d.ts` on integration.
- JMX agent import accepts plain XML only. It rejects absolute file references before
  conversion, does not read relative external assets, and reports missing files. ZIP
  archives require the CLI until archive reads expose bounds. HAR/JMX output must use a
  new folder; previews do not write.
- Scalar `node_set` edits existing fields. Structural operations require block YAML;
  `node_move` currently supports siblings. Exact `plan_patch` handles other layouts.
- Script file writes while Studio is connected are rejected because the script editor
  does not yet support proposed file edits. Save accepted plan edits before validation.
- Bridge privacy support is Unix-only; Windows reports unavailable. Ask AI launch adapters
  for Gemini/Pi/OpenCode and client-specific persisted setup for all named agents remain.
- Validation exposes current engine events; per-step extracted-variable snapshots require
  engine event support. Script probes do return resulting variables.
- The full acceptance exercise passed on 2026-11-11. Claude Code and Codex each repaired an
  imported `BenchMark_Rust` plan (one broken extractor, two untranslated scripts) to a clean
  validation, both headless and through the Studio chat panel, with no YAML edited by hand.
  See [WP10-ACCEPTANCE.md](WP10-ACCEPTANCE.md). Still open from those runs: the engine renders
  a request before its `before` hooks run (a JMeter PreProcessor parity bug), `script_set` is
  refused while Studio has the plan open, and every edit sends the whole document as its
  precondition.
