// The chat's tabs: each tab is a conversation of its own with its own agent process. Studio
// keeps the list per project (`.bt/chats/<plan>/index.json`): which conversations exist, which
// are open as tabs and which tab was shown last. A closed conversation can be reopened.

import type { ConfirmRequest } from "./confirm.ts";

/** One conversation, as the backend lists it (`agent_chats`). */
export type ChatEntry = { id: string; title: string; renamed?: boolean; agent: string; created: number; updated: number };
export type ChatIndex = { chats: ChatEntry[]; open: string[]; active: string | null };
/** What a tab shows in the strip: waiting for a permission answer, working, a finished turn not
 * yet seen, or nothing. */
export type TabStatus = "permission" | "working" | "unread" | "idle";
export type TabAction = "new" | "close" | "next" | "previous";
/** What a tab tells the strip: its agent, whether it works or asks, and its first message. */
export type TabReport = { agent: string; running: boolean; pending: number; firstPrompt?: string };

export const emptyIndex = (): ChatIndex => ({ chats: [], open: [], active: null });

/** A tab's automatic title: the first line of its first message, at most 48 characters, cut at
 * a word (as the backend names it). */
export function autoTitle(prompt: string): string {
  const line = prompt.split("\n").map((l) => l.trim()).find((l) => l) ?? "";
  const words = line.split(/\s+/).filter(Boolean).join(" ");
  const chars = [...words];
  if (chars.length <= 48) return words;
  let cut = chars.slice(0, 47).join("");
  const space = cut.lastIndexOf(" ");
  if (space > 24) cut = cut.slice(0, space);
  return `${cut.trimEnd()}…`;
}

/** The name a tab shows: the user's, else its first message's, else "New chat". */
export function tabTitle(entry: Pick<ChatEntry, "title"> | undefined, firstPrompt?: string): string {
  return entry?.title || (firstPrompt ? autoTitle(firstPrompt) : "") || "New chat";
}

export function tabStatus(o: { running: boolean; pending: number; unread: boolean }): TabStatus {
  if (o.pending) return "permission";
  if (o.running) return "working";
  return o.unread ? "unread" : "idle";
}

/** The tab `step` places from the active one, around the ends. */
export function neighbour(open: string[], active: string | null, step: number): string | null {
  if (!open.length) return null;
  const at = active ? open.indexOf(active) : -1;
  return open[(((at < 0 ? 0 : at + step) % open.length) + open.length) % open.length];
}

/** A turn that ends in a tab the user is not looking at leaves the tab unread. */
export function becomesUnread(o: { wasRunning: boolean; running: boolean; seen: boolean }): boolean {
  return o.wasRunning && !o.running && !o.seen;
}

/** The chat's keyboard shortcuts (while the chat panel has the keys): ⌘/Ctrl+T a new tab,
 * ⌘/Ctrl+W closes the tab, Ctrl+Tab and Ctrl+Shift+Tab or ⌘/Ctrl+Shift+] and [ the next and
 * previous tab. */
export function tabShortcut(e: { key: string; code?: string; metaKey: boolean; ctrlKey: boolean; shiftKey: boolean; altKey: boolean }): TabAction | null {
  if (e.altKey) return null;
  if (e.ctrlKey && e.key === "Tab") return e.shiftKey ? "previous" : "next";
  if (!(e.metaKey || e.ctrlKey)) return null;
  const key = e.key.toLowerCase();
  if (!e.shiftKey && key === "t") return "new";
  if (!e.shiftKey && key === "w") return "close";
  if (e.shiftKey && (e.code === "BracketRight" || key === "}" || key === "]")) return "next";
  if (e.shiftKey && (e.code === "BracketLeft" || key === "{" || key === "[")) return "previous";
  return null;
}

/** The closed conversations, the most recently used first. */
export function closedChats(index: ChatIndex): ChatEntry[] {
  return index.chats.filter((c) => !index.open.includes(c.id)).sort((a, b) => b.updated - a.updated);
}

/** The question before closing a tab whose agent works or waits for an answer; null when it
 * can close at once. */
export function closeQuestion(title: string, agent: string, status: TabStatus): ConfirmRequest | null {
  const ask = (why: string): ConfirmRequest => ({ title: `Close "${title}" and stop ${agent}?`, message: why, confirm: "Close and stop", danger: true });
  if (status === "working") return ask(`"${title}" is still working.`);
  if (status === "permission") return ask(`"${title}" is waiting for your answer to a permission request.`);
  return null;
}

/** The browser preview keeps its tabs in memory, as the backend would. */
export function previewIndex(index: ChatIndex, change: { add?: ChatEntry; close?: string; active?: string }): ChatIndex {
  let { chats, open, active } = index;
  if (change.add) {
    const at = active ? open.indexOf(active) + 1 : open.length;
    chats = [...chats, change.add];
    open = [...open.slice(0, at || open.length), change.add.id, ...open.slice(at || open.length)];
    active = change.add.id;
  }
  if (change.close) {
    const at = open.indexOf(change.close);
    open = open.filter((id) => id !== change.close);
    if (active === change.close) active = open[at] ?? open[at - 1] ?? null;
  }
  if (change.active && open.includes(change.active)) active = change.active;
  return { chats, open, active };
}
