// The compact response view beside the builders: where a match or a tested part is on screen,
// and what a click or a selection there picks.

import type { Laid } from "./format-body.ts";
import { jsonValues, menuHeadSelection, type ResponseSelection } from "./response-actions.ts";
import type { Place, PreviewResponse } from "./rule-preview.ts";
import type { PickedPart } from "./rule-builder.ts";

/** The head as shown: the status line, then the header lines. */
export function headText(response: PreviewResponse): { text: string; lineStarts: number[] } {
  const status = `${response.httpVersion && /^HTTP\//i.test(response.httpVersion) ? response.httpVersion.toUpperCase() : "HTTP/1.1"} ${response.status}${response.statusText ? ` ${response.statusText}` : ""}`;
  const lines = [status, ...response.headers];
  const lineStarts: number[] = [];
  let at = 0;
  for (const line of lines) { lineStarts.push(at); at += line.length + 1; }
  return { text: lines.join("\n"), lineStarts };
}

/** Where raw offsets of a laid-out body are on screen. */
export function toShown(laid: Laid, start: number, end: number): { start: number; end: number } | null {
  const pieces = laid.pieces;
  const first = pieces.find((p) => p.raw + p.rawLength > start);
  let last = null;
  for (const p of pieces) { if (p.raw < end) last = p; else break; }
  if (!first || !last) return null;
  const within = (p: typeof first, raw: number) => (p.rawLength === p.length ? p.at + Math.max(0, Math.min(p.length, raw - p.raw)) : raw <= p.raw ? p.at : p.at + p.length);
  const s = within(first, start), e = within(last, end);
  return e >= s ? { start: s, end: e } : null;
}

export type Mark = { start: number; end: number; cls: string };
export type Segment = { text: string; cls: string | null };

/** Text cut into pieces at the marks (the first mark wins where they overlap). */
export function segments(text: string, marks: Mark[]): Segment[] {
  const sorted = marks.filter((m) => m.end > m.start && m.start < text.length).sort((a, b) => a.start - b.start);
  const out: Segment[] = [];
  let at = 0;
  for (const mark of sorted) {
    const start = Math.max(mark.start, at), end = Math.min(mark.end, text.length);
    if (end <= start) continue;
    if (start > at) out.push({ text: text.slice(at, start), cls: null });
    out.push({ text: text.slice(start, end), cls: mark.cls });
    at = end;
  }
  if (at < text.length) out.push({ text: text.slice(at), cls: null });
  return out;
}

/** Places in the response as marks in the head and the body as shown. */
export function marksFor(places: { place: Place; cls: string }[], response: PreviewResponse, laid: Laid | null): { head: Mark[]; body: Mark[] } {
  const { lineStarts } = headText(response);
  const head: Mark[] = [], body: Mark[] = [];
  for (const { place, cls } of places) {
    if (place.in === "header") {
      const line = response.headers[place.line];
      if (line === undefined) continue;
      const colon = line.indexOf(":"), rest = line.slice(colon + 1), valueAt = lineStarts[place.line + 1] + colon + 1 + (rest.length - rest.trimStart().length);
      head.push({ start: valueAt + place.start, end: valueAt + place.end, cls });
    } else if (laid) {
      const shown = toShown(laid, place.start, place.end);
      if (shown) body.push({ ...shown, cls });
    } else body.push({ start: place.start, end: place.end, cls });
  }
  return { head, body };
}

/** What a click at `offset` of the head picks: the status, a header's presence (on its name)
 * or its whole value. */
export function clickInHead(head: string, offset: number): PickedPart | null {
  const lineStart = head.lastIndexOf("\n", offset - 1) + 1;
  let lineEnd = head.indexOf("\n", offset);
  if (lineEnd < 0) lineEnd = head.length;
  const line = head.slice(lineStart, lineEnd);
  if (!line.trim()) return null;
  const colon = line.indexOf(":", line.startsWith(":") ? 1 : 0);
  if (colon >= 0 && offset - lineStart <= colon && !/^HTTP\//.test(line)) return { selection: { part: "headerName", name: line.slice(0, colon).trim() }, text: line.slice(0, colon).trim() };
  const selection = menuHeadSelection(head, lineStart, lineEnd);
  return selection ? { selection, text: head.slice(lineStart, lineEnd) } : null;
}

/** What a click at raw offset `offset` of a JSON body picks: the innermost string or number
 * (or true, false, null) there. */
export function clickInJson(body: string, offset: number, contentType: string): PickedPart | null {
  const spans = jsonValues(body);
  if (!spans) return null;
  const hit = spans.filter((s) => s.kind !== "container" && offset >= s.start && offset <= s.end).sort((a, b) => (a.end - a.start) - (b.end - b.start))[0];
  if (!hit) return null;
  const [start, end] = hit.kind === "string" ? [hit.start + 1, hit.end - 1] : [hit.start, hit.end];
  if (hit.kind === "literal") return { selection: { part: "body", body, start: hit.start, end: hit.end, contentType }, text: body.slice(hit.start, hit.end) };
  const selection: ResponseSelection = { part: "body", body, start, end, contentType };
  return { selection, text: body.slice(start, end) };
}
