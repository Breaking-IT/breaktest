// `?chat=demo` gives the browser preview's chat a conversation to look at: a finished turn, and
// a turn that works through interim messages and tool calls as Codex streams them, then ends.
import type { ChatActivity, ChatState, ChatTurn } from "./agent-chat";

export const CHAT_DEMO = new URLSearchParams(globalThis.location?.search ?? "").get("chat") === "demo";

const tool = (step: number, id: string, label: string, status = "completed"): ChatActivity => ({ id, label, status, step });

/** Plays the demo into `show` until `alive` says the chat moved on. */
export function playChatDemo(path: string, agent: string, show: (state: ChatState) => void, alive: () => boolean): void {
  const now = Date.now();
  const finished: ChatTurn = {
    id: "demo-1", prompt: "Replace Main with a browser flow that clicks every header link.", status: "completed", error: null,
    model: "gpt-preview", effort: "low", startedAt: now - 9 * 60_000, endedAt: now - 9 * 60_000 + 158_000,
    parts: [
      { step: 1, text: "I'll inspect the project and storefront navigation, then replace Main with a browser flow and validate it." },
      { step: 5, text: "The header has 15 links. Writing the flow with a random 3–7 s pause before each click." },
      { step: 8, text: "Replaced **Main** with `flows/browse-header.ts` in the smoke test.\n\nThe flow opens BenchMart, clicks all 15 header links and verifies each destination, then returns to the homepage.\n\nThe project check passed, and browser validation passed all 16 transactions. Validation skipped think time; no load test was run." },
    ],
    text: "",
    activity: [
      tool(2, "a", "shell · bt check breaktest.config.ts"), tool(3, "b", "breaktest · outline"), tool(4, "c", "shell · curl -s https://benchmart.test/"),
      tool(6, "d", "edit · flows/browse-header.ts"), tool(7, "e", "breaktest · validate"),
    ],
    files: ["flows/browse-header.ts", "breaktest.config.ts", "tests/smoke.ts"],
  };
  finished.text = finished.parts!.map((p) => p.text).join("\n\n");
  const running: ChatTurn = { id: "demo-2", prompt: "Add a check that the cart badge shows 0 on the homepage.", status: "running", error: null, model: "gpt-preview", effort: "low", startedAt: now - 41_000, text: "", parts: [], activity: [] };
  // Each beat adds to the running turn; the last one ends it. A call ends when the next begins.
  const call = (step: number, id: string, label: string, previous: "completed" | "failed" = "completed") => (t: ChatTurn) => {
    for (const a of t.activity) if (a.status === "running") a.status = previous;
    t.activity.push(tool(step, id, label, "running"));
  };
  const say = (step: number, text: string) => (t: ChatTurn) => {
    for (const a of t.activity) if (a.status === "running") a.status = "completed";
    t.parts!.push({ step, text });
  };
  const beats: ((t: ChatTurn) => void)[] = [
    say(1, "I'll look at how the homepage transaction is checked now."),
    call(2, "f", "breaktest · outline"),
    call(3, "g", "shell · grep -n cart flows/browse-header.ts"),
    call(4, "h", "shell · /opt/bt check breaktest.config.ts && sed -n '1,200p' flows/browse-header.ts | grep -n -E 'cart|badge|header|homepage' && cat breaktest.config.ts tests/smoke.ts flows/checkout.ts | head -400 && echo done"),
    call(5, "j", "shell · rg --line-number 'cart-badge' flows", "failed"),
    say(6, "Now adding a text check on `.cart-badge` after the homepage loads."),
    call(7, "k", "edit · flows/browse-header.ts"),
    call(8, "i", "breaktest · validate"),
    say(9, "Added the check: the homepage transaction now fails unless the cart badge reads **0**. Validation passed."),
    (t) => { t.status = "completed"; t.endedAt = Date.now(); t.files = ["flows/browse-header.ts"]; },
  ];
  const state = (): ChatState => ({ path, agent, session: "demo", running: running.status === "running", turns: [finished, { ...running, parts: [...running.parts!], activity: running.activity.map((a) => ({ ...a })) }], undoable: ["demo-1", ...(running.status === "running" ? [] : ["demo-2"])] });
  show(state());
  let beat = 0;
  const next = () => {
    if (!alive() || beat >= beats.length) return;
    beats[beat++](running);
    running.text = running.parts!.map((p) => p.text).join("\n\n");
    show(state());
    setTimeout(next, 3000);
  };
  setTimeout(next, 2000);
}
