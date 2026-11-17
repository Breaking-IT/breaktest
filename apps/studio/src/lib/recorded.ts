// What was recorded for a request (the store of recordings, docs/RECORDED-STORE.md): its
// shape, the line diff the compare view draws, and the edits that keep request ids (`id`, or the old `rec`) and recordings in step.

import { isMap, parseDocument, visit, type Node } from "yaml";
import { writeYaml } from "./yaml-write.ts";
import { volatileName } from "./header-diff.ts";

/** A recorded body: its text, or what is known about it when it is binary or was not kept. */
export type RecordedBody = { mimeType?: string; size: number; text?: string; truncated?: boolean; binary?: boolean; omitted?: string };
/** A recording as the backend hands it over; headers are `Name: value` lines. */
export type Recorded = {
  version: number;
  id: string;
  source?: string;
  startedAt?: string;
  request: { method: string; url: string; httpVersion?: string; headers: string[]; body: RecordedBody | null };
  response: { status: number; statusText?: string; httpVersion?: string; headers: string[]; body: RecordedBody | null };
  timings?: Record<string, number>;
};
/** How the store fits the plan: see `recorded::Status`. */
export type RecordedStatus = { dir: string; stored: [string, number][]; orphaned: string[]; missing: string[]; shared: string[]; planErrors: boolean };
/** A variable of the virtual user after a request, and whether that request set or changed it. */
export type Variable = { name: string; value: string; changed: boolean; truncated?: boolean };

// ---- Line diff ---------------------------------------------------------------------------

export type DiffLine = { op: "same" | "removed" | "added"; text: string };
/** A row of the side-by-side view: `left` is the recording, `right` the run. */
export type DiffRow = { kind: "same" | "changed" | "removed" | "added" | "skip"; left?: string; right?: string; leftNo?: number; rightNo?: number; skipped?: number };

/** The most edits the exact comparison looks for; past it the middle is shown as replaced. */
const MAX_EDITS = 3000;

/** Lines of `a` and `b` in order, marked as kept, removed (only in `a`) or added (only in `b`). */
export function diffLines(a: string[], b: string[], maxEdits = MAX_EDITS): DiffLine[] {
  let start = 0;
  while (start < a.length && start < b.length && a[start] === b[start]) start++;
  let endA = a.length, endB = b.length;
  while (endA > start && endB > start && a[endA - 1] === b[endB - 1]) { endA--; endB--; }
  const out: DiffLine[] = a.slice(0, start).map((text) => ({ op: "same", text }));
  out.push(...middle(a.slice(start, endA), b.slice(start, endB), maxEdits));
  for (let i = endA; i < a.length; i++) out.push({ op: "same", text: a[i] });
  return out;
}

/** Myers' shortest edit script, with a limit on the edits it looks for. */
function middle(a: string[], b: string[], maxEdits: number): DiffLine[] {
  const n = a.length, m = b.length;
  const replaced = (): DiffLine[] => [...a.map((text) => ({ op: "removed" as const, text })), ...b.map((text) => ({ op: "added" as const, text }))];
  if (n === 0 || m === 0) return replaced();
  const max = Math.min(n + m, maxEdits);
  const offset = max + 1;
  let v = new Int32Array(2 * max + 3);
  const trace: Int32Array[] = [];
  let found = -1;
  search: for (let d = 0; d <= max; d++) {
    trace.push(v.slice());
    for (let k = -d; k <= d; k += 2) {
      let x = k === -d || (k !== d && v[offset + k - 1] < v[offset + k + 1]) ? v[offset + k + 1] : v[offset + k - 1] + 1;
      let y = x - k;
      while (x < n && y < m && a[x] === b[y]) { x++; y++; }
      v[offset + k] = x;
      if (x >= n && y >= m) { found = d; break search; }
    }
  }
  if (found < 0) return replaced();
  const out: DiffLine[] = [];
  let x = n, y = m;
  for (let d = found; d > 0; d--) {
    const before = trace[d];
    const k = x - y;
    const down = k === -d || (k !== d && before[offset + k - 1] < before[offset + k + 1]);
    const previousK = down ? k + 1 : k - 1;
    const previousX = before[offset + previousK], previousY = previousX - previousK;
    while (x > previousX && y > previousY) { x--; y--; out.push({ op: "same", text: a[x] }); }
    if (down) { y--; out.push({ op: "added", text: b[y] }); } else { x--; out.push({ op: "removed", text: a[x] }); }
  }
  while (x > 0 && y > 0) { x--; y--; out.push({ op: "same", text: a[x] }); }
  return out.reverse();
}

/** Rows for two columns: a run of removed lines beside the added lines that replace it. */
export function sideBySide(lines: DiffLine[]): DiffRow[] {
  const rows: DiffRow[] = [];
  let leftNo = 0, rightNo = 0;
  for (let i = 0; i < lines.length; ) {
    if (lines[i].op === "same") { rows.push({ kind: "same", left: lines[i].text, right: lines[i].text, leftNo: ++leftNo, rightNo: ++rightNo }); i++; continue; }
    const removed: string[] = [], added: string[] = [];
    for (; i < lines.length && lines[i].op !== "same"; i++) (lines[i].op === "removed" ? removed : added).push(lines[i].text);
    for (let j = 0; j < Math.max(removed.length, added.length); j++) {
      const left = removed[j], right = added[j];
      rows.push(left !== undefined && right !== undefined ? { kind: "changed", left, right, leftNo: ++leftNo, rightNo: ++rightNo } : left !== undefined ? { kind: "removed", left, leftNo: ++leftNo } : { kind: "added", right, rightNo: ++rightNo });
    }
  }
  return rows;
}

/** Rows for one column: removed lines, then the added ones, between what stayed. */
export function unified(lines: DiffLine[]): DiffRow[] {
  let leftNo = 0, rightNo = 0;
  return lines.map((line) => line.op === "same" ? { kind: "same", left: line.text, right: line.text, leftNo: ++leftNo, rightNo: ++rightNo } : line.op === "removed" ? { kind: "removed", left: line.text, leftNo: ++leftNo } : { kind: "added", right: line.text, rightNo: ++rightNo });
}

/** Folds long stretches of unchanged rows, keeping `context` rows around each change. */
export function collapse(rows: DiffRow[], context = 3): DiffRow[] {
  const out: DiffRow[] = [];
  for (let i = 0; i < rows.length; ) {
    if (rows[i].kind !== "same") { out.push(rows[i++]); continue; }
    let end = i;
    while (end < rows.length && rows[end].kind === "same") end++;
    const head = i === 0 ? 0 : context, tail = end === rows.length ? 0 : context;
    if (end - i > head + tail + 1) {
      out.push(...rows.slice(i, i + head), { kind: "skip", skipped: end - i - head - tail }, ...rows.slice(end - tail, end));
    } else out.push(...rows.slice(i, end));
    i = end;
  }
  return out;
}

// ---- Bodies ------------------------------------------------------------------------------

export type BodyFormat = "json" | "markup" | "form" | "text";

export function bodyKind(text: string, contentType: string): BodyFormat {
  const type = contentType.toLowerCase();
  if (/json/.test(type) || (!type && /^\s*[[{]/.test(text))) return "json";
  if (/xml|html|svg/.test(type) || (!/javascript|css|plain/.test(type) && /^\s*<(\?xml|!doctype|[a-z][\w:-]*[\s>])/i.test(text))) return "markup";
  if (/x-www-form-urlencoded/.test(type)) return "form";
  return "text";
}

/** A JSON value as written: numbers keep their token, an object keeps every key, repeats too. */
type JsonNode = { kind: "atom"; text: string } | { kind: "array"; items: JsonNode[] } | { kind: "object"; pairs: { key: string; raw: string; value: JsonNode }[] };

/** Reads JSON text strictly (as `JSON.parse` does) into a tree that keeps number tokens and
 * duplicate keys; throws on text that is not JSON. */
function readJson(text: string): JsonNode {
  let at = 0;
  const fail = (): never => { throw new SyntaxError(`Not JSON at ${at}`); };
  const space = () => { while (at < text.length && /[ \t\n\r]/.test(text[at])) at++; };
  const token = (pattern: RegExp): string => {
    pattern.lastIndex = at;
    const match = pattern.exec(text);
    if (!match) fail();
    at += match![0].length;
    return match![0];
  };
  const STRING = /"(?:[^"\\\u0000-\u001f]|\\(?:["\\/bfnrt]|u[0-9a-fA-F]{4}))*"/y;
  const ATOM = /-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?|true|false|null/y;
  const string = () => token(STRING);
  const value = (): JsonNode => {
    space();
    const c = text[at];
    if (c === "{") {
      at++; space();
      const pairs: { key: string; raw: string; value: JsonNode }[] = [];
      if (text[at] === "}") { at++; return { kind: "object", pairs }; }
      for (;;) {
        space();
        if (text[at] !== '"') fail();
        const raw = string();
        space();
        if (text[at++] !== ":") fail();
        pairs.push({ key: JSON.parse(raw), raw: JSON.stringify(JSON.parse(raw)), value: value() });
        space();
        if (text[at] === ",") { at++; continue; }
        if (text[at] === "}") { at++; return { kind: "object", pairs }; }
        fail();
      }
    }
    if (c === "[") {
      at++; space();
      const items: JsonNode[] = [];
      if (text[at] === "]") { at++; return { kind: "array", items }; }
      for (;;) {
        items.push(value());
        space();
        if (text[at] === ",") { at++; continue; }
        if (text[at] === "]") { at++; return { kind: "array", items }; }
        fail();
      }
    }
    if (c === '"') return { kind: "atom", text: JSON.stringify(JSON.parse(string())) };
    return { kind: "atom", text: token(ATOM) };
  };
  const root = value();
  space();
  if (at < text.length) fail();
  return root;
}

/** JSON laid out as `JSON.stringify(value, null, 2)` would with sorted keys, but with every
 * number as written (no rounding past 2^53) and every key kept, also when one repeats. */
export function prettyJson(text: string): string {
  const write = (node: JsonNode, indent: string): string => {
    if (node.kind === "atom") return node.text;
    const inner = indent + "  ";
    if (node.kind === "array") return node.items.length ? `[\n${node.items.map((item) => inner + write(item, inner)).join(",\n")}\n${indent}]` : "[]";
    if (!node.pairs.length) return "{}";
    // A stable sort: repeated keys stay in the order they were written.
    const pairs = [...node.pairs].sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
    return `{\n${pairs.map((pair) => `${inner}${pair.raw}: ${write(pair.value, inner)}`).join(",\n")}\n${indent}}`;
  };
  return write(readJson(text), "");
}

/** XML or HTML with one tag or text a line, indented by depth. Text is never changed: only
 * the white space between tags is. `pre`, `script`, `style` and `textarea` stay as they are. */
export function prettyMarkup(text: string): string {
  const voids = new Set(["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"]);
  const tokens = text.match(/<!--[\s\S]*?-->|<!\[CDATA\[[\s\S]*?\]\]>|<(script|style|pre|textarea)\b[^>]*>[\s\S]*?<\/\1\s*>|<[^>]+>|[^<]+/gi) ?? [];
  const out: string[] = [];
  let depth = 0;
  for (const token of tokens) {
    const piece = token.trim();
    if (!piece) continue;
    const closing = /^<\//.test(piece);
    if (closing) depth = Math.max(0, depth - 1);
    out.push("  ".repeat(Math.min(depth, 40)) + piece);
    const name = /^<([a-z][\w:-]*)/i.exec(piece)?.[1].toLowerCase();
    if (name && !closing && !/\/>$/.test(piece) && !voids.has(name) && !new RegExp(`</${name}\\s*>$`, "i").test(piece)) depth++;
  }
  return out.join("\n");
}

/** A body laid out so that the same content gives the same lines: JSON with sorted keys and
 * two-space indent, XML and HTML one tag a line, form fields one a line. Text that cannot be
 * read as its type is left as it is. */
export function prettyBody(text: string, contentType: string): { text: string; format: BodyFormat } {
  const format = bodyKind(text, contentType);
  try {
    if (format === "json") return { text: prettyJson(text), format };
    if (format === "markup") return { text: prettyMarkup(text), format };
    if (format === "form") return { text: Array.from(new URLSearchParams(text), ([key, value]) => `${key} = ${value}`).join("\n"), format };
  } catch { /* shown as it is */ }
  return { text, format: "text" };
}

// ---- Headers -----------------------------------------------------------------------------

/** A header line whose value is expected to differ from one run to the next. */
export const volatileHeader = (line: string): boolean => volatileName(line.slice(0, line.indexOf(":")).trim());

/** A head as the run captured it (`HTTP/1.1 200 OK`, then `name: value` lines): its first
 * line and its headers. */
export function splitHead(raw: string | null | undefined): { first: string; headers: string[] } {
  const lines = (raw ?? "").split(/\r?\n/).map((line) => line.trimEnd()).filter(Boolean);
  const first = lines.length && !/^[^\s:]+:\s/.test(lines[0]) && !lines[0].startsWith(":") ? lines.shift()! : "";
  return { first, headers: lines };
}

/** Header lines made comparable: names in lower case, HTTP/2 pseudo headers left out, sorted
 * by name with repeats in their own order. */
export function normalHeaders(lines: string[]): string[] {
  return lines
    .filter((line) => line.trim() && !line.startsWith(":"))
    .map((line, index) => { const at = line.indexOf(":"); return { name: (at < 0 ? line : line.slice(0, at)).trim().toLowerCase(), value: at < 0 ? "" : line.slice(at + 1).trim(), index }; })
    .sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : a.index - b.index))
    .map(({ name, value }) => `${name}: ${value}`);
}

export const headerValue = (lines: string[], name: string): string => {
  const found = lines.find((line) => line.slice(0, line.indexOf(":")).trim().toLowerCase() === name);
  return found ? found.slice(found.indexOf(":") + 1).trim() : "";
};

// ---- Keeping request ids in step with the plan --------------------------------------------

/** The keys that carry a request's id: `id`, and `rec`, its old name. */
const ID_KEYS = ["id", "rec"];
const idOf = (request: any): unknown => request.get("id") ?? request.get("rec");

/** Takes `id` (and `rec`) off every request in a YAML node: a copy must not share its original's
 * recording. */
export function dropRec(node: unknown): void {
  if (!node) return;
  visit(node as Node, { Pair(_, pair) { if (String((pair.key as any)?.value ?? pair.key) === "request" && isMap(pair.value)) for (const key of ID_KEYS) pair.value.delete(key); } });
}

/** The ids (`id`, or the old `rec`) of the requests in a plan text, in order; with `path`, only those in the
 * item there (a step's path ends with its kind, as in the outline). */
export function recIds(text: string, path?: string[]): string[] {
  const doc = parseDocument(text);
  const root = path ? doc.getIn(path.length && /^\d+$/.test(path.at(-2) ?? "") ? path.slice(0, -1) : path, true) : doc.contents;
  const out: string[] = [];
  if (!root) return out;
  visit(root as Node, { Pair(_, pair) { if (String((pair.key as any)?.value ?? pair.key) === "request" && isMap(pair.value)) { const rec = idOf(pair.value); if (rec != null) out.push(String(rec)); } } });
  return out;
}

/** Takes the request id `id` off the requests in a plan text that carry it; with `keepFirst`
 * the first of them keeps it. */
export function dropRecId(text: string, id: string, keepFirst: boolean): string {
  const doc = parseDocument(text);
  if (doc.errors.length) throw new Error("Fix the YAML syntax first.");
  let seen = 0;
  visit(doc, { Pair(_, pair) { if (String((pair.key as any)?.value ?? pair.key) === "request" && isMap(pair.value) && String(idOf(pair.value) ?? "") === id && (seen++ > 0 || !keepFirst)) for (const key of ID_KEYS) pair.value.delete(key); } });
  return seen > (keepFirst ? 1 : 0) ? writeYaml(doc) : text;
}
