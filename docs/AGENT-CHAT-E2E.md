> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# Agent chat end-to-end verification — 2026-11-11

Tested actual authenticated Codex CLI 0.166.0 and Claude Code 2.1.317 through
the chat panel of the packaged macOS Studio app, not mocked CLI output.

The disposable plan used one synthetic dummy sample with status 200 and body
`CHAT_E2E_OUTPUT_7419`. It made no network requests and executed no scripts.
Each provider received two messages: first rename the plan/sample and validate;
then recall a conversation token, rename the sample again, and validate again.
The prompts requested exact output but did not supply the response marker.

| Check | Claude Code | Codex |
| --- | --- | --- |
| First MCP edits visible in YAML and explorer | Claude E2E verified / Claude sample | Codex E2E verified / Codex sample |
| Validate unsaved live buffer | Passed | Passed after launcher fix |
| Agent reads actual response marker | Exact match | Exact match |
| Agent reports validation counts | 1 request, 0 errors | 1 request, 0 errors |
| Follow-up recalls prior conversation token | amber-62 | cobalt-47 |
| Resumed MCP edit visible in YAML and explorer | Claude resumed | Codex resumed |
| Resumed validation and output inspection | Passed | Passed |
| Studio Results inspector shows response body | Exact match | Exact match |
| Original saved YAML remains baseline | Confirmed | Confirmed |

Actual resume process arguments referenced the same provider sessions:
Claude `95b303f4-5764-490c-9cf2-c53ec6451960` and Codex
`01a1cc4b-1a27-7fe1-a6e2-59d7f45f328d`.

## Issue found and fixed

The first Codex attempt connected to MCP but rejected `plan_open` with
“MCP tool call requires approval, but approval policy is never.”
The noninteractive launcher now sets `default_tools_approval_mode="approve"`
on its explicitly configured BreakTest MCP server. It retains the read-only
shell sandbox and does not change the user's global Codex configuration.
Both initial and resumed launches passed after rebuilding the app.

This is the server-specific option documented in the
[official MCP configuration reference](https://learn.chatgpt.com/docs/extend/mcp?surface=cli).
A regression test asserts that both launch forms include that setting and retain
the read-only sandbox. All 12 Studio tests passed and the macOS app bundle rebuilt.

## Evidence and scope

Local test fixture and screenshots: `/tmp/bt-chat-e2e-20261111/`.
Screenshots `claude.png` and `codex.png` show the edited YAML, renamed explorer
node, completed validation, actual response body, and the resumed chat answer.

This verifies authenticated CLI launch/resume, MCP editing and validation, and the
desktop event/UI path. It does not test external HTTP targets, script execution,
load runs or other operating systems. Restart persistence was subsequently verified below.


## Persistent history and Markdown follow-up

After adding durable history, both real providers were tested across a complete
Studio quit/relaunch using the same disposable plan. The restored transcript was
visible before sending another message. Each provider then recalled its unique
pre-restart token without the follow-up prompt repeating it:

| Provider | Token recalled after restart | Session preserved |
| --- | --- | --- |
| Codex | violet-839 | `01a1cc52-0f5a-77e3-ab06-0a4f91ac9796` |
| Claude Code | pine-526 | `dc0eb318-5157-4e6b-80c3-f47c9087b606` |

The saved JSON retained the same session ID and two completed turns for each
provider; file permissions were 0600. Desktop inspection confirmed Markdown
headings, bold text, lists and fenced YAML blocks, including restored replies.
Screenshot: `/tmp/bt-chat-e2e-20261111/persisted-markdown.png`.

All 17 Studio tests and 51 frontend tests passed. Persistence coverage includes
provider/plan isolation, interrupted replies, corrupt files, resetting chats and
private storage. Markdown tests cover tables/code/lists, partial streamed text,
escaped HTML, rejected executable links and suppressed remote images. Svelte
reported no errors or warnings; the production frontend and macOS bundle built.
