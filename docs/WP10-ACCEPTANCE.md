> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# WP10 acceptance: agents repair an imported Demo plan (2026-11-11)

The "Done when" test from [PLAN-PARITY.md](PLAN-PARITY.md#wp10-ai-support) is: *with each of
Claude Code and Codex, starting from an imported Demo plan with one broken extractor and one
untranslated script, the agent gets it to validate without the user editing YAML, both with
Studio open and from the command line.*

**Result: all four runs pass.** Each agent reached a clean `bt validate` (1 user, 1 iteration,
97 requests, 0 failed). I re-checked every result with the CLI. No person edited YAML or
scripts. The runs also found an engine/importer parity bug (finding 1), and I fixed three
smaller problems in `bt-agent` along the way.

| Run | Agent | Wall time | Tool calls | Model turns | Final `bt validate` |
| --- | --- | --- | --- | --- | --- |
| Headless CLI | Claude Code 2.1.317 (claude-opus-5-5) | 8 m 46 s | 51 (49 MCP + 2 Read) | 52 turns, 38 responses, $3.88 | **pass**: 97 requests, 0 failed |
| Headless CLI | Codex 0.166.0 (gpt-6-astra, medium) | 1 m 26 s | 55 MCP + 3 shell reads | 17 code-mode rounds | **pass**: 97 requests, 0 failed |
| Studio chat panel | Claude Code 2.1.317 | 12 m 12 s | 49 (45 MCP + 4 Read) | 40 responses | **pass**: 97 requests, 0 failed |
| Studio chat panel | Codex 0.166.0 | 1 m 28 s | 44 MCP + 5 shell reads | 17 code-mode rounds | **pass**: 97 requests, 0 failed |

Each run was given one prompt and no follow-up. "Read" means Claude Code's read-only `Read`
tool (Studio context file, oversized tool results). The shell reads are Codex in its
read-only sandbox reading its own skill files. No plan or script was changed except through
`bt mcp`.

## Fixture

- Source: `~/jmeter/Demo/BenchMark_Rust.jmx`, one of the five Demo acceptance plans.
  `bt import-jmx --out import` gave 97 requests in 1 flow: 152 elements converted, 5 to
  review, 2 scripts to translate. `bt check` reported 0 errors and 0 warnings.
- **Untranslated scripts (two, from the importer).** These are the JSR223 PreProcessors on
  `/api/checkout/validate` (`log.info("Previous response body: " + prev...)`) and on
  `/api/payments` (Luhn credit-card generator, 48 lines of Groovy). Each `.js` placeholder
  calls `fail("script not translated yet: …")`.
- **Broken extractor (one, added on purpose).** The import has no broken extractor, so I
  changed `json_token` on `/api/payments` from `jsonpath: $.token` to `$.paymentToken` (plan
  line 943). This is the only difference between `import/` and `fixture/`. Validation then
  fails with ``extractor `json_token` found nothing: JSONPath `$.paymentToken` in the body``.
- Starting `bt validate`: exit 1 after 44 requests, with `script not translated yet:
  jsr223_preprocessor-cd599d7f.groovy`. This failure stops the user, so the broken extractor
  only shows up once the scripts are fixed.
- Before the runs, I fixed a scratch copy myself (scripts translated as `before` hooks,
  extractor untouched). That copy validates with 97/97, so the site and plan work.

Every run started from its own copy of `fixture/`. Files are under
`/tmp/bt-wp10-acceptance/`: `import/`, `fixture/`, `runs/<run>/` as each agent left it,
`runs/<run>.jsonl` (headless stream logs) and `runs/<run>.validate.txt` (my re-validation).
Agent session logs are in `~/.claude/projects/-private-tmp-bt-wp10-acceptance-runs-*/` and
`~/.codex/sessions/2026/11/11/rollout-2026-11-11T22-14-16-*` and `…T22-25-29-*`.

## How the runs were driven

All four got the same prompt. It asked the agent to make the plan validate with one user, one
iteration and zero failures, to translate untranslated Groovy with the script API
(`script_api`), and to change files only through the breaktest MCP tools. It also said that
"something else may be broken too", without naming the extractor.

- **Claude Code, headless:** `bt init-agent --allow-scripts runs/claude-cli`, then from that
  folder `claude -p … --mcp-config .mcp.json --strict-mcp-config --tools Read --allowedTools
  'mcp__breaktest__*' --output-format stream-json --verbose`.
- **Codex, headless:** `bt init-agent --allow-scripts runs/codex-cli` (it writes the guide;
  Codex does not read `.mcp.json`), then `codex exec --json --sandbox read-only -c
  mcp_servers.breaktest={command=…bt,args=["mcp","--root",…,"--allow-scripts"],
  default_tools_approval_mode="approve",…}`. These are the arguments `init-agent` prints,
  with the same approval setting Studio uses.
- **Studio (both agents):** a release Studio bundle built from this branch, opened with
  `runs/<run>/plan.yaml`. In the Chat panel I picked the agent, ticked **Allow this plan's
  scripts during validation**, pasted the prompt and pressed Send. After the agent finished,
  I saved the buffer (⌘S) and re-validated `plan.yaml` with the CLI.

The Studio bundle used a separate bundle identifier (`io.breaktest.studio.wp10acceptance`)
because two other Studio instances from other sessions were running. Picking Claude Code in
the agent dropdown was the only full-screen UI step. Codex had the user's own
`~/.codex/skills/breaktest-jmeter-repair` skill installed and read it in both Codex runs.
That skill gives a general repair workflow, not answers for this plan.

## What each agent changed

All four found and fixed the same three problems. They then found the before-hook ordering
problem (finding 1) from the wire request, not from a failure. The site accepts a literal
`${creditCardNumber}`, so a direct translation still "passes". Each repaired plan sends a real
generated Luhn number; I checked `cardNumber` in the `--events` output. My direct translation
in a `before` hook sends `${creditCardNumber}`.

| | Extractor fix | Card generator script | "Previous response" logger | Other edits |
| --- | --- | --- | --- | --- |
| Claude CLI | `$.paymentToken` → `$.token` | `scripts/…ecffe603.js` via `script_set`, tested with `script_run`. **Moved** from the `before` hook to a `script` step before `/api/payments`, with a YAML comment explaining why | `script_set`. Logs the outgoing request (`prev` does not exist in a `before` hook) | Set `keepOnError` temporarily to read the body, then back to `discard` |
| Codex CLI | `$.paymentToken` → `"$.token"` | `script_set`, tested with `script_run`. **Moved** to a `script` step before the request | **Moved** to an `after` hook on the previous request (`/api/cart/quote`), logging `response.body` | `/api/payments` left at `keepOnError` |
| Claude Studio | `$.paymentToken` → `$.token` | **Inline** `before` hook (`script_set` refused), which also writes the number into `request.body` | Inline `before` hook, logs the outgoing request | `/api/payments` left at `keepOnError` |
| Codex Studio | `$.paymentToken` → `"$.token"` | **Inline** `before` hook, which also writes the number into `request.body` | Inline `after` hook on the previous request | `/api/payments` left at `keepOnError` |

With Studio open, the old `scripts/*.js` placeholders stay on disk but nothing references them.
No agent marked a translation as reviewed.

## Evidence (Studio)

![Codex in the Studio chat panel](wp10-acceptance/codex-studio.png)

*Codex:* the chat summary (97 requests, zero failures, changes listed), Results showing the
agent's validation, the unsaved marker on `plan.yaml`, and "Updated by chat" in the status bar.

![Claude Code in the Studio chat panel](wp10-acceptance/claude-studio.png)

*Claude Code:* the chat summary, and the UI view of `/api/payments` with the inline
translated script. The Results panel shows "Validation ended (exit unknown) / Nothing ran"
because of finding 3, which is now fixed.

## Findings

1. **`before` hooks run after the request is rendered (open, parity bug).** In
   `crates/bt-engine/src/exec/request.rs`, `prepare()` fills in `${…}` before the request's
   `before` scripts run. A variable set in a hook does not reach the request it belongs to.
   In JMeter, a PreProcessor's variables do reach its sampler. The importer turns JSR223
   PreProcessors into `before` hooks, so any imported PreProcessor that sets a variable used
   by its own sampler silently sends the placeholder. All four agents found this. They worked
   around it by moving the script to a `script` step or by writing `request.body` from the
   hook. Fixing it means either rendering after `before` hooks in the engine, or emitting a
   preceding `script` step in the importer (inside a `group`, like the existing extractor
   default pattern), then re-running the corpus scoreboard. This is too large for this
   package, so it is left open.
2. **`bt init-agent` could not validate imported plans with scripts (fixed).** The `.mcp.json`
   it wrote started `bt mcp` without `--allow-scripts`. Any plan with a script placeholder
   then fails validation with "Script execution requires server --allow-scripts". It now
   takes `bt init-agent --allow-scripts` (opt-in, same trust warning). Test:
   `init_agent_adds_allow_scripts_only_when_asked`.
3. **Studio Results missed runs read through `response_search` (fixed).** `bt mcp` sent
   validation output to Studio only inside `run_status`. Claude Code read results with
   `response_search` and never polled again, so Studio showed "exit unknown / Nothing ran"
   for a finished run. `response_search` now refreshes and forwards the run state first.
   Covered in `studio_mcp_edits_acknowledge_live_buffer_and_relay_validation_output`.
4. **Temporary validation plans left behind (fixed).** Both chat CLIs end by killing `bt mcp`,
   so `Drop` never removed `.bt-validate-<pid>-<n>.yaml` next to the plan. At startup, and
   before each temporary write, `bt mcp` now removes such files whose process is gone. Test:
   `stale_validation_temporaries_of_dead_servers_are_removed`.
5. **`script_set` is refused while Studio has the plan open (open, documented).** Both Studio
   agents switched to inline scripts. This works, but the translation ends up in the plan
   instead of `scripts/`, and the placeholder files remain. The error message used to mention
   "proposals", which no longer exist; it now says to use `inline` or close Studio. Writing
   script files under Studio needs the script editor to reload or offer an undoable edit.
6. **Cost of whole-document preconditions (open).** Every edit sends the whole 67 KB plan as
   `expectedText`. Claude Code produced 72k output tokens in the headless run, mostly from
   repeating the document. Codex read 1.1–1.3 M input tokens per run, most of them cached.
   It also caused the "Document changed; reopen it before editing" retries in the Claude runs.
   A short revision token (a hash returned by `plan_open` and each edit) would remove this.
7. **Small UX notes.** The agent picker cannot be changed by background UI automation, since
   it is a native `<select>`; this does not affect people. Claude said validation in Studio
   takes about 50 s because of think times. I did not check this; CLI validation took about
   3 s.

## Verification

- Each saved run plan: `bt validate runs/<run>/plan.yaml` exit 0, 97 requests, 0 failed
  (`runs/<run>.validate.txt`). For the Studio runs, the saved file matched the last
  temporary validation plan byte for byte, so the agent's final validation ran on this text.
- With the three fixes: `cargo test --workspace --exclude bt-studio --no-fail-fast` passes
  all 218 tests in 37 test binaries, and `cargo check -p bt-studio` is clean. The headless
  runs used a `bt` build that already had the `init-agent --allow-scripts` fix. The
  `response_search`, stale-temporary and message fixes came after the runs, so the runs show
  the behaviour from before those fixes.
