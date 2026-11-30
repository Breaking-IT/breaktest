// The validation result list: which transactions show collapsed, and when the list follows
// the newest result.

import type { WaterfallGroup } from "./result-timing.ts";
import { browserRequest } from "./validation-state.ts";

/** A transaction is done when its own result arrived; requests outside a transaction never are. */
export function finished(group: WaterfallGroup): boolean {
  return group.transaction !== undefined;
}

/** Whether the transaction, or one of its requests, failed. A failed request of the browser
 * does not count: it fails only itself, and its row says so. */
export function failed(group: WaterfallGroup): boolean {
  return (group.transaction !== undefined && !group.transaction.ok) || group.requests.some((request) => !request.ok && !browserRequest(request));
}

/** Collapsed unless chosen otherwise: a transaction that finished without a failure. */
export function autoCollapsed(group: WaterfallGroup): boolean {
  return finished(group) && !failed(group);
}

/** Whether a group shows collapsed: what the user chose for it, else the rule. */
export function isCollapsed(group: WaterfallGroup, manual: { get(id: string): boolean | undefined }): boolean {
  return manual.get(group.id) ?? autoCollapsed(group);
}

/** `ok`, `failed`, or `running` for a transaction whose result is still to come. */
export function groupStatus(group: WaterfallGroup, running: boolean): "ok" | "failed" | "running" {
  if (failed(group)) return "failed";
  return finished(group) || !running ? "ok" : "running";
}

/** Where a scrolling list is: its scroll offset, the height of its content and of its view. */
export type Scroll = { top: number; height: number; viewport: number };
/** Following the newest row: paused while the user has scrolled away from the bottom. `top` is
 * the offset at the last scroll, to tell scrolling up from the content growing. */
export type Follow = { paused: boolean; top: number };

export const FOLLOW_SLACK = 24;
export function atBottom(scroll: Scroll, slack = FOLLOW_SLACK): boolean {
  return scroll.height - scroll.viewport - scroll.top <= slack;
}

/** After a scroll: at the bottom the list follows again; scrolling up away from it pauses.
 * A scroll that only shows the content grew (not at the bottom, not upward) changes nothing. */
export function followAfterScroll(follow: Follow, scroll: Scroll): Follow {
  if (atBottom(scroll)) return { paused: false, top: scroll.top };
  return { paused: follow.paused || scroll.top < follow.top, top: scroll.top };
}

/** Whether a new row is scrolled into view. */
export function follows(enabled: boolean, follow: Follow): boolean {
  return enabled && !follow.paused;
}
