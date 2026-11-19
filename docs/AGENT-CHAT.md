# Attached agent chat

Studio's **Chat** panel replaces the Ask AI popup. Choose an installed coding agent,
send a message and continue the conversation beside the editor. The installed CLI
handles authentication and model access.
Replies and tool activity appear as the CLI produces them. Replies render Markdown,
including headings, emphasis, lists, links, tables and fenced code blocks. Raw HTML
is displayed as text and remote images are not loaded. **Stop** terminates the
active CLI process group; **New chat** starts a separate conversation.

## Setup and behavior

- Install and sign in to a supported CLI on Studio's PATH. Codex (`codex`), Claude Code
  (`claude`) and GitHub Copilot CLI (`copilot`) receive the BreakTest MCP server for each turn.
  OpenCode (`opencode`), Cursor CLI (`cursor-agent` or `agent`), Antigravity CLI (headless
  `agy`) and Gemini CLI (`gemini`) use the engine's `guide`, `check` and `validate` commands;
  Pi (`pi`) gets no shell (see [Permissions](#permissions)).
  For Gemini CLI, trust the project in an interactive Gemini session before opening its chat in Studio.
  Copilot returns reply text. Tool activity is displayed for providers that emit tool events.
- Build the `bt` engine or set `BT_BIN` to its executable. The existing packaged /
  development engine selection also applies to chat.
- Open a TypeScript project (a folder with `breaktest.config.ts`, or a single `.ts` project
  file). A YAML plan is refused; there are no YAML plans any more.
- **The agent edits the project's files itself.** TypeScript is code, so the agent reads,
  searches and edits `breaktest.config.ts`, `flows/*.ts`, shared modules and data files with
  its own file tools; the BreakTest MCP server has no edit tools for it. Studio saves every
  open file before each turn and reloads the files the agent changes, so the files on disk are
  the current ones. Text typed in the editor while a turn runs is not on disk; validation then
  uses the files as saved and the MCP reply says which files differ (`unsavedInStudio`).
- Simple questions get direct replies. Formatting edits only need the relevant source. The guide is available for API questions.
- **Check and validate.** For behavior changes and runtime investigations, the agent can run the engine's `check` and `validate` (`plan_check` and
  `validate` over MCP, or `bt check <config> --format json` and `bt validate <config> --format
  json [--test T]` in a shell), polls `run_status` until validation has finished and reads
  the digest: counts, the first failure with the request's `id`, failures, the engine log. It then
  inspects with `run_events`, `run_event` (request, response, the user's variables after the
  request), `response_search` (where a value first appeared and where it was sent back), and
  compares the run with the recording (`recorded_compare`, `recorded_get`; `recorded/<id>.json`
  is linked to a request by its `id`, see [RECORDED-STORE.md](RECORDED-STORE.md)). `bt guide`
  prints the same guide and the `breaktest` API declarations that the MCP `guide` tool gives.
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
- Browser preview (`bt studio` in a browser) shows the panel but cannot launch local CLIs.
  The authenticated Studio bridge currently requires Unix file permissions.
- CLI authentication, quota and execution errors appear in the conversation.
  There is no approval popup for individual edits; the files are ordinary files, so use
  version control to review and undo what the agent changed.

Codex uses `exec --json` and an explicit session ID with `resume`, with a writable sandbox for
the project folder and network access (validation reaches the target host). Claude Code uses
print mode with `stream-json`, partial messages and an explicit `--resume` ID; its tools are
Read, Glob, Grep, Edit and Write confined to the project folder, plus `bt check` and
`bt validate`, and `dontAsk` denies everything else. Both receive an explicit MCP configuration
(`bt mcp --root <project> --plan <config>`); Codex approves tools of the BreakTest server for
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
| Gemini CLI | workspace | `bt guide`, `bt check`, `bt validate` | only through `bt validate`, plus its web search tool | `--approval-mode auto_edit`, `--allowed-tools run_shell_command(bt …)` |
| Cursor CLI | workspace | Cursor's own allowlist, in its sandbox | as Cursor's sandbox settings allow | `--sandbox enabled --workspace <project>`, no `--force` |
| Pi | **not confined** | none | none | `--tools read,grep,find,ls,edit,write` |
| Antigravity CLI | **not confined by Studio** | its own settings | its own settings | none verified |

Reading is not confined for Codex (its sandbox reads the whole disk), Claude Code (`Read`,
`Glob` and `Grep` without a path), Pi or Antigravity; OpenCode, Gemini and Copilot keep reads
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
- **Gemini CLI** keeps its web search tool, which needs no approval. `--allowed-tools` is
  deprecated in favour of policy files but still accepted.
- **Copilot CLI** keeps its built-in GitHub MCP server.

Flags were checked against `--help` of Pi 1.5.2, OpenCode 1.19.5 (`OPENCODE_PERMISSION` in its
configuration loader), Cursor CLI 2026.08.11 and Gemini CLI 0.55.1. Copilot CLI and the
Antigravity CLI were not installed (the `agy` found was the Antigravity editor), so their flags
are the ones Studio already used, unverified.

Outside Studio, `bt init-agent <project>` writes the same guide as instruction files and a
Claude-compatible MCP entry, and `bt mcp --root <project>` serves the tools over stdio.

## JMeter scripts

The JMX import report offers tool-free script translation with Codex, Claude Code or Pi.
Studio validates the returned TypeScript and applies it to the matching import marker in
the editor. For a script that needs project context, ask any supported chat agent to port
it in the project and validate the result.

## Verification

Automated coverage exercises streamed text without duplication, exact session resume, MCP
configuration, the exact command line of each agent's new and resumed turns (no blanket approval
flag, the project folder as working directory, OpenCode's permission environment),
tool/error rendering data, the agent server's check, validate and recording tools on TypeScript
projects, and an authenticated socket fixture. The counts that earlier versions of this
document listed belonged to the YAML implementation.

Authenticated end-to-end tests passed on 2026-11-11 using Codex CLI 0.166.0 and
Claude Code 2.1.317 in the packaged macOS application, against the then YAML plans (the
report is historical: the live-buffer editing it describes was replaced by direct file editing
of TypeScript projects, and YAML was removed on 2026-11-17). Both edited the plan, updated the
visible outline, validated, read the actual response body and counts, and repeated the
workflow after resuming the same session.
See [the end-to-end report](AGENT-CHAT-E2E.md). The test exposed and fixed a Codex
MCP approval configuration omission; a regression test covers initial and resumed
launches. The current workflow (direct file editing of a TypeScript project) has not been
rerun end to end with the real CLIs.
