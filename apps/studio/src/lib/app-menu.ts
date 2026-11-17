// The application menu's link to the window: the same action can arrive from the menu and from
// the keyboard shortcut the menu shows. Some platforms deliver both for one key press; the
// second delivery of an action within a moment, from the other source, is dropped. Repeats from
// the same source are deliberate and run.

import type { RecentPlan } from "./recent-plans";

export function menuDispatcher(actions: Record<string, () => unknown>, now: () => number = () => Date.now(), window = 300) {
  let last = { id: "", source: "", at: -Infinity };
  return (id: string, source: "menu" | "keyboard" = "keyboard"): boolean => {
    const action = actions[id];
    if (!action) return false;
    const at = now();
    if (last.id === id && last.source !== source && at - last.at < window) return false;
    last = { id, source, at };
    void action();
    return true;
  };
}

/** The item of Open Recent a menu id names (`recent:<index>`). */
export function recentTarget(id: string, recent: RecentPlan[]): string | null {
  const match = /^recent:(\d+)$/.exec(id);
  return match ? (recent[Number(match[1])]?.path ?? null) : null;
}

/** A flow id from a recording's file name: lowercase words joined by `-`. */
export function flowIdFor(name: string, taken: string[] = []): string {
  const base = name.replace(/\.har$/i, "").toLowerCase().replace(/[^a-z0-9_]+/g, "-").replace(/^-+|-+$/g, "") || "recorded";
  let id = base;
  for (let n = 2; taken.includes(id); n++) id = `${base}-${n}`;
  return id;
}

/** The flow ids a new flow of the open project cannot take, from its outline's flows: a YAML
 * flow by its id, a TypeScript flow (`flows/shop.ts#shop`) by its file's name and its export. */
export function takenFlowIds(flows: string[]): string[] {
  return flows.flatMap((flow) => {
    const at = flow.lastIndexOf("#");
    return at < 0 ? [flow] : [flow.slice(0, at).replace(/^.*[\\/]/, "").replace(/\.[^.]*$/, ""), flow.slice(at + 1)];
  });
}

/** The file an import adds to the project of `manifest` as the flow `id`. */
export function projectFlowFile(manifest: string, id: string): string {
  return `flows/${id || "…"}.${/\.[cm]?[jt]s$/.test(manifest) ? "ts" : "yaml"}`;
}
