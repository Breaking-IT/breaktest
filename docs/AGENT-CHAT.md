# Attached agent chat

Studio's **Chat** panel replaces the Ask AI popup. Choose an installed coding agent,
send a message and continue the conversation beside the editor. The installed CLI
handles authentication and model access.
Chat is available on the Design, Run and Results tabs. It is one panel: the same chat tabs and
conversations on each Studio tab. Whether it is open is remembered per Studio tab: open on
Design, closed on Run and Results until you open it there.
Replies and tool activity appear as the CLI produces them. Replies render Markdown,
including headings, emphasis, lists, links, tables and fenced code blocks. Raw HTML
is displayed as text and remote images are not loaded. **Stop** terminates the
active CLI process group; **+** opens another chat in a tab of its own.

## Working with replies

The context line follows the active Studio tab, including the selected file or
element, run, comparison and zoom range. It shows the current view, even when
reading an earlier answer. Hover for the full context and run IDs.

- Click a Studio reference to open a project file at a line, a flow, test,
  profile, validation sample, saved run or comparison. Transaction links open
  the response-time chart. Error links show the latest errors or the most
  recent matching sample in that list. A validation link checks the sample
  index and name against the current validation. Changed files are clickable too.
- Expand the tool count to review progress after a turn finishes. Follow-up
  messages sent during the turn and permission refusals keep the details open.
- **Copy reply** copies Markdown. **Copy code** copies just the code and
  **Copy table** copies tab-separated cells for pasting into a spreadsheet.
- **View changes** next to **Undo this turn** opens a local, read-only diff.
  Choose a file to see its additions and removals, or switch to **Side by side**.
  The comparison uses the before and after snapshots of that turn, so later
  edits do not affect it. No prompt or file contents are sent to the agent.
  Reviews are available while Studio retains the undo backup for the turn.
  Restarting Studio or undoing the turn discards that backup. Binary files,
  non-UTF-8 files and files over 1 MiB per version cannot be previewed.

## Inline visuals

Agents can include a chart or diagram when it helps explain a result. For example,
ask “Compare the baseline and current response times in a bar chart.” Studio draws
the visual locally from the reply, including when you reopen a conversation.
The agent chooses the numbers, so check them against the run before acting on them.

A `bt-chart` fence contains JSON. This example uses illustrative values.

```bt-chart
{"type":"bar","title":"Mean latency (ms)","labels":["Login","Cart"],"series":[{"name":"Baseline","values":[12,15]},{"name":"Current","values":[72,75]}]}
```

Use `bar` for groups or `line` for evenly spaced samples. Each of 1–4 series needs
one finite, nonnegative number per label, with up to 24 labels. Line charts need
at least two samples. Expand **View values** to see the individual measurements.

A `bt-image` fence contains a standalone SVG with the SVG namespace, a `viewBox`
and a short `title` for alternative text. Use simple shapes and text with an
explicit background. Studio displays it as an isolated image. Scripts, linked
resources and embedded HTML are unsupported. Invalid or oversized blocks (over
16,384 UTF-16 code units) fall back to code. Ordinary SVG code fences stay code.

## What Ask Agent sends

Ask Agent includes excerpts of the current editor contents, including unsaved edits.
Password controls hide their displayed value, but source excerpts can still contain
literal passwords, tokens, or other configuration values. Review the source before
sending. The element excerpt is limited to 5,600 UTF-16 code units. Code mode includes
up to 5,000 for the line or selection plus up to 3,200 for context. These are text
limits, so the byte count depends on the characters.

## Ask about code

In Design → Code, right-click a line or selection and choose **Ask Agent…**, or press
⌘J / Ctrl+J. Type a question under the code and press Enter to send it, or Escape to
dismiss it. Studio includes the file, line number or range, selected text or current
line, and up to two nearby lines on either side. Long excerpts are shortened.
The answer appears in the active Chat tab. The usual queue and follow-up rules apply,
and any draft or screenshot in the chat composer stays there.

## Ask about a plan element

Right-click an element in the Plan Explorer or its inspector in Design → UI and
choose **Ask Agent…**, or press ⌘J / Ctrl+J with the element focused. Use the same
shortcut in a field to include its label and displayed value.
Shift-right-click keeps the usual context menu. The prompt shows the element and
its source location. Expand the location to review the context before sending.
It can include literal values from the source, the parent flow, and the latest
validation status and timing for a request. Press Enter to send to the active chat
or Escape to dismiss.

## Tabs

A project can have several chats at once, each in a tab at the top of the panel. Every tab is
a conversation of its own: its own agent process and CLI session, transcript, model choice,
turn timer, queued messages, folded tool calls and permission requests. Tabs work at the same
time; a tab that is not shown keeps working, queueing and asking.

- **+** (⌘T / Ctrl+T) opens a new, empty chat beside the one shown, with that tab's agent and
  model. The agent of a tab can be changed until its first message; after that the
  conversation stays with its agent, so another agent gets a new tab.
- The strip shows a spinner on a tab whose agent works, **!** on one that waits for your answer
  to a permission request, and a dot (and a bold name) on one whose turn finished while you
  looked at another tab.
- A tab is named after its first message; double-click its name (or press F2 on it) to rename
  it, and clear the name to go back to the automatic one.
- **×** (⌘W / Ctrl+W) closes a tab. Closing one whose agent works or waits for an answer asks
  first, then stops that agent. A closed chat with messages is kept: **Closed** in the strip
  lists the last 30 to reopen. A chat without a message is forgotten.
- Ctrl+Tab and Ctrl+Shift+Tab (or ⌘⇧] and ⌘⇧[) show the next and previous tab; ← and → move
  between tabs in the strip. The shortcuts work while the chat panel has the keys.
- At most 20 tabs are open at once.

Studio's own state is shared by the tabs: each turn's context (the open file, the selection,
the last validation, the Studio tab you look at and the run shown there) is what Studio shows
when that turn starts, and the agents of every tab
can read Studio's validation and ask Studio to act. Studio does one action for the chat at a
time; an action from another tab waits up to 4 s for the one under way.

Agents in two tabs edit the same project folder. Each turn still lists the files that changed
while it ran, but when another tab's turn worked on the project at the same time, those files
may hold that turn's edits too, so **Undo this turn** is not offered for it (the turn says
why). Undo is unavailable while any chat of the project is working.

## Setup and behavior

- Install and sign in to a supported CLI on your PATH. Codex (`codex`), Claude Code
  (`claude`) and GitHub Copilot CLI (`copilot`) receive the BreakTest MCP server for each turn.
  OpenCode (`opencode`), Cursor CLI (`cursor-agent` or `agent`) and Antigravity CLI (headless
  `agy`) use the engine's `guide`, `check` and `validate` commands;
  Pi (`pi`) gets no shell in Standard (see [Permissions](#permissions)).
  Copilot returns reply text. Tool activity is displayed for providers that emit tool events.
- Build the `bt` engine or set `BT_BIN` to its executable. The existing packaged /
  development engine selection also applies to chat.
- Open a TypeScript project (a folder with `breaktest.config.ts`, or a single `.ts` project
  file).
- **The agent edits the project's files itself.** TypeScript is code, so the agent reads,
  searches and edits `breaktest.config.ts`, `flows/*.ts`, shared modules and data files with
  its own file tools; the BreakTest MCP server has no edit tools for it. Studio saves every
  open file before each turn and reloads the files the agent changes, so the files on disk are
  the current ones. Text typed in the editor while a turn runs is not on disk; validation then
  uses the files as saved and the MCP reply says which files differ (`unsavedInStudio`).
- Simple questions get direct replies. Formatting edits only need the relevant source. The guide is available for API questions.
- **Check and validate.** The agent is told to check and validate what it changed and read the
  result before it replies, to say what it ran and what not, and never to ask you to paste log
  lines or errors (`plan_check` and `validate` over MCP, or `bt check <config> --format json` and
  `bt validate <config> --format json [--test T]` in a shell). `run_status` (and `validate` with
  `wait`) reports what happened, within about 24 KB: the outcome and counts; every error with its
  cause — a script error with its message, flow, transaction and the file, line and code it was
  thrown at; a failed transaction with its error and, for a browser step, the page's URL, title
  and visible text and a screenshot written to `.bt/validation/<index>.jpg` (emptied when the next
  validation starts; never image bytes in the answer); a failed request with method, URL, status,
  error and time, and for the first three their headers and a body excerpt; each transaction
  with its request count and duration, and for a browser transaction its `page` (main-thread
  time split into script, layout and style, the blocking time and count of its long frames with
  the worst one's cause, and the first page's elements, nodes, listeners and heap in MB); the engine log, its error lines always kept. It then
  drills down with `run_event` (one request or transaction in full: headers, bodies in windows,
  the user's variables), `run_events {transaction}` (that transaction's requests as a text
  waterfall), `run_log {level}` (the whole log, paged), `response_search` (where a value first
  appeared and where it was sent back), and compares the run with the recording
  (`recorded_compare`, `recorded_get`; `recorded/<id>.json` is linked to a request by its `id`,
  see [RECORDED-STORE.md](RECORDED-STORE.md)). `bt guide` prints the same guide and the
  `breaktest` API declarations that the MCP `guide` tool gives.
- **The validation Studio shows.** When you validated in Studio and ask the chat why it failed,
  `run_status` reads that run over the bridge (when the agent has not run one in this turn;
  `source: "studio"` asks for it explicitly; `run_events`, `run_event`, `run_log` and
  `response_search` take the same `source`). Studio's snapshot holds its last 100 results and
  every failure before them (up to 100), the page stats of its last 300 browser transactions
  (first page only) and its 200 long frames with the most blocking time (longest script only),
  its last 100 log lines and the error lines before them,
  the summary and the exit code. Transactions with a retained image include arguments for
  `run_screenshot` in both `run_status` and `run_events`. Calling it returns that image as MCP
  image content for visual inspection, including for a passed transaction. Agents
  without the MCP server (Cursor, Antigravity, Pi) see only the summary in the turn's
  context file.
- **Asking Studio to act.** Five MCP tools (with `studio_view`, which only reads, see below) ask Studio itself, over the bridge (method `action`;
  Studio's main window does it and answers, one request at a time):
  - `studio_open {flow | test | profile | file (line) | result}` selects it as a click would: the
    explorer node, the file in the editor at the line, or a result of the validation shown (its
    index as `run_events` lists it with `source: "studio"`). An unknown name is answered with the
    list of what exists. No window comes to the front; the floating validation panel is hidden
    to show the explorer and editor.
  - `studio_validate {flow?, parallel?, headed?, thinkTime?, viewport?, wait?}` starts Studio's own
    validation as Validate does (unsaved text is saved first; the project's errors, a run under
    way or missing browser support are the reply's error, without the Browser support notice).
    The options apply to that run only: the validation window's settings and target stay. It
    answers once the run has started (`{started, run}`); `wait: true` follows it for up to 60 s and
    returns `run_status`'s report. The reading tools then read Studio's validation.
  - `studio_save_http {flow?, preview?, flowId?, options?}` saves a browser flow of the validation
    shown as an HTTP flow, as "Save as HTTP flow…" and the import wizard do, with the wizard's
    defaults and the options given (hosts, base URL, delay, correlation `skip`/`include` ids…),
    without opening the wizard; the project is read again and the new flow selected. `preview`
    changes nothing and answers with the flows that can be saved, the HAR's hosts and inputs,
    the options and the correlation proposals. A validation the chat ran with `validate` cannot be
    saved (it has no input data): `studio_validate` it.
  - `studio_run {test, name?, description?}` starts the load test `test` as the Start test button
    does (unsaved text is saved first), on the Run tab, saved in `results/`; `name` and
    `description` label the saved run. An unknown test is answered with the list of tests; the
    project's errors, a run or validation already under way and missing browser support are the
    reply's error. It answers once the run has started (`{started, test, name, state}`).
  - `studio_stop {force?}` stops what runs in Studio: a load run (whoever started it) or a
    validation Studio started. Without `force` a load run drains its iterations and saves its
    results; `force: true` ends it at once, as Force stop does, and its saved run may be
    incomplete. It is an error when nothing runs in Studio.
  Nothing the chat gets holds a secret: the inputs a validation keeps go only into the HAR,
  where the converter replaces each secret by a token, and a secret's proposal comes without its
  value. Studio has 5 s to answer `open` and `view`, 15 s to start a validation or a load run,
  10 s to stop one and 120 s for a save.
- **Runs and results.** On the Run and Results tabs the chat works with what the user sees there.
  The turn's context file has `view`: the Studio tab (`design`, `run` or `results`), the load run
  on Run (state, name, test, id), and on Results what is open (the list, a saved run, a
  comparison of two, with the time range zoomed to). The MCP agents also get:
  - `studio_view` (bridge action `view`, read-only): what Studio shows right now. On Run, the
    live run's state, users, totals, statistics per transaction and request, a short timeline,
    the latest errors, thresholds and the log tail; on Results, the saved runs as listed, or the
    saved run or comparison open and the range zoomed to. A live run is read this way, through
    Studio: its data is not sealed on disk until it ends. `wait` (seconds, 1 to 50) is the
    tool's own and is not sent to Studio: while a load run is going (`view.run.state` is
    `running` or `stopping`) the answer comes when it ends or after that long, so the agent can
    follow a run without polling in a tight loop; with no run going it answers at once.
  - Saved runs are read from the project's `results/` on disk (the store `bt results` reads),
    within about 24 KB per answer, times in seconds from the run start:
    `results_list {test?, limit?}` (latest first: status, start, duration, users, request totals,
    failed thresholds); `result_show {id, from?, to?}` (the record, thresholds and the final
    statistics per transaction and request, or those of a window); `result_chart {id, from?, to?,
    series?}` (at most about 60 intervals: users, requests/s, errors/s, average and maximum
    times, error types, and one series' numbers, to find a spike or error burst and then zoom);
    `result_errors {id, from?, to?, types?, limit?}` (counts by error type and the latest error
    details, grouped, with arguments for `result_screenshot` to inspect a retained image); `result_log {id, level?, from?, limit?}` (the run's
    log, paged); `result_notes {id}` (the notes pinned to the run's graphs). An unknown id is
    answered with the latest ids; a run still going is referred to `studio_view`.
  - `studio_open {run}` opens a saved run on the Results tab, `studio_open {compare: [a, b]}`
    the comparison of two (the first is Test A), `studio_open {section}` switches the tab.
  - When a load run ends and is saved while the Run tab is shown, Studio opens its result on the
    Results tab, with the chat still beside it.
  Cursor and Antigravity read saved runs with `bt results --format json` and
  `bt results show <id> [--from s --to s] --format json`. The MCP agents can start a load test
  in Studio with `studio_run`, follow it with `studio_view {wait}`, and stop it with
  `studio_stop`, also a run the user started. No confirmation is asked: the run shows on the Run
  tab with its Stop button. They are told to start one only when the request calls for a load
  test (`validate` checks a change); the others are told the user starts load tests on the Run
  tab. `bt run` in a shell stays refused.
- **Context.** Each turn tells the agent which Studio tab the user looks at and what it shows
  (the context file's `view`), that the project, its targets and credentials are your
  own test setup, supplied for testing, and that running its validations against the configured
  targets is the purpose of the tool; and that a converted script keeps the literal values it
  had (credentials included) unless you ask for profile variables, which then get the script's
  values.
- Load tests go through Studio: the MCP agents are told to start one with `studio_run` only when
  the user's request calls for it and never to run `bt run` in a shell; the other agents are
  told not to start load tests. The MCP server's own `run_start` stays disabled in the chat's
  configuration. MCP `run_status` shares captured output with Studio's Results panel.
- Conversations are scoped by project and tab and resume the exact CLI session.
  Closing the panel keeps the conversations (and their agents keep working); switching
  projects stops active work. Under `.bt/chats/<project file>/`, `index.json` lists the
  project's chats (id, title, agent, created and updated times), which are open as tabs in
  which order, and which tab was shown last; `<chat id>.json` holds a chat's last 100 messages
  and its exact CLI session ID. Both are written with private file permissions and atomic
  replacement. Reopen the project after restarting Studio and its tabs come back as they were.
  Interrupted replies appear as stopped; they are not automatically rerun. The CLI's own
  session history must still be available.
  If you copy or move the project directory and keep the project filename, Studio restores
  the tabs and transcripts. The next message in each copied chat starts a fresh CLI session,
  so include any context the agent needs. To start with an empty chat list, exclude
  `.bt/chats/` when copying the project.
  Studio before tabs kept one chat per provider in `<provider>.json`; the first time the
  project is opened, each of those becomes a tab of its own (the most recently used one shown)
  and the old file is removed once the new one is saved. A file that cannot be read stays where
  it is.
- Browser preview (`pnpm dev` in a browser) shows the panel but cannot launch local CLIs.
  The authenticated Studio bridge currently requires Unix file permissions.
- CLI authentication, quota and execution errors appear in the conversation.
  There is no approval popup for individual edits. Use version control for a
  lasting record of changes beyond the temporary turn backups. In Standard, Claude Code asks in the chat
  before a command Studio's rules do not cover (see [Claude Code permissions](#claude-code-permissions)).

Codex uses `exec --json` and an explicit session ID with `resume`, in Standard with a writable sandbox for
the project folder and network access (validation reaches the target host). Claude Code uses
print mode with `stream-json` in both directions (the message comes on stdin), partial messages
and an explicit `--resume` ID. In Standard its tools are Read, Glob, Grep, Edit, Write and Bash, with edits
confined to the project folder, and every call its rules do not settle comes to Studio, which
allows it, refuses it or asks you. Both receive an explicit MCP configuration
(`bt mcp --root <project> --project <config>`). Studio registers its local server with Codex as
`breaktest_studio` and approves its tools for this workflow. This keeps it separate from a
`breaktest` server you may have configured in `~/.codex/config.toml`.

## Choosing a model

Open the gear icon in the chat header for the active tab’s settings. **Model** chooses the model the CLI is asked to use; for Codex,
**Effort** chooses its reasoning effort. **Default** (the initial choice) passes no model flag,
so the CLI uses its own configured model (shown as the hint of Default when Studio can read
it); Codex's Default effort is `low`, as before. **Other…** takes a model name the list does
not have: letters, digits and `._-/:@+[]=,~#`, at most 200 characters, not starting with `-`
(it becomes one process argument). Opening **Model** refreshes the list. Type part of a model ID or display name to
filter it, then click a match or use the arrow keys and Enter. **Refresh list** retries the lookup. The choice is disabled while a turn runs and applies from the
next turn, in a continued conversation too: every CLI below takes the model per run, so the
session is kept. The model that answered is still shown on each reply.

Each tab has its own choice; a new tab starts with the choice of the tab it was opened from.
The last choice made is also kept per agent in this machine's Studio settings
(`localStorage`, next to the chosen agent), not in `.bt/chats/`, and a tab opened after a
restart starts from it: which models exist depends on the CLI installed and signed in here,
and the project folder may be shared. **Translate** on an imported script uses the
same choice for its agent.

| Agent | List from | Flag |
|---|---|---|
| Codex | `model` in `$CODEX_HOME/config.toml` (or `~/.codex`), then `codex debug models` on refresh, falling back to `models_cache.json` (entries with `visibility: "list"`; their efforts) | `-c model="…"`, `--effort …` (falls back to `-c model_reasoning_effort="…"` if `codex exec --help` does not list the flag) |
| Claude Code | `model` in `~/.claude/settings.json` (or `$CLAUDE_CONFIG_DIR`), then the aliases its help names: `fable`, `opus`, `sonnet` | `--model` |
| Pi | `defaultProvider`/`defaultModel` and `enabledModels` (without wildcards) in `~/.pi/agent/settings.json` (or `$PI_CODING_AGENT_DIR`), then `pi --list-models` (offline for the initial lookup) | `--model provider/id` |
| OpenCode | `model` in `~/.config/opencode/opencode.json`, then `opencode models --standalone` (`opencode models --refresh` on refresh for 1.x) | `--model provider/model` (`#variant` allowed) |
| Cursor CLI | `model.modelId` in `~/.cursor/cli-config.json`, then `cursor-agent --list-models` | `--model` |
| Copilot CLI | `model` in `~/.copilot/config.json` (or `$COPILOT_HOME`) only | `--model` |
| Antigravity CLI | none: its CLI documents no model option | none (Default only) |

A list command runs in an empty temporary folder, for at most 8 s and 2 MiB of output; its
error output is never read or shown (it can name the account), so a failure only says the list
could not be loaded, and Default and Other… still work. No list command runs a model turn.
Flags were checked against `--help` of Codex CLI 0.169.0, Claude Code 2.1.330, Pi 1.5.2,
OpenCode 2.4.2 and Cursor CLI 2026.08.11; Copilot's `--model` and config file are taken from
the JMeter fork, unverified (not installed here).

## Permissions

Choose **Tool access** in Chat settings for any provider. New chats start in **Standard**.
Studio remembers the choice locally for each chat and provider, applies it on the next turn
(including resumed sessions), and shows **Full access** in the header when active.

**Full** allows automatic shell commands and access outside the project. Codex bypasses
approvals and sandboxing, Cursor disables its sandbox and uses `--force`, Antigravity uses
`--dangerously-skip-permissions`, Copilot uses `--allow-all`, and Pi gets its default tools
including Bash. Claude Code and OpenCode use the modes described below.

With the default access level, every agent runs in the project folder (its working directory, and its workspace where the CLI
has one), with no blanket approval flag (`--yolo`, `--force`, `--auto`, bypass or `dangerously`
modes). Only Claude Code stops to ask, in the chat ([below](#claude-code-permissions)); the
others refuse what they may not do. The aim is Claude Code's and Codex's confinement: edits
only inside the project folder, and in the shell the engine's commands plus what Studio can
confine or you approve (Codex: any command, but in its sandbox). Where a CLI cannot be confined that way, the chat panel says so
under the chat's header line, and beside the agent picker in Chat settings.

| Agent | Edits | Shell | Network | How |
|---|---|---|---|---|
| Codex | project folder (sandbox) | any command, in the sandbox | yes, in the sandbox (validation) | `--sandbox workspace-write`, `network_access=true` |
| Claude Code | project folder | the engine's commands, scripts in the project, `sed -i` substitutions; anything else after you approve it | through `bt validate`; `curl`, `wget`, `ssh` and the like refused | `--allowedTools`, `--disallowedTools`, `acceptEdits`, `--permission-prompt-tool stdio` (below) |
| Copilot CLI | working directory | none | none (BreakTest MCP only) | `--allow-tool=write`, `--allow-tool=breaktest` |
| OpenCode | project file tools and Python scripts in `.bt/scratch` | `pwd`, `ls`, `cat`, `head`, `tail`, `grep`, `wc`, `python3` or `python` for a script in `.bt/scratch`, and the engine’s guide, check, validate and import commands | through a scratch script or `bt validate` | Studio passes the shell command rules and denies `external_directory` |
| Cursor CLI | workspace | Cursor's own allowlist, in its sandbox | as Cursor's sandbox settings allow | `--sandbox enabled --workspace <project>`, no `--force` |
| Pi | **not confined** | none | none | `--tools read,grep,find,ls,edit,write` |
| Antigravity CLI | its own settings | terminal sandbox | permitted domains | `--sandbox` |

Reading is not confined for Codex (its sandbox reads the whole disk), Claude Code (`Read`,
`Glob` and `Grep` without a path), Pi or Antigravity; OpenCode’s file tools and Copilot keep reads
in the project. OpenCode checks shell commands with its own permission scanner. A Python script the agent writes into `.bt/scratch` runs with the Studio process’s filesystem and network access; `python3 -c` and scripts elsewhere are refused. Cursor’s reads follow its own permissions.

Limits of Standard access

- **Pi** has no permission prompts, path rules or sandbox. Its shell would be unrestricted, so
  Studio leaves it out in Standard; Pi therefore cannot run `bt check` or `bt validate` (it asks you to
  validate in Studio). Its read, edit and write tools accept any path.
- **Cursor CLI** without `--force` runs only the commands allowed in its own permissions
  (`~/.cursor/cli-config.json`); its sandbox confines them to the workspace and blocks network
  hosts not allowed in `~/.cursor/sandbox.json`, so validation reaches the target host only if
  that file allows it.
- **Antigravity CLI** uses the terminal sandbox in Standard. Its file permissions depend on the CLI settings.
- **Copilot CLI** keeps its built-in GitHub MCP server.

Flags were checked against `--help` of Pi 1.5.2, OpenCode 1.19.5 (`OPENCODE_PERMISSION` in its
configuration loader) and Cursor CLI 2026.08.11. Full access flags for
[Copilot CLI](https://docs.github.com/en/copilot/how-tos/copilot-cli/use-copilot-cli/allowing-tools)
and [Antigravity CLI](https://antigravity.google/docs/cli/headless/) follow their headless CLI documentation.

Studio’s New Project command and `bt init` create a short `AGENTS.md` for shared project conventions. Studio chat follows the current request and applies project instructions ahead of conflicting Studio workflow and authoring defaults. Tool permissions still apply. The agent can record a new convention when the user establishes it for future work. Studio keeps its own defaults in the chat prompt.

OpenCode’s **Tool access** setting applies from the next turn and is remembered for that chat on this machine. New chats start at **Standard**, with the command rules above. **Full** allows all available OpenCode tools, arbitrary shell commands and access outside the project. In **Standard**, Python runs only a script in `.bt/scratch`, and such a script still runs with your account’s permissions. A chat set to **Full** shows that in its header line.

For OpenCode, **Max steps** in Chat settings overrides the primary profile’s model-step allowance for each new turn, including turns in a resumed chat. Enter a positive integer for longer work. Clear the field to use OpenCode’s configured allowance. OpenCode uses its final step for a text summary. Studio remembers the selection on this machine.

Outside Studio, `bt init-agent <project>` preserves existing project guidance and adds agent setup files and a
Claude-compatible MCP entry, and `bt mcp --root <project>` serves the tools over stdio.

### Claude Code permissions

Claude Code chats start with **Standard** tool access. Standard remembers approvals saved with **Always allow for this project**. Select **Full** in Chat settings to run Claude Code in `bypassPermissions` mode, including shell commands and access outside the project. Studio remembers the choice per chat on this machine and applies it on the next turn.

In Standard, Claude Code runs in `acceptEdits` mode with `--permission-prompt-tool stdio`. Claude Code
itself applies the allow and deny rules Studio passes, and allows file edits and file commands
(`mkdir`, `rm`, `cp`, `mv`, `touch`) inside the project. Every other tool call comes to Studio as a
permission request, and Studio:

- **refuses** anything outside the project folder (an Edit or Write there, or a command
  Claude Code finds a path outside the project in) and background commands
  (`run_in_background`; `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS` also takes them away);
- **allows** `node <script> [args]` or `python3 <script> [args]` for a script file inside the
  project, as one plain command (no `cd`, `&&`, `;`, pipes, redirects, `$`, globs), and
  `sed -i` whose expressions are only `s/…/…/` substitutions (flags `g`, `i`, `I`, digits) on
  files inside the project, except `.claude/` and `.git/`;
- **asks you** about the rest: the request appears in the chat with the tool, the command or
  file, the folder and Claude Code's reason, and **Allow once**, **Always allow for this
  project** and **Deny**. Always allow saves the rule Claude Code suggests (often the exact
  command) for the project and for the rest of the session. Nothing is asked while the chat is
  closed: the turn waits until you answer or stop it.

The agent writes helper scripts to `.bt/scratch/` with its Write tool, runs them from the project
folder and deletes them; Studio creates the folder before each Claude Code, Codex or OpenCode turn and
removes it when the reply ends (unless another agent's turn on the project is still running).
`.bt/` is excluded from the turn's undo backup.

Standard uses the project’s saved allow and deny rules. Deny rules start as
`Bash(curl *)`, `Bash(wget *)`, `Bash(nc *)`, `Bash(ncat *)`, `Bash(scp *)`, `Bash(sftp *)`,
`Bash(rsync *)`, `Bash(ssh *)`, `Bash(ftp *)` and `Bash(telnet *)`. They are kept per project in
`~/.bt/agent-permissions.json` (outside every project, so the agent cannot grant itself more) and
reach every new turn as `--allowedTools` and `--disallowedTools`; the agent's instructions list
them too, so it does not try what will be refused. Fixed, whatever the project's rules:
`bt run` (a load test is started with the `studio_run` tool and runs in Studio) and Edit or Write in the project's `.claude/` (Claude
Code settings there would change the agent's permissions on the next turn).

A refused call shows, under its line in the tool calls, which rule refused it: Studio's fixed
rule, the project's deny rule, your own answer, or a deny rule
from Claude Code's own settings (`~/.claude/settings.json`, the project's
`.claude/settings*.json`), which Studio still loads.

A script the agent runs has your rights: Studio confines which scripts run without asking, not
what they do. Review the agent's changes as usual.

## JMeter scripts

In the JMX import report, **Translate all** opens Agent Chat and sends the selected agent
a request to translate the remaining script markers in the imported TypeScript file: in the
tab shown when it is idle and has that agent (or no message yet), else in a new tab.
Activity, edits and errors appear in that conversation. Each marker represents a call site,
so one original script can appear several times.

The individual **Translate** actions use Codex, Claude Code or Pi to translate a single
marker. Studio validates the reply and applies it in the editor.

## Verification

Tabs were checked in the desktop app (a development build) on 2026-12-01 with Claude Code and
Codex: a project with an older Studio's Claude Code chat opened with that chat as its one tab,
and its CLI session still answered from the earlier turn; a Codex tab opened with ⌘T ran at
the same time as the Claude Code tab (both spinners at once), and its finished turn left it
unread; a Claude Code permission request appeared only in its own tab, with **!** in the strip,
and the denial reached that agent; after a restart both tabs came back in order, with the
renamed tab shown, and a closed tab was reopened from **Closed**. The list's logic (titles,
shortcuts, unread, closing) and the saved list (migration, repair, limits) have unit tests.

Chat on Run and Results was checked on 2026-12-04 in a development build with the real MCP
server (`bt mcp`) driven by hand, on a project with two saved 20 s runs: `results_list`,
`result_show`, `result_chart`, `result_errors` (a window), `result_log` and `result_notes` read
the runs; `studio_open {run}` and `{compare}` switched Studio to the Results tab, and the
`studio_view` asked right after each answered with that run's dashboard (statistics, timeline,
grouped errors) and with the two runs compared; `{section: "run"}` showed the Run tab's form and
`studio_view` named its tests. An unknown run id was answered with the ids there are. The
digest of a dashboard has unit tests (`tests/chat-view.test.ts`).

Starting and stopping load tests from the chat was checked the same way on 2026-12-04, against
a local stub server: `studio_run` started the test on the Run tab under the name given (an
unknown test was answered with the tests there are, a second start with "already running");
`studio_view {wait}` answered with the live numbers, on the Run tab and with Design shown;
`studio_stop` drained the run, which was saved as stopped with its results, and
`studio_view {wait}` returned when it had ended; `studio_stop {force: true}` ended a second run
at once, which was saved incomplete. Not checked: a whole chat turn in which an agent CLI
decides to start and stop a run.

Automated coverage exercises streamed text without duplication, exact session resume, MCP
configuration, the exact command line of each agent's new and resumed turns (no blanket approval
flag, the project folder as working directory, OpenCode's permission environment),
tool/error rendering data, the agent server's check, validate and recording tools on TypeScript
projects, and an authenticated socket fixture. The counts that earlier versions of this
document listed belonged to the YAML implementation.

An ignored test, `real_agents_edit_validate_and_resume` in
`apps/studio/src-tauri/src/agent_chat_e2e.rs`, runs real chat turns with the signed-in CLIs: the
same command line, instruction, permissions and event parsing as Studio, on a small TypeScript
project whose target is a local HTTP server. The agent adds a body check to the flow and
validates it (the request must reach the server), then a resumed turn in the same CLI session
must still know which file it changed. It spends model tokens, so run it by hand:

```sh
cargo build -p bt-cli
BT_E2E_AGENTS=codex,claude cargo test -p bt-studio real_agents -- --ignored --nocapture
```

It passed on 2026-11-22 with Codex CLI 0.169.0 and Claude Code 2.1.330, and for Claude Code
again on 2026-11-30 with the permission requests over stdio.

Another, `real_claude_permissions`, checks those permissions with the real Claude Code CLI
(Sonnet unless `BT_E2E_MODEL` says otherwise): with the default rules the agent writes
`.bt/scratch/convert.js`, runs it with `node` without a prompt (it moves six inline JSON bodies
from `flows/x.ts` to `data/bodies.json`) and deletes it; `bt run`, a Write outside the project
and `curl` are refused, each with the rule named; and a command allowed with "Always allow for
this project" runs without a prompt in a new session. It passed on 2026-11-30 with Claude Code
2.1.330:

```sh
cargo build -p bt-cli
cargo test -p bt-studio real_claude_permissions -- --ignored --nocapture
``` The Studio window
itself (rendering, file reload, undo) is covered by the automated tests above, not by this run.
