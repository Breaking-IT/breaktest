// What a browser transaction cost the browser (the engine's `browserStats` and
// `browserLongFrame` events of a validation), as the "Page" tab of its details shows it: the
// main thread's time split into script, layout, style and the rest, the long frames that
// blocked it, the size of the DOM and the heap at the transaction's end, and what its page
// load transferred. Everything here is pure; the tab itself is PageStatsView.svelte.

import type { BrowserLongFrameEvent, BrowserPageStats, BrowserStatsEvent, LongFrameScript, Sample } from "./backend.ts";

/** The stats of one transaction, null when it has none (the last of them when it has several). */
export function transactionStats(stats: Readonly<Record<string, BrowserStatsEvent>> | undefined, transactionId: string | null | undefined): BrowserStatsEvent | null {
  if (!stats || !transactionId) return null;
  return Object.hasOwn(stats, transactionId) ? stats[transactionId] : null;
}

/** The long frames of one transaction in the order they started. A frame without a
 * transaction belongs to none. */
export function transactionLongFrames(frames: readonly BrowserLongFrameEvent[] | undefined, transactionId: string | null | undefined): BrowserLongFrameEvent[] {
  if (!frames?.length || !transactionId) return [];
  return frames.filter((frame) => frame.transactionId === transactionId).sort((a, b) => a.startMs - b.startMs);
}

/** A transaction's blocking time: the time over 50 ms per task, summed over its long frames. */
export function blockingMs(frames: readonly Pick<BrowserLongFrameEvent, "blockingMs">[]): number {
  return frames.reduce((sum, frame) => sum + (Number.isFinite(frame.blockingMs) ? frame.blockingMs : 0), 0);
}

/** What a transaction's heading says of its page stats, and its tooltip: the main thread's
 * time, or without stats the blocking time of its long frames; null when it has neither. */
export function pageBadge(stats: BrowserStatsEvent | null, frames: readonly Pick<BrowserLongFrameEvent, "blockingMs">[]): { text: string; title: string } | null {
  if (!stats && !frames.length) return null;
  const blocked = blockingMs(frames);
  const blocking = frames.length ? `${formatMs(blocked)} blocking in ${frames.length} long ${frames.length === 1 ? "frame" : "frames"}` : "no long frames";
  const task = stats && Number.isFinite(stats.cpu?.taskMs) ? Math.max(0, stats.cpu.taskMs) : null;
  const text = task !== null ? `CPU ${formatMs(task)}` : `Blocked ${formatMs(blocked)}`;
  const title = `${task !== null ? `The page's main thread worked ${formatMs(task)} in this transaction, ${blocking}` : `The page's main thread: ${blocking}`}. Select the transaction and open its Page tab`;
  return { text, title };
}

// ---- The main thread's time -----------------------------------------------------------------

export type CpuPart = { key: "script" | "layout" | "style" | "other"; label: string; ms: number; /** Of the task time, 0 to 100. */ percent: number; color: string; title?: string };
export type CpuSplit = { taskMs: number; otherMs: number; parts: CpuPart[] };

export const OTHER_TEXT = "Main-thread time that was neither script, layout nor style: painting, parsing, garbage collection and the browser's own work";

/** The task time split in script, layout, style and other. Script, layout and style are parts
 * of the task; what is left is "other" (never below 0, should the parts add up to more).
 * Percentages are of the task time, or of the parts' sum when that is the larger, so that
 * they add up to 100 and the bar they draw never overflows. */
export function cpuSplit(cpu: BrowserStatsEvent["cpu"]): CpuSplit {
  const num = (value: number) => (Number.isFinite(value) && value > 0 ? value : 0);
  const task = num(cpu.taskMs), script = num(cpu.scriptMs), layout = num(cpu.layoutMs), style = num(cpu.styleMs);
  const otherMs = Math.max(0, task - script - layout - style);
  const total = Math.max(task, script + layout + style);
  const percent = (ms: number) => (total > 0 ? (ms * 100) / total : 0);
  return {
    taskMs: task, otherMs,
    parts: [
      { key: "script", label: "Script", ms: script, percent: percent(script), color: "#f59e0b" },
      { key: "layout", label: "Layout", ms: layout, percent: percent(layout), color: "#6366f1" },
      { key: "style", label: "Style", ms: style, percent: percent(style), color: "#10b981" },
      { key: "other", label: "Other", ms: otherMs, percent: percent(otherMs), color: "#64748b", title: OTHER_TEXT },
    ],
  };
}

// ---- Formatting -----------------------------------------------------------------------------

/** Milliseconds as the results write them: `3.4 ms`, `120 ms`, `1.25 s`. */
export function formatMs(value: number): string {
  if (!Number.isFinite(value)) return "—";
  return value >= 1000 ? `${(value / 1000).toFixed(2)} s` : value >= 10 ? `${value.toFixed(0)} ms` : `${value.toFixed(1)} ms`;
}

/** A percentage without a decimal, `<1 %` for what rounds to nothing. */
export function formatPercent(value: number): string {
  if (!Number.isFinite(value) || value <= 0) return "0 %";
  return value < 1 ? "<1 %" : `${Math.round(value)} %`;
}

/** A count with thousands separators (`12,480`); a dash when there is none. */
export function formatCount(value: number | null | undefined): string {
  return value == null || !Number.isFinite(value) ? "—" : Math.round(value).toLocaleString("en-US");
}

/** Bytes as MiB with one decimal, as KiB with one decimal below 1 MiB, and plain bytes below 1 KiB. */
export function formatBytes(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value)) return "—";
  if (value >= 1048576) return `${(value / 1048576).toFixed(1)} MiB`;
  if (value >= 1024) return `${(value / 1024).toFixed(1)} KiB`;
  return `${Math.round(value)} B`;
}

// ---- Long frames ----------------------------------------------------------------------------

/** Shown in the table of long frames; the rest is "N more". */
export const MAX_LONG_FRAME_ROWS = 50;

export type LongFrameRow = { at: number | null; durationMs: number; blockingMs: number; cause: string; frame: BrowserLongFrameEvent };

/** The long frame's cause in a few words: what its longest script was (the function, else
 * what invoked it) and the file it came from; empty without a script. */
export function longFrameCause(frame: Pick<BrowserLongFrameEvent, "scripts">): string {
  const scripts = frame.scripts ?? [];
  if (!scripts.length) return "";
  let longest: LongFrameScript = scripts[0];
  for (const script of scripts) if ((script.durationMs ?? 0) > (longest.durationMs ?? 0)) longest = script;
  const name = longest.function?.trim() || longest.invoker?.trim() || "";
  const file = urlFile(longest.url);
  return name && file ? `${name} · ${file}` : name || file;
}

/** The last path segment of a URL, without its query or fragment: `app.js` of `https://x/a/app.js?v=3`. */
export function urlFile(url: string | null | undefined): string {
  if (!url) return "";
  const path = url.split(/[?#]/)[0].replace(/\/+$/, "");
  const segment = path.slice(path.lastIndexOf("/") + 1);
  // `https://host` alone has no path: its last segment would be the host.
  return /^[a-z][a-z0-9+.-]*:\/*[^/]*$/i.test(path) || /^[a-z][a-z0-9+.-]*:$/i.test(path) ? "" : segment;
}

/** The table's rows: the first `limit` frames in time order, `at` milliseconds after the
 * transaction's start (null when that is not known), and how many more there are. */
export function longFrameRows(frames: readonly BrowserLongFrameEvent[], start: number | null | undefined, limit = MAX_LONG_FRAME_ROWS): { rows: LongFrameRow[]; more: number } {
  const sorted = frames.slice().sort((a, b) => a.startMs - b.startMs);
  const rows = sorted.slice(0, limit).map((frame): LongFrameRow => ({
    at: start == null ? null : Math.max(0, frame.startMs - start),
    durationMs: frame.durationMs, blockingMs: frame.blockingMs, cause: longFrameCause(frame), frame,
  }));
  return { rows, more: Math.max(0, sorted.length - rows.length) };
}

// ---- DOM and memory -------------------------------------------------------------------------

export type PageRow = { key: string; label: string; title?: string; values: string[] };

export const NODES_TEXT = "Live DOM nodes in the page's process, text nodes included, and those of the page before until they are collected";

/** The rows of the DOM and memory table: one value per page, in the order of `pages`. The
 * event's `documents` and `frames` are left out: Chromium counts them over the page's whole
 * process, what is not collected yet included, which reads as wrong for a page without iframes. */
export function pageRows(pages: readonly BrowserPageStats[]): PageRow[] {
  const row = (key: string, label: string, value: (page: BrowserPageStats) => string, title?: string): PageRow => ({ key, label, title, values: pages.map(value) });
  return [
    row("elements", "Elements", (p) => formatCount(p.elements)),
    row("nodes", "Nodes", (p) => formatCount(p.nodes), NODES_TEXT),
    row("listeners", "Event listeners", (p) => formatCount(p.listeners)),
    row("heap", "JS heap used / total", (p) => `${formatBytes(p.heapUsed)} / ${formatBytes(p.heapTotal)}`),
  ];
}

// ---- What the page load transferred ---------------------------------------------------------

export type PageWeight = {
  requests: number; bytes: number;
  /** By resource type, most bytes first. */
  byType: { type: string; requests: number; bytes: number }[];
  /** What came from other hosts than the first document request's (the first request's when
   * there is no document); null when that cannot be told because a request has no URL. */
  otherHosts: { requests: number; bytes: number; host: string } | null;
};

/** What a request needs to be counted: the waterfall's group of a transaction has them. */
export type WeighedRequest = Pick<Sample, "received" | "resourceType" | "url" | "startMs" | "kind">;

const hostOf = (url: string | null | undefined): string | null => {
  if (!url) return null;
  try { return new URL(url).host || null; } catch { return null; }
};

/** The transaction's requests by what they transferred: the number and bytes received in
 * total and per resource type, and how much came from other hosts. Only wire requests count:
 * what the waterfall shows as rows. */
export function pageWeight(requests: readonly WeighedRequest[]): PageWeight {
  const wire = requests.filter((request) => request.kind === "request").slice().sort((a, b) => (a.startMs ?? 0) - (b.startMs ?? 0));
  const received = (request: WeighedRequest) => (Number.isFinite(request.received) ? request.received : 0);
  const types = new Map<string, { requests: number; bytes: number }>();
  let bytes = 0;
  for (const request of wire) {
    const type = request.resourceType || "other";
    const entry = types.get(type) ?? { requests: 0, bytes: 0 };
    entry.requests++; entry.bytes += received(request);
    types.set(type, entry);
    bytes += received(request);
  }
  const byType = [...types].map(([type, entry]) => ({ type, ...entry })).sort((a, b) => b.bytes - a.bytes || b.requests - a.requests || a.type.localeCompare(b.type));
  const first = wire.find((request) => request.resourceType === "document") ?? wire[0];
  const hosts = wire.map((request) => hostOf(request.url));
  const home = first ? hostOf(first.url) : null;
  let otherHosts: PageWeight["otherHosts"] = null;
  if (home && hosts.every((host) => host !== null)) {
    otherHosts = { requests: 0, bytes: 0, host: home };
    wire.forEach((request, i) => {
      if (hosts[i] === home) return;
      otherHosts!.requests++; otherHosts!.bytes += received(request);
    });
  }
  return { requests: wire.length, bytes, byType, otherHosts };
}
