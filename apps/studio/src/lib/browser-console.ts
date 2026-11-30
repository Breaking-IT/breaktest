// The browser console of a validation: what each transaction's pages logged, and the lines
// that explain a failed request of the browser (Chromium says why CORS refused a response only
// in its console).

import type { BrowserConsoleEvent, Sample } from "./backend.ts";

export type ConsoleCounts = { errors: number; warnings: number; total: number };

/** The console lines of a transaction, in the order they came. */
export function transactionConsole(entries: readonly BrowserConsoleEvent[] | undefined, transactionId: string | null | undefined): BrowserConsoleEvent[] {
  if (!entries?.length || !transactionId) return [];
  return entries.filter((entry) => entry.transactionId === transactionId);
}

export function consoleCounts(entries: readonly BrowserConsoleEvent[]): ConsoleCounts {
  let errors = 0, warnings = 0;
  for (const entry of entries) {
    if (entry.level === "error") errors++;
    else if (entry.level === "warning") warnings++;
  }
  return { errors, warnings, total: entries.length };
}

/** How long before a request started and after it ended a line counts as at the same time. */
export const NEAR_MS = { before: 50, after: 250 };

/** The lines about a failed request of the browser: those that name its URL (Chromium's CORS
 * explanation, "Failed to load resource"), then the errors and warnings of its transaction
 * that came while it ran or just after. At most `max`. */
export function relatedConsole(entries: readonly BrowserConsoleEvent[] | undefined, sample: Pick<Sample, "url" | "startMs" | "ms" | "transactionId">, max = 8): BrowserConsoleEvent[] {
  if (!entries?.length) return [];
  const url = sample.url ?? "";
  const naming = url ? entries.filter((entry) => entry.url === url || entry.text.includes(url)) : [];
  const out = naming.slice(0, max);
  const start = sample.startMs;
  if (start == null || out.length >= max) return out;
  const end = start + (Number.isFinite(sample.ms) ? sample.ms : 0);
  for (const entry of entries) {
    if (out.length >= max) break;
    if (out.includes(entry) || (entry.level !== "error" && entry.level !== "warning")) continue;
    if (sample.transactionId && entry.transactionId && entry.transactionId !== sample.transactionId) continue;
    if (entry.startMs >= start - NEAR_MS.before && entry.startMs <= end + NEAR_MS.after) out.push(entry);
  }
  return out.sort((a, b) => a.startMs - b.startMs);
}

/** Where a line came from: `url:line`, or the URL alone. */
export function consoleSource(entry: Pick<BrowserConsoleEvent, "url" | "line">): string {
  if (!entry.url) return "";
  return entry.line ? `${entry.url}:${entry.line}` : entry.url;
}

/** A line's time from the start of its transaction, `+12 ms`, or "" without one. */
export function consoleOffset(entry: Pick<BrowserConsoleEvent, "startMs">, transactionStartMs: number | null | undefined): string {
  if (transactionStartMs == null || !Number.isFinite(entry.startMs)) return "";
  const ms = Math.max(0, entry.startMs - transactionStartMs);
  return ms >= 1000 ? `+${(ms / 1000).toFixed(2)} s` : `+${ms.toFixed(0)} ms`;
}

/** Where a browser request went, as the details show it: `→ 203.0.113.5:443 (IPv4)`, or why
 * there is no address: Chromium gives none for a request that got no response. */
export function destinationText(sample: Pick<Sample, "error" | "status">, destination: string | null | undefined): string {
  if (destination) {
    const family = destination.startsWith("[") ? "IPv6" : /^\d+\.\d+\.\d+\.\d+:/.test(destination) ? "IPv4" : "";
    return `${destination}${family ? ` (${family})` : ""}`;
  }
  const unconnected = / · no connection to (\S+( \(IPv[46]\))?)/.exec(sample.error ?? "");
  if (unconnected) return `${unconnected[1]} (no connection)`;
  return sample.status ? "Unavailable" : "Unavailable: no response, so the browser reports no address";
}
