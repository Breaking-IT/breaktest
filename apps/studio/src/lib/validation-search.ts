// Search in a validation: the results whose name, address, headers or bodies hold a text, with
// the number of hits and a short excerpt around the first. It runs where the whole results are
// (the main window), a slice at a time, so the window stays responsive on thousands of results
// with megabytes of body each, and it stops when a newer search starts.
import type { Sample } from "./backend.ts";

export type SearchQuery = { text: string; caseSensitive: boolean };
/** Where in a result a hit is, in the order they are searched. */
export type SearchField = "name" | "url" | "requestHeaders" | "requestBody" | "responseHeaders" | "responseBody";
export const SEARCH_FIELDS: readonly SearchField[] = ["name", "url", "requestHeaders", "requestBody", "responseHeaders", "responseBody"];
/** A result that matches: its place in `samples`, its hits (counted up to `HIT_CAP` per field),
 * where the first is, and the text around it. */
export type SearchMatch = { index: number; hits: number; capped: boolean; field: SearchField; offset: number; before: string; match: string; after: string };
/** What a search has found so far: `searched` of `total` results looked at. */
export type SearchProgress = { matches: SearchMatch[]; searched: number; total: number; done: boolean };

/** Hits counted in one field at most: past it the count says "or more". */
export const HIT_CAP = 10_000;
/** Characters of an excerpt on each side of the hit. */
export const EXCERPT = 40;
/** A body is scanned this many characters at a time, so no single step takes long. */
export const CHUNK = 1 << 20;

const escape = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
/** The expression of a query: the text as written, ignoring case unless asked not to. */
export function queryPattern(query: SearchQuery): RegExp {
  return new RegExp(escape(query.text), query.caseSensitive ? "g" : "gi");
}

/** The text of `field` of a result, when it has one. */
export function fieldText(sample: Sample, field: SearchField): string | null {
  const value = (sample as Record<string, unknown>)[field];
  return typeof value === "string" && value.length ? value : null;
}

/** One line of text around `start..end` of `text`: at most `EXCERPT` characters each side,
 * line breaks and tabs as spaces. */
export function excerpt(text: string, start: number, end: number): { before: string; match: string; after: string } {
  const flat = (s: string) => s.replace(/[\r\n\t]+/g, " ");
  const from = Math.max(0, start - EXCERPT), to = Math.min(text.length, end + EXCERPT);
  return { before: (from > 0 ? "…" : "") + flat(text.slice(from, start)), match: flat(text.slice(start, Math.min(end, start + 200))), after: flat(text.slice(end, to)) + (to < text.length ? "…" : "") };
}

/** The hits of `re` in `text` from `from`, up to `cap`, one chunk at a time: a step per chunk,
 * so a caller can stop between them. Hits do not overlap; one across the end of a chunk counts
 * in the chunk it starts in. Gives the first hit's place and the count when done; `onHit`
 * gets the start of each. */
export function* countHits(text: string, re: RegExp, length: number, cap = HIT_CAP, onHit?: (at: number) => void): Generator<void, { first: number; end: number; hits: number }> {
  let first = -1, end = -1, hits = 0, at = 0;
  const overlap = Math.max(0, length - 1);
  while (at < text.length && hits < cap) {
    const stop = Math.min(text.length, at + CHUNK);
    const chunk = stop - at >= text.length ? text : text.slice(at, stop + overlap);
    re.lastIndex = 0;
    let next = stop;
    for (let m = re.exec(chunk); m; m = re.exec(chunk)) {
      if (m.index >= stop - at) break;
      if (m[0].length === 0) { re.lastIndex++; continue; }
      if (first < 0) { first = at + m.index; end = first + m[0].length; }
      onHit?.(at + m.index);
      next = Math.max(next, at + m.index + m[0].length);
      if (++hits >= cap) break;
    }
    at = next;
    if (at < text.length) yield;
  }
  return { first, end, hits };
}

/** Looks through `samples` for `query` a step at a time (at most a chunk of one field). A step
 * gives a match when a result that matches is done, else how many results are done. */
export function* searchSteps(samples: readonly (Sample | { flow: string })[], query: SearchQuery): Generator<SearchMatch | number, void> {
  if (!query.text) return;
  const re = queryPattern(query);
  for (let index = 0; index < samples.length; index++) {
    const sample = samples[index];
    if ("flow" in sample) { yield index + 1; continue; }
    let found: SearchMatch | null = null;
    for (const field of SEARCH_FIELDS) {
      const text = fieldText(sample, field);
      if (!text) continue;
      const count = countHits(text, re, query.text.length);
      let step = count.next();
      while (!step.done) { yield index; step = count.next(); }
      const { first, end, hits } = step.value;
      if (!hits) continue;
      if (found) { found.hits += hits; found.capped ||= hits >= HIT_CAP; }
      else found = { index, hits, capped: hits >= HIT_CAP, field, offset: first, ...excerpt(text, first, end) };
    }
    yield found ?? index + 1;
  }
}

/** Runs a search off the window's critical path: steps for `budgetMs` at a time, then gives
 * the window its turn (`pause`). `update` gets what was found after each slice and at the
 * end. The result stops the search. */
export function runSearch(samples: readonly (Sample | { flow: string })[], query: SearchQuery, update: (progress: SearchProgress) => void,
  { budgetMs = 8, pause = (go: () => void) => { setTimeout(go, 0); }, now = () => performance.now() }: { budgetMs?: number; pause?: (go: () => void) => void; now?: () => number } = {}): () => void {
  let stopped = false, searched = 0;
  const matches: SearchMatch[] = [], total = samples.length, steps = searchSteps(samples, query);
  const slice = () => {
    if (stopped) return;
    const until = now() + budgetMs;
    for (;;) {
      const step = steps.next();
      if (step.done) { update({ matches: matches.slice(), searched: total, total, done: true }); return; }
      if (typeof step.value === "number") searched = step.value;
      else { matches.push(step.value); searched = step.value.index + 1; }
      if (now() >= until) break;
    }
    update({ matches: matches.slice(), searched, total, done: false });
    pause(slice);
  };
  pause(slice);
  return () => { stopped = true; };
}

/** The match to go to from `at` (-1 for none yet), `delta` places on, round the list. */
export function stepMatch(count: number, at: number, delta: number): number {
  if (!count) return -1;
  if (at < 0) return delta > 0 ? 0 : count - 1;
  return (at + delta + count) % count;
}

/** The inspector tab that shows a hit in `field`. */
export function tabOf(field: SearchField): "request" | "response" {
  return field === "requestHeaders" || field === "requestBody" ? "request" : "response";
}
