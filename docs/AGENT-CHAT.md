# Attached agent chat

Studio's **Chat** panel replaces the Ask AI popup. Choose Codex or Claude Code,
send a message and continue the conversation beside the editor. The installed CLI
handles authentication and model access; Studio supplies the BreakTest MCP server.
Replies and tool activity appear as the CLI produces them. Replies render Markdown,
including headings, emphasis, lists, links, tables and fenced code blocks. Raw HTML
is displayed as text and remote images are not loaded. **Stop** terminates the
active CLI process group; **New chat** starts a separate conversation.

## Setup and behavior

- Install and sign in to `codex` or `claude`, and ensure it is on Studio's PATH.
- Build the `bt` engine or set `BT_BIN` to its executable. The existing packaged /
  development engine selection also applies to chat.
- Open a saved plan location. Changes in that document may remain unsaved.
- MCP edits apply directly to the live buffer, which refreshes both YAML and forms.
  Stale edits are rejected if you type or switch documents before acknowledgment.
  **Undo edit** restores the last agent change while it is still the current text.
  Saving the buffer to disk remains explicit.
- Validation checks the live text and uses a temporary plan alongside the original
  when necessary, so relative includes and assets retain their meaning. It does not
  overwrite the saved plan. MCP `run_status` shares captured output with Studio's
  Results panel. The agent is instructed to poll until validation finishes.
- Script execution is opt-in under **Execution settings**. Load execution is disabled
  in the chat's MCP configuration.
- Conversations are scoped by plan and provider and resume the exact CLI session.
  Closing the panel keeps the conversation; switching plans stops active work.
  The last 100 messages and exact CLI session ID are checkpointed under
  `.bt/chats/<plan filename>/<provider>.json` with private file permissions and
  atomic replacement. Reopen the same plan and select the same provider to continue
  after restarting Studio. Interrupted replies appear as stopped; they are not
  automatically rerun. The CLI's own session history must still be available.
  **New chat** resets that provider's active transcript and session for this plan.
  Chat persistence does not save unsaved YAML edits.
- Browser preview shows the panel but cannot launch local CLIs. The authenticated
  Studio bridge currently requires Unix file permissions.
- CLI authentication, quota and execution errors appear in the conversation.
  There is no approval popup for individual YAML edits.

Codex uses `exec --json` and an explicit session ID with `resume`. Claude Code uses
print mode with `stream-json`, partial messages and an explicit `--resume` ID.
Both receive an explicit MCP configuration. Codex explicitly approves tools from the
configured BreakTest server for this noninteractive workflow and uses a read-only shell sandbox;
Claude's built-in tool list is Read, with BreakTest MCP tools allowed.

## Translating imported scripts

When a JMX import leaves Groovy, BeanShell or JMeter JavaScript scripts behind (placeholders
that fail), the import report lists them under **Scripts**. With Claude Code or Codex on PATH,
**Translate N scripts to JavaScript** sends one request per script, three at a time, to the
chosen CLI: no tools, no MCP server, no saved session (`claude -p --tools "" --strict-mcp-config`,
`codex exec --ephemeral --sandbox read-only`). The request holds the source, the script API
(`bt.d.ts`) and the script's role in the plan (`before`/`after` hook, `sample` or `script`
step). Studio writes the returned JavaScript over the placeholder itself, only while the file
still is the placeholder, and an open script editor reloads it. Review the result, then
validate. The original source stays beside it.

## Verification

Automated coverage exercises streamed text without duplication, exact session resume,
MCP configuration, tool/error rendering data, live-buffer conflict detection,
unsaved validation with relative includes, temporary-file cleanup, and an authenticated
socket fixture that acknowledges MCP edits and receives validation output.
The Studio layout was inspected in browser preview. All 50 Rust tests across bt-agent,
bt-cli and bt-studio and 46 frontend tests passed. Svelte check reported no errors
or warnings; the frontend production build and release engine / Studio builds passed.

Authenticated end-to-end tests passed on 2026-11-11 using Codex CLI 0.166.0 and
Claude Code 2.1.317 in the packaged macOS application. Both edited the live YAML,
updated the visible outline, validated unsaved changes, read the actual response
body and counts, and repeated the workflow after resuming the same session.
See [the end-to-end report](AGENT-CHAT-E2E.md). The test exposed and fixed a Codex
MCP approval configuration omission; a regression test covers initial and resumed
launches while retaining the read-only shell sandbox.
