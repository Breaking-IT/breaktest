// `?chat=demo` gives the browser preview's chat a conversation to look at: a finished turn, and
// a turn that works through interim messages and tool calls as the CLIs stream them, then ends.
// Messages sent while it works behave as the agent's do: Claude Code reads them at its next
// step; for the others the chat queues them, and the demo plays a short turn for each send.
import type { ChatActivity, ChatState, ChatTurn } from "./agent-chat";

export const CHAT_DEMO = new URLSearchParams(globalThis.location?.search ?? "").get("chat") === "demo";

export type ChatDemo = {
  /** Sends `text` into the running turn; false when none runs or the agent reads no input. */
  followUp(text: string): boolean;
  /** Plays a short turn for `prompt`. */
  send(prompt: string): void;
  stop(): void;
};

const tool = (step: number, id: string, label: string, status = "completed"): ChatActivity => ({ id, label, status, step });
const BEAT = 3000;

/** Plays the demo into `show` until `alive` says the chat moved on. */
export function playChatDemo(path: string, agent: string, show: (state: ChatState) => void, alive: () => boolean): ChatDemo {
  const now = Date.now();
  const model = agent === "claude" ? "claude-preview" : "gpt-preview";
  const effort = agent === "codex" ? "low" : undefined;
  const finished: ChatTurn = {
    id: "demo-1", prompt: "Replace Main with a browser flow that clicks every header link.", status: "completed", error: null,
    model, effort, startedAt: now - 9 * 60_000, endedAt: now - 9 * 60_000 + 158_000,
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
  const turns: ChatTurn[] = [finished];
  let running: ChatTurn | null = null, step = 0, beats: ((t: ChatTurn) => void)[] = [], timer: ReturnType<typeof setTimeout> | undefined;
  const settle = (t: ChatTurn, status: "completed" | "failed" = "completed") => { for (const a of t.activity) if (a.status === "running") a.status = status; };
  // A beat adds to the running turn; a call ends when the next begins.
  const call = (id: string, label: string, previous: "completed" | "failed" = "completed") => (t: ChatTurn) => { settle(t, previous); t.activity.push(tool(++step, id, label, "running")); };
  const say = (text: string) => (t: ChatTurn) => { settle(t); t.parts!.push({ step: ++step, text }); };
  // Claude Code reads a message sent into the turn at its next step.
  const read = (t: ChatTurn) => { for (const m of t.followUps ?? []) if (m.step === undefined) m.step = ++step; };
  const end = (files?: string[]) => (t: ChatTurn) => { settle(t); t.status = "completed"; t.endedAt = Date.now(); if (files) t.files = files; };
  const show_ = () => show({
    path, agent, session: "demo", running: running?.status === "running",
    turns: turns.map((t) => ({ ...t, parts: [...(t.parts ?? [])], activity: t.activity.map((a) => ({ ...a })), followUps: t.followUps?.map((m) => ({ ...m })) })),
    undoable: turns.filter((t) => t.status === "completed" && t.files?.length).map((t) => t.id),
  });
  const tick = () => {
    timer = undefined;
    if (!alive() || !running || running.status !== "running") return;
    const beat = beats.shift();
    if (!beat) return;
    if (running.followUps?.some((m) => m.step === undefined) && running.activity.some((a) => a.status === "running")) read(running);
    beat(running);
    running.text = running.parts!.map((p) => p.text).join("\n\n");
    show_();
    if (beats.length) timer = setTimeout(tick, BEAT);
  };
  const play = (turn: ChatTurn, script: ((t: ChatTurn) => void)[], first = BEAT) => {
    running = turn; step = 0; beats = script; turns.push(turn); show_();
    timer = setTimeout(tick, first);
  };
  play({ id: "demo-2", prompt: "Add a check that the cart badge shows 0 on the homepage.", status: "running", error: null, model, effort, startedAt: now - 41_000, text: "", parts: [], activity: [] }, [
    say("I'll look at how the homepage transaction is checked now."),
    call("f", "breaktest · outline"),
    call("g", "shell · grep -n cart flows/browse-header.ts"),
    call("h", "shell · /opt/bt check breaktest.config.ts && sed -n '1,200p' flows/browse-header.ts | grep -n -E 'cart|badge|header|homepage' && cat breaktest.config.ts tests/smoke.ts flows/checkout.ts | head -400 && echo done"),
    call("j", "shell · rg --line-number 'cart-badge' flows", "failed"),
    say("Now adding a text check on `.cart-badge` after the homepage loads."),
    call("k", "edit · flows/browse-header.ts"),
    call("i", "breaktest · validate"),
    (t) => { read(t); say(t.followUps?.length ? "Added the check, and covered what you asked on the way: the homepage transaction now fails unless the cart badge reads **0**. Validation passed." : "Added the check: the homepage transaction now fails unless the cart badge reads **0**. Validation passed.")(t); },
    end(["flows/browse-header.ts"]),
  ], 2000);
  let sends = 0;
  return {
    followUp(text) {
      if (agent !== "claude" || running?.status !== "running" || !beats.length) return false;
      (running.followUps ??= []).push({ text });
      show_();
      return true;
    },
    send(prompt) {
      const id = `demo-sent-${++sends}`;
      play({ id, prompt, status: "running", error: null, model, effort, startedAt: Date.now(), text: "", parts: [], activity: [] }, [
        say("Picking that up now."),
        call(`${id}-a`, "breaktest · outline"),
        say(`Done: ${prompt.split("\n")[0].slice(0, 80)}`),
        end(),
      ], 1200);
    },
    stop() {
      if (timer) clearTimeout(timer);
      if (running?.status === "running") { running.status = "stopped"; running.endedAt = Date.now(); beats = []; show_(); }
    },
  };
}
