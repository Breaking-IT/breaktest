// Messages written while the agent works. A CLI that reads messages mid-turn (agents.json
// `followUp`: Claude Code) takes them into the running turn; for every other CLI they wait here
// and go out together as the next turn once the agent finishes. Stop returns whatever the agent
// has not read to the message box rather than sending or dropping it.
import type { ChatTurn } from "./agent-chat";

export type QueuedMessage = { id: string; text: string; screenshot?: File | null };
/** Where a new message goes: a turn of its own, into the running turn, or the queue. */
export type Delivery = "send" | "turn" | "queue";
/** What the queue is doing: nothing in it, waiting for the running turn, about to send, or
 * held because the last turn did not complete (or sending failed) until the user sends it. */
export type QueueStatus = "empty" | "waiting" | "ready" | "paused";

export function delivery(o: { busy: boolean; followUp: boolean; queued: number; screenshot: boolean }): Delivery {
  if (!o.busy && !o.queued) return "send";
  // Nothing overtakes a queued message; a screenshot cannot be added to a running turn.
  return o.busy && o.followUp && !o.queued && !o.screenshot ? "turn" : "queue";
}

export function queueStatus(o: { queued: number; busy: boolean; held: boolean; last?: ChatTurn["status"] }): QueueStatus {
  if (!o.queued) return "empty";
  if (o.busy) return "waiting";
  return o.held || (o.last && o.last !== "completed") ? "paused" : "ready";
}

/** The messages that go out as the next turn: in order, as many as carry one screenshot at most
 * (a turn takes one), and the rest that stays queued. */
export function nextBatch(queue: QueuedMessage[]): { batch: QueuedMessage[]; rest: QueuedMessage[] } {
  let end = 0, pictures = 0;
  while (end < queue.length && pictures + (queue[end].screenshot ? 1 : 0) <= 1) pictures += queue[end++].screenshot ? 1 : 0;
  return { batch: queue.slice(0, end), rest: queue.slice(end) };
}

/** The prompt of a batch: its messages in order, a blank line apart. */
export function batchPrompt(batch: QueuedMessage[]): string {
  return batch.map((m) => m.text.trim()).filter(Boolean).join("\n\n");
}

/** Messages sent into a turn that the agent had not read: they carry no step yet. */
export function unreadFollowUps(turn: Pick<ChatTurn, "followUps"> | undefined): string[] {
  return (turn?.followUps ?? []).filter((m) => m.step === undefined).map((m) => m.text);
}

/** The message box after Stop: what the agent never read and the queue, in the order they were
 * written, then whatever was already in the box. */
export function draftAfterStop(unread: string[], queue: QueuedMessage[], draft: string): string {
  return [...unread, ...queue.map((m) => m.text), draft].map((t) => t.trim()).filter(Boolean).join("\n\n");
}

export function editQueued(queue: QueuedMessage[], id: string, text: string): QueuedMessage[] {
  return queue.map((m) => (m.id === id ? { ...m, text } : m)).filter((m) => m.text.trim() || m.screenshot);
}

export function removeQueued(queue: QueuedMessage[], id: string): QueuedMessage[] {
  return queue.filter((m) => m.id !== id);
}
