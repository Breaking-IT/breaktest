// A body as rows of a fixed height for a viewer that draws only the rows in view: each line of
// the text is cut into rows of at most `cols` characters (a megabyte on one line is many short
// rows, so no element holds much text), and a place in the text maps to its row and back. The
// whole text stays; only the rows on screen are drawn.
import { countHits, queryPattern, type SearchQuery } from "./validation-search.ts";

/** Where each line of `text` starts. */
export function lineStarts(text: string): Uint32Array {
  let starts = new Uint32Array(1024), count = 1;
  for (let at = text.indexOf("\n"); at >= 0; at = text.indexOf("\n", at + 1)) {
    if (count === starts.length) { const more = new Uint32Array(starts.length * 2); more.set(starts); starts = more; }
    starts[count++] = at + 1;
  }
  return starts.slice(0, count);
}

/** The first index of a sorted list whose value is above `value`, less one: the entry that holds it. */
function holding(list: ArrayLike<number>, value: number, count = list.length): number {
  let lo = 0, hi = count;
  while (lo < hi) { const mid = (lo + hi) >>> 1; if (list[mid] <= value) lo = mid + 1; else hi = mid; }
  return lo - 1;
}

/** The rows of a text at a width of `cols` characters. */
export class BodyRows {
  readonly text: string;
  readonly cols: number;
  private starts: Uint32Array;
  /** The first row of each line, and the number of rows after the last. */
  private firstRow: Float64Array;
  constructor(text: string, cols: number, starts: Uint32Array = lineStarts(text)) {
    this.text = text;
    this.cols = Math.max(1, Math.floor(cols));
    this.starts = starts;
    this.firstRow = new Float64Array(starts.length + 1);
    for (let line = 0; line < starts.length; line++) {
      const length = this.lineEnd(line) - starts[line];
      this.firstRow[line + 1] = this.firstRow[line] + Math.max(1, Math.ceil(length / this.cols));
    }
  }
  /** The line starts, to make rows of the same text at another width without reading it again. */
  get lineStarts(): Uint32Array { return this.starts; }
  get lines(): number { return this.starts.length; }
  get count(): number { return this.firstRow[this.starts.length]; }
  /** The end of line `line`, before its line break. */
  private lineEnd(line: number): number {
    const end = line + 1 < this.starts.length ? this.starts[line + 1] - 1 : this.text.length;
    return end > this.starts[line] && this.text.charCodeAt(end - 1) === 13 ? end - 1 : end;
  }
  /** The text of row `row`: from where to where, and whether it ends its line. */
  row(row: number): { from: number; to: number; last: boolean } {
    const line = Math.max(0, holding(this.firstRow, row, this.starts.length));
    const from = this.starts[line] + (row - this.firstRow[line]) * this.cols, end = this.lineEnd(line);
    const to = Math.min(end, from + this.cols);
    return { from, to, last: to >= end };
  }
  /** The row that holds place `at` of the text. */
  rowOf(at: number): number {
    const line = Math.max(0, holding(this.starts, Math.min(Math.max(0, at), this.text.length)));
    const within = Math.min(at - this.starts[line], Math.max(0, this.lineEnd(line) - this.starts[line] - 1));
    return this.firstRow[line] + Math.max(0, Math.floor(within / this.cols));
  }
}

/** Taller than this, a scrolled list is drawn at a scale: browsers do not lay out an element of
 * millions of pixels. */
export const MAX_HEIGHT = 8_000_000;

/** What of `rows` rows of `rowHeight` to draw for a view of `viewHeight` scrolled to `scrollTop`:
 * the rows from `first` to `last` (`overscan` more each side), and where the first goes in the
 * scrolled element, which is `height` tall. */
export function rowWindow(rows: number, rowHeight: number, viewHeight: number, scrollTop: number, overscan = 10) {
  const real = rows * rowHeight;
  const height = Math.min(real, MAX_HEIGHT);
  // Scaled: the scrollbar's place is the same share of the rows.
  const ratio = real > height && height > viewHeight ? (real - viewHeight) / (height - viewHeight) : 1;
  const top = Math.max(0, scrollTop) * ratio;
  const first = Math.max(0, Math.floor(top / rowHeight) - overscan);
  const last = Math.min(rows, Math.ceil((top + viewHeight) / rowHeight) + overscan);
  return { first, last, height, ratio, offset: scrollTop - (top - first * rowHeight) };
}

/** Where to scroll for row `row` to be in the middle of a view of `viewHeight`. */
export function scrollFor(row: number, rows: number, rowHeight: number, viewHeight: number): number {
  const { ratio } = rowWindow(rows, rowHeight, viewHeight, 0);
  return Math.max(0, (row * rowHeight - (viewHeight - rowHeight) / 2) / ratio);
}

/** A row's text as parts, the hits in it marked: `hits` are the sorted starts of hits of
 * `length` characters, `current` the one stepped to. */
export function rowParts(text: string, from: number, to: number, hits: readonly number[], length: number, current: number): { text: string; hit: boolean; current: boolean }[] {
  if (!hits.length || length <= 0) return [{ text: text.slice(from, to), hit: false, current: false }];
  const parts: { text: string; hit: boolean; current: boolean }[] = [];
  let at = from;
  for (let i = Math.max(0, holding(hits, from - length)); i < hits.length && hits[i] < to; i++) {
    const start = Math.max(from, hits[i]), end = Math.min(to, hits[i] + length);
    if (end <= start || start < at) continue;
    if (start > at) parts.push({ text: text.slice(at, start), hit: false, current: false });
    parts.push({ text: text.slice(start, end), hit: true, current: i === current });
    at = end;
  }
  if (at < to || !parts.length) parts.push({ text: text.slice(at, to), hit: false, current: false });
  return parts;
}

/** Hits of a body's own search kept at most: past it the count says "or more". */
export const BODY_HIT_CAP = 100_000;

/** Finds the hits of `query` in the whole of `text`, a chunk at a time with the window's turn
 * between slices of `budgetMs`: `update` gets the sorted starts found so far, and whether it is
 * done. The result stops it. */
export function findInText(text: string, query: SearchQuery, update: (hits: number[], done: boolean) => void,
  { budgetMs = 8, pause = (go: () => void) => { setTimeout(go, 0); }, now = () => performance.now(), cap = BODY_HIT_CAP }: { budgetMs?: number; pause?: (go: () => void) => void; now?: () => number; cap?: number } = {}): () => void {
  let stopped = false;
  const hits: number[] = [];
  if (!query.text || !text) { update(hits, true); return () => {}; }
  const steps = countHits(text, queryPattern(query), query.text.length, cap, (at) => hits.push(at));
  const slice = () => {
    if (stopped) return;
    const until = now() + budgetMs;
    for (;;) {
      if (steps.next().done) { update(hits.slice(), true); return; }
      if (now() >= until) break;
    }
    update(hits.slice(), false);
    pause(slice);
  };
  slice();
  return () => { stopped = true; };
}
