// What a run's error list shows of each error: a failed request, or a failed browser
// transaction, which the results store keeps without a code or times, with its error, its page
// URL and the hash of its screenshot (bt-results' `latest_errors`).

import type { MetricsPrecision, RunError, Screenshot } from "./backend.ts";
import { UNCLASSIFIED } from "./live-chart.ts";

/** A failed browser transaction, not a request. */
export function isTransactionError(error: Pick<RunError, "kind">): boolean {
  return error.kind === "transaction";
}

/** The series of the errors chart ("Errors by type") the error counts in: its type, as the
 * engine and the results store name it with bt-sink's `error_type`. */
export function errorSeries(error: Pick<RunError, "errorType">): string {
  return error.errorType || UNCLASSIFIED;
}

/** The errors of the chart's picked series (`null`: all of them). */
export function errorsOfTypes<T extends Pick<RunError, "errorType">>(errors: T[], types: readonly string[] | null): T[] {
  return types ? errors.filter((error) => types.includes(errorSeries(error))) : errors;
}

/** A filtered history query can lag the live feed and omit response bodies.
 * Keep whole live rows in preference to their stored copies. Count matches so
 * simultaneous failures of the same request still appear separately. */
export function latestErrors(live: RunError[], stored: RunError[]): RunError[] {
  const key = (e: RunError) => JSON.stringify([e.endMs, e.kind, e.name, e.status, e.transaction ?? "", e.url ?? ""]);
  const copies = new Map<string, number>();
  for (const row of live) {
    const id = key(row);
    copies.set(id, (copies.get(id) ?? 0) + 1);
  }
  const rows = [...live];
  for (const row of stored) {
    const id = key(row), count = copies.get(id) ?? 0;
    if (count) copies.set(id, count - 1);
    else rows.push(row);
  }
  return rows.sort((a,b) => b.endMs - a.endMs).slice(0, 20);
}

/** Every series of the chart is switched off: the list shows no error. (`null` is all of them;
 * the results store and the engine read an empty list as all too, so they are not asked.) */
export function nothingPicked(types: readonly string[] | null): boolean {
  return types !== null && types.length === 0;
}

/** What the list says it shows of the chart's picked series: `Timeout`, `Timeout and DNS`, … */
export function typesText(types: readonly string[]): string {
  return types.length > 3 ? `${types.length} error types` : types.length > 1 ? `${types.slice(0, -1).join(", ")} and ${types.at(-1)}` : types[0] ?? "";
}

/** The error's first line: what the list's Reason column shows; the details show it whole. */
export function reasonLine(error: Pick<RunError, "error">): string {
  return (error.error ?? "").split("\n")[0].trim();
}

/** A time in milliseconds as the details show it, `—` when there is none (a transaction's). */
export function millisText(ms: number | null | undefined): string {
  return typeof ms === "number" && Number.isFinite(ms) ? `${ms.toLocaleString()} ms` : "—";
}

/** Live connection diagnostics keep their full precision. Truncate like stored connect times. */
export function connectTime(error: RunError, precision: MetricsPrecision = "milliseconds"): number | null {
  const ms = error.responseStats?.connectionMs ?? error.connectMs;
  if (ms == null || !Number.isFinite(ms)) return null;
  return precision === "microseconds" ? ms : Math.trunc(ms);
}

/** Width and height of a PNG, JPEG or WebP image from its first bytes. */
export function imageSize(bytes: Uint8Array): [number, number] | null {
  const be16 = (at: number) => at + 1 < bytes.length ? (bytes[at] << 8) | bytes[at + 1] : NaN;
  if (bytes.length >= 24 && bytes[0] === 0x89 && bytes[1] === 0x50 && bytes[12] === 0x49 && bytes[13] === 0x48) {
    const be32 = (at: number) => ((bytes[at] << 24) >>> 0) + (bytes[at + 1] << 16) + (bytes[at + 2] << 8) + bytes[at + 3];
    return [be32(16), be32(20)];
  }
  const ascii = (at: number, text: string) => [...text].every((c, i) => bytes[at + i] === c.charCodeAt(0));
  if (bytes.length >= 25 && ascii(0, "RIFF") && ascii(8, "WEBP")) {
    // WebP: a lossy (VP8), lossless (VP8L) or extended (VP8X) first chunk.
    const le = (at: number, n: number) => bytes.slice(at, at + n).reduce((sum, b, i) => sum + b * 2 ** (8 * i), 0);
    if (ascii(12, "VP8 ")) return bytes.length < 30 ? null : [le(26, 2) & 0x3fff, le(28, 2) & 0x3fff];
    if (ascii(12, "VP8L")) { const bits = le(21, 4); return [(bits & 0x3fff) + 1, ((bits >>> 14) & 0x3fff) + 1]; }
    if (ascii(12, "VP8X")) return [le(24, 3) + 1, le(27, 3) + 1];
    return null;
  }
  if (bytes[0] !== 0xff || bytes[1] !== 0xd8) return null;
  // JPEG: the segments up to the first start of frame, whose header holds height and width.
  let at = 2;
  while (at + 8 < bytes.length && bytes[at] === 0xff) {
    const marker = bytes[at + 1];
    if (marker >= 0xc0 && marker <= 0xcf && marker !== 0xc4 && marker !== 0xc8 && marker !== 0xcc) return [be16(at + 7), be16(at + 5)];
    at += 2 + be16(at + 2);
  }
  return null;
}

/** A stored screenshot (`{ mimeType, base64 }`) as the screenshot view takes it. */
export function storedScreenshot(stored: { mimeType: string; base64: string }): Screenshot {
  // Enough of the image for its header (a JPEG's frame can come after its tables), cut at a
  // multiple of 4 characters, so still valid base64.
  let head = "";
  try { head = atob(stored.base64.slice(0, 87_384)); } catch { /* not base64: no size */ }
  const bytes = Uint8Array.from(head, (c) => c.charCodeAt(0));
  const [width, height] = imageSize(bytes) ?? [0, 0];
  const padding = stored.base64.endsWith("==") ? 2 : stored.base64.endsWith("=") ? 1 : 0;
  return { mimeType: stored.mimeType, width, height, size: Math.floor(stored.base64.length * 3 / 4) - padding, base64: stored.base64 };
}
