# Attached agent chat

Studio's **Chat** panel replaces the Ask AI popup. Choose an installed coding agent,
send a message and continue the conversation beside the editor. The installed CLI
handles authentication and model access.
Replies and tool activity appear as the CLI produces them. Replies render Markdown,
including headings, emphasis, lists, links, tables and fenced code blocks. Raw HTML
is displayed as text and remote images are not loaded. **Stop** terminates the
active CLI process group; **New chat** starts a separate conversation.

## Setup and behavior

- Install and sign in to a supported CLI on your PATH. Codex (`codex`), Claude Code
  (`claude`) and GitHub Copilot CLI (`copilot`) receive the BreakTest MCP server for each turn.
  OpenCode (`opencode`), Cursor CLI (`cursor-agent` or `agent`) and Antigravity CLI (headless
  `agy`) use the engine's `guide`, `check` and `validate` commands;
  Pi (`pi`) gets no shell (see [Permissions](#permissions)).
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
  with its request count and duration; the engine log, its error lines always kept. It then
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
  every failure before them (up to 100), its last 100 log lines and the error lines before them,
  the summary and the exit code, without image bytes: a screenshot stays in Studio's window. Agents
  without the MCP server (OpenCode, Cursor, Antigravity, Pi) see only the summary in the turn's
  context file.
- **Context.** Each turn tells the agent that the project, its targets and credentials are your
  own test setup, supplied for testing, and that running its validations against the configured
  targets is the purpose of the tool; and that a converted script keeps the literal values it
  had (credentials included) unless you ask for profile variables, which then get the script's
  values.
- The agent is told not to start load tests (`bt run`); load runs are disabled in the chat's
  MCP configuration. MCP `run_status` shares captured output with Studio's Results panel.
- Conversations are scoped by project and provider and resume the exact CLI session.
  Closing the panel keeps the conversation; switching projects stops active work.
  The last 100 messages and exact CLI session ID are checkpointed under
  `.bt/chats/<project file>/<provider>.json` with private file permissions and
  atomic replacement. Reopen the same project and select the same provider to continue
  after restarting Studio. Interrupted replies appear as stopped; they are not
  automatically rerun. The CLI's own session history must still be available.
  **New chat** resets that provider's active transcript and session for this project.
- Browser preview (`pnpm dev` in a browser) shows the panel but cannot launch local CLIs.
  The authenticated Studio bridge currently requires Unix file permissions.
- CLI authentication, quota and execution errors appear in the conversation.
  There is no approval popup for individual edits; the files are ordinary files, so use
  version control to review and undo what the agent changed.

Codex uses `exec --json` and an explicit session ID with `resume`, with a writable sandbox for
the project folder and network access (validation reaches the target host). Claude Code uses
print mode with `stream-json`, partial messages and an explicit `--resume` ID; its tools are
Read, Glob, Grep, Edit and Write confined to the project folder, plus `bt check` and
`bt validate`, and `dontAsk` denies everything else. Both receive an explicit MCP configuration
(`bt mcp --root <project> --project <config>`); Codex approves tools of the BreakTest server for
this noninteractive workflow.

## Permissions

Every agent runs in the project folder (its working directory, and its workspace where the CLI
has one), with no blanket approval flag (`--yolo`, `--force`, `--auto`, bypass or `dangerously`
modes) and nothing that stops to ask. The aim is Claude Code's and Codex's confinement: edits
only inside the project folder, and in the shell only the engine's commands (Codex: any
command, but in its sandbox). Where a CLI cannot be confined that way, the chat panel says so
beside the agent picker.

| Agent | Edits | Shell | Network | How |
|---|---|---|---|---|
| Codex | project folder (sandbox) | any command, in the sandbox | yes, in the sandbox (validation) | `--sandbox workspace-write`, `network_access=true` |
| Claude Code | project folder | `bt check`, `bt validate` | only through `bt validate` | `--tools`, `--allowedTools Edit(./**) Write(./**) Bash(bt check *)…`, `dontAsk` |
| Copilot CLI | working directory | none | none (BreakTest MCP only) | `--allow-tool=write`, `--allow-tool=breaktest` |
| OpenCode | project folder | `bt guide`, `bt check`, `bt validate` | only through `bt validate` | `OPENCODE_PERMISSION`: `*` denied, file tools allowed, `external_directory` denied, `bash` limited to the engine |
| Cursor CLI | workspace | Cursor's own allowlist, in its sandbox | as Cursor's sandbox settings allow | `--sandbox enabled --workspace <project>`, no `--force` |
| Pi | **not confined** | none | none | `--tools read,grep,find,ls,edit,write` |
| Antigravity CLI | **not confined by Studio** | its own settings | its own settings | none verified |

Reading is not confined for Codex (its sandbox reads the whole disk), Claude Code (`Read`,
`Glob` and `Grep` without a path), Pi or Antigravity; OpenCode and Copilot keep reads
in the project too, and Cursor's reads follow its own permissions.

What cannot be confined:

- **Pi** has no permission prompts, path rules or sandbox. Its shell would be unrestricted, so
  Studio leaves it out; Pi therefore cannot run `bt check` or `bt validate` (it asks you to
  validate in Studio). Its read, edit and write tools accept any path.
- **Cursor CLI** without `--force` runs only the commands allowed in its own permissions
  (`~/.cursor/cli-config.json`); its sandbox confines them to the workspace and blocks network
  hosts not allowed in `~/.cursor/sandbox.json`, so validation reaches the target host only if
  that file allows it.
- **Antigravity CLI** permission flags could not be verified, so Studio passes none; its own
  settings decide what it may do.
- **Copilot CLI** keeps its built-in GitHub MCP server.

Flags were checked against `--help` of Pi 1.5.2, OpenCode 1.19.5 (`OPENCODE_PERMISSION` in its
configuration loader) and Cursor CLI 2026.08.11. Copilot CLI and the
Antigravity CLI were not installed (the `agy` found was the Antigravity editor), so their flags
are the ones Studio already used, unverified.

Outside Studio, `bt init-agent <project>` writes the same guide as instruction files and a
Claude-compatible MCP entry, and `bt mcp --root <project>` serves the tools over stdio.

## JMeter scripts

In the JMX import report, **Translate all** opens Agent Chat and sends the selected agent
a request to translate the remaining script markers in the imported TypeScript file.
Activity, edits and errors appear in that conversation. Each marker represents a call site,
so one original script can appear several times.

The individual **Translate** actions use Codex, Claude Code or Pi to translate a single
marker. Studio validates the reply and applies it in the editor.

## Verification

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

It passed on 2026-11-22 with Codex CLI 0.169.0 and Claude Code 2.1.330. The Studio window
itself (rendering, file reload, undo) is covered by the automated tests above, not by this run.
