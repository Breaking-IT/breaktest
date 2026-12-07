// How one chat turn reads: the agent's progress as steps (interim messages between groups of
// tool calls, in the order they began), the final reply below them, and how long it took.
// agent_chat.rs numbers each text block (`parts`) and tool call (`activity`) with `step`.
import type { ChatActivity, ChatTurn } from "./agent-chat";

export type TurnStep =
  | { kind: "message"; step: number; text: string }
  | { kind: "asked"; step: number; text: string }
  | { kind: "tools"; step: number; items: ChatActivity[] };
/** `sent`: messages sent into the turn that the agent has not read (yet). */
export type TurnLayout = { steps: TurnStep[]; reply: string; sent: string[] };

/** The steps of `turn` and its reply. The reply is the last message once the turn is over, and
 * while it runs the last message when no tool call began after it; either way it answers every
 * message the user sent into the turn that the agent read. A turn saved before steps were
 * numbered, or from a CLI that streams one block, shows its tool calls, then its text. */
export function turnLayout(turn: Pick<ChatTurn, "parts" | "text" | "activity" | "status" | "followUps">): TurnLayout {
  const parts = (turn.parts ?? (turn.text ? [{ step: Infinity, text: turn.text }] : [])).filter((p) => p.text.trim());
  const asked = (turn.followUps ?? []).filter((m) => m.step !== undefined) as { step: number; text: string }[];
  const last = parts.at(-1);
  const lastTool = Math.max(0, ...turn.activity.map((a) => a.step ?? 0));
  const lastAsked = Math.max(0, ...asked.map((m) => m.step));
  const reply = last && (turn.status !== "running" || last.step > lastTool) && last.step > lastAsked ? last : null;
  const items: TurnStep[] = [
    ...parts.filter((p) => p !== reply).map((p): TurnStep => ({ kind: "message", step: p.step, text: p.text })),
    ...asked.map((m): TurnStep => ({ kind: "asked", step: m.step, text: m.text })),
    ...turn.activity
      .filter((a) => a.label.trim().toLowerCase() !== "read" || a.status !== "completed" || a.note)
      .map((a): TurnStep => ({ kind: "tools", step: a.step ?? 0, items: [a] })),
  ].sort((a, b) => a.step - b.step);
  const steps: TurnStep[] = [];
  for (const item of items) {
    const previous = steps.at(-1);
    if (item.kind === "tools" && previous?.kind === "tools") previous.items.push(...item.items);
    else steps.push(item);
  }
  const sent = (turn.followUps ?? []).filter((m) => m.step === undefined).map((m) => m.text);
  return { steps, reply: reply?.text ?? "", sent };
}

/** A running clock: 0:07, 1:12, 1:02:03. */
export function formatClock(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(total / 3600), m = Math.floor(total / 60) % 60, s = total % 60;
  const ss = String(s).padStart(2, "0");
  return h ? `${h}:${String(m).padStart(2, "0")}:${ss}` : `${m}:${ss}`;
}

/** A finished duration: 8s, 1m 12s, 1h 3m. */
export function formatDuration(ms: number): string {
  const total = Math.max(0, Math.round(ms / 1000));
  if (total < 1) return "<1s";
  const h = Math.floor(total / 3600), m = Math.floor(total / 60) % 60, s = total % 60;
  if (h) return m ? `${h}h ${m}m` : `${h}h`;
  if (m) return s ? `${m}m ${s}s` : `${m}m`;
  return `${s}s`;
}

/** What the turn's header says about time: live while it runs, the total once it ended.
 * Empty for a turn without a recorded start or end (saved before they were recorded, or
 * interrupted when Studio quit). */
export function turnTime(turn: Pick<ChatTurn, "status" | "startedAt" | "endedAt">, now: number): string {
  if (turn.status === "running") return turn.startedAt ? `Working · ${formatClock(now - turn.startedAt)}` : "Working…";
  if (!turn.startedAt || !turn.endedAt) return "";
  const took = formatDuration(turn.endedAt - turn.startedAt);
  return turn.status === "completed" ? `Worked for ${took}` : turn.status === "stopped" ? `Stopped after ${took}` : `Failed after ${took}`;
}

export type ToolMark = "running" | "done" | "failed" | "stopped";
/** What a tool call's mark says: running only while its turn still runs; a call the turn left
 * running (stopped, failed, or interrupted when Studio quit) shows as stopped. */
export function toolMark(item: Pick<ChatActivity, "status">, turnRunning: boolean): ToolMark {
  if (item.status === "failed") return "failed";
  if (item.status === "completed") return "done";
  return item.status === "running" && turnRunning ? "running" : "stopped";
}
export const MARK_SIGN: Record<ToolMark, string> = { running: "◌", done: "✓", failed: "✗", stopped: "–" };

/** How a group of tool calls folds, so a busy turn is not a wall of commands. The group the
 * agent is working in shows its latest call (the one running now, else the last) with the calls
 * before it folded above; a finished group is one folded line, or its call when it has one. */
export type ToolFold = { latest: ChatActivity | null; earlier: ChatActivity[]; summary: string; failed: number };
export function toolFold(items: ChatActivity[], current: boolean): ToolFold {
  const calls = (n: number, earlier = "") => `${n} ${earlier}tool ${n === 1 ? "call" : "calls"}`;
  const failed = (list: ChatActivity[]) => list.filter((i) => i.status === "failed").length;
  if (current || items.length === 1) {
    const latest = (current ? items.filter((i) => i.status === "running").at(-1) : undefined) ?? items.at(-1) ?? null;
    const earlier = items.filter((i) => i !== latest);
    return { latest, earlier, summary: earlier.length ? calls(earlier.length, "earlier ") : "", failed: failed(earlier) };
  }
  return { latest: null, earlier: items, summary: calls(items.length), failed: failed(items) };
}
