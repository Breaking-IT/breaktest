// JSONPath (RFC 9535) for previews in Studio, read as the engine reads it (`serde_json_path`):
// names, `*`, indexes (negative from the end), slices, unions, `..` descendants and filters
// with comparisons, `&&`, `||`, `!` and the functions `length`, `count`, `match`, `search` and
// `value`. The JSON is parsed here with the place of every value, so a match can be shown in
// the body, and with the keys in their order, as the engine keeps them.

export type JsonNode =
  | { t: "object"; entries: [string, JsonNode][]; start: number; end: number }
  | { t: "array"; items: JsonNode[]; start: number; end: number }
  | { t: "string"; value: string; start: number; end: number }
  | { t: "number"; raw: string; start: number; end: number }
  | { t: "literal"; value: true | false | null; start: number; end: number };

/** The JSON text as nodes with their places; null when it is not JSON. */
export function parseJson(text: string): JsonNode | null {
  let at = 0;
  const fail = (): never => { throw new SyntaxError("not JSON"); };
  const space = () => { while (at < text.length && /[ \t\n\r]/.test(text[at])) at++; };
  const STRING = /"(?:[^"\\\u0000-\u001f]|\\(?:["\\/bfnrt]|u[0-9a-fA-F]{4}))*"/y;
  const NUMBER = /-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?/y;
  const LITERAL = /true|false|null/y;
  const token = (pattern: RegExp) => { pattern.lastIndex = at; const m = pattern.exec(text); if (!m) fail(); at += m![0].length; return m![0]; };
  const value = (): JsonNode => {
    space();
    const start = at, c = text[at];
    if (c === "{") {
      at++; space();
      const entries: [string, JsonNode][] = [];
      if (text[at] === "}") at++;
      else for (;;) {
        space();
        if (text[at] !== '"') fail();
        const key = JSON.parse(token(STRING)) as string;
        space();
        if (text[at++] !== ":") fail();
        const item = value();
        // A key given twice keeps its first place and its last value, as the engine's map does.
        const seen = entries.findIndex(([k]) => k === key);
        if (seen >= 0) entries[seen] = [key, item]; else entries.push([key, item]);
        space();
        if (text[at] === ",") { at++; continue; }
        if (text[at] === "}") { at++; break; }
        fail();
      }
      return { t: "object", entries, start, end: at };
    }
    if (c === "[") {
      at++; space();
      const items: JsonNode[] = [];
      if (text[at] === "]") at++;
      else for (;;) {
        items.push(value()); space();
        if (text[at] === ",") { at++; continue; }
        if (text[at] === "]") { at++; break; }
        fail();
      }
      return { t: "array", items, start, end: at };
    }
    if (c === '"') return { t: "string", value: JSON.parse(token(STRING)) as string, start, end: at };
    if (c === "-" || (c >= "0" && c <= "9")) return { t: "number", raw: token(NUMBER), start, end: at };
    const word = token(LITERAL);
    return { t: "literal", value: word === "null" ? null : word === "true", start, end: at };
  };
  try { const root = value(); space(); if (at < text.length) fail(); return root; } catch { return null; }
}

/** A number as `serde_json` writes it: integers as written, other numbers as an `f64` with
 * at least one decimal (`1000.0`). Very large and very small numbers may be spelled
 * differently by the engine (exponent form). */
export function numberText(raw: string): string {
  if (/^-?\d+$/.test(raw)) {
    const big = BigInt(raw);
    if (big >= -(2n ** 63n) && big < 2n ** 64n) return big.toString();
  }
  const n = Number(raw);
  if (!Number.isFinite(n)) return raw;
  const text = String(n);
  return Number.isInteger(n) && Math.abs(n) < 1e16 ? `${text}.0` : text;
}

/** A value as the engine turns it into a variable: a string's text, anything else as compact JSON. */
export function jsonText(node: JsonNode): string {
  return node.t === "string" ? node.value : compact(node);
}
function compact(node: JsonNode): string {
  switch (node.t) {
    case "string": return JSON.stringify(node.value);
    case "number": return numberText(node.raw);
    case "literal": return String(node.value);
    case "array": return `[${node.items.map(compact).join(",")}]`;
    case "object": return `{${node.entries.map(([k, v]) => `${JSON.stringify(k)}:${compact(v)}`).join(",")}}`;
  }
}

// ---- Parsing a path ----------------------------------------------------------------------

type Selector =
  | { k: "name"; name: string }
  | { k: "wild" }
  | { k: "index"; index: number }
  | { k: "slice"; start: number | null; end: number | null; step: number | null }
  | { k: "filter"; expr: Expr };
type Segment = { descendant: boolean; selectors: Selector[] };
type Query = { root: "$" | "@"; segments: Segment[] };
type Comparable = { k: "lit"; value: unknown } | { k: "query"; query: Query } | { k: "fn"; name: string; args: Arg[] };
type Arg = Comparable | { k: "expr"; expr: Expr };
type Expr =
  | { k: "or"; parts: Expr[] }
  | { k: "and"; parts: Expr[] }
  | { k: "not"; expr: Expr }
  | { k: "test"; of: Comparable }
  | { k: "cmp"; op: string; left: Comparable; right: Comparable };

export class JsonPathError extends Error {}

function parsePath(text: string): Query {
  let at = 0;
  const fail = (why: string): never => { throw new JsonPathError(`${why} at position ${at + 1} of \`${text}\``); };
  const blank = () => { while (/[ \t\n\r]/.test(text[at] ?? "")) at++; };
  const eat = (s: string) => { if (text.startsWith(s, at)) { at += s.length; return true; } return false; };
  const NAME = /[A-Za-z_\u0080-￿][\w\u0080-￿]*/y;
  const INT = /-?(?:0|[1-9]\d*)/y;
  const read = (re: RegExp): string | null => { re.lastIndex = at; const m = re.exec(text); if (!m) return null; at += m[0].length; return m[0]; };
  const quoted = (): string => {
    const q = text[at];
    let out = ""; at++;
    while (at < text.length && text[at] !== q) {
      if (text[at] === "\\") {
        const n = text[at + 1];
        const map: Record<string, string> = { b: "\b", f: "\f", n: "\n", r: "\r", t: "\t", "/": "/", "\\": "\\", "'": "'", '"': '"' };
        if (n === "u") { out += String.fromCharCode(parseInt(text.slice(at + 2, at + 6), 16)); at += 6; continue; }
        if (!(n in map)) fail("Bad escape");
        out += map[n]; at += 2; continue;
      }
      out += text[at++];
    }
    if (!eat(q)) fail("Unclosed string");
    return out;
  };
  const query = (root: "$" | "@"): Query => {
    const segments: Segment[] = [];
    for (;;) {
      if (eat("..")) {
        if (eat("*")) segments.push({ descendant: true, selectors: [{ k: "wild" }] });
        else if (text[at] === "[") segments.push({ descendant: true, selectors: bracket() });
        else { const name = read(NAME); if (!name) fail("Expected a name"); segments.push({ descendant: true, selectors: [{ k: "name", name: name! }] }); }
      } else if (text[at] === "." ) {
        at++;
        if (eat("*")) segments.push({ descendant: false, selectors: [{ k: "wild" }] });
        else { const name = read(NAME); if (!name) fail("Expected a name"); segments.push({ descendant: false, selectors: [{ k: "name", name: name! }] }); }
      } else if (text[at] === "[") segments.push({ descendant: false, selectors: bracket() });
      else return { root, segments };
    }
  };
  const bracket = (): Selector[] => {
    at++; const out: Selector[] = [];
    for (;;) {
      blank();
      out.push(selector());
      blank();
      if (eat(",")) continue;
      if (eat("]")) return out;
      fail("Expected `,` or `]`");
    }
  };
  const selector = (): Selector => {
    const c = text[at];
    if (c === "'" || c === '"') return { k: "name", name: quoted() };
    if (c === "*") { at++; return { k: "wild" }; }
    if (c === "?") { at++; blank(); return { k: "filter", expr: or() }; }
    const first = read(INT);
    blank();
    if (text[at] === ":") {
      at++; blank();
      const end = read(INT); blank();
      let step: string | null = null;
      if (eat(":")) { blank(); step = read(INT); }
      return { k: "slice", start: first === null ? null : Number(first), end: end === null ? null : Number(end), step: step === null ? null : Number(step) };
    }
    if (first === null) fail("Expected a selector");
    return { k: "index", index: Number(first) };
  };
  const or = (): Expr => { const parts = [and()]; for (blank(); eat("||"); blank()) parts.push(and()); return parts.length === 1 ? parts[0] : { k: "or", parts }; };
  const and = (): Expr => { const parts = [basic()]; for (blank(); eat("&&"); blank()) parts.push(basic()); return parts.length === 1 ? parts[0] : { k: "and", parts }; };
  const basic = (): Expr => {
    blank();
    if (eat("!")) { blank(); if (eat("(")) { const expr = or(); blank(); if (!eat(")")) fail("Expected `)`"); return { k: "not", expr }; } return { k: "not", expr: { k: "test", of: comparable() } }; }
    if (eat("(")) { const expr = or(); blank(); if (!eat(")")) fail("Expected `)`"); return expr; }
    const left = comparable(); blank();
    const op = ["==", "!=", "<=", ">=", "<", ">"].find((o) => text.startsWith(o, at));
    if (!op) return { k: "test", of: left };
    at += op.length; blank();
    return { k: "cmp", op, left, right: comparable() };
  };
  const comparable = (): Comparable => {
    blank();
    const c = text[at];
    if (c === "@" || c === "$") { at++; return { k: "query", query: query(c) }; }
    if (c === "'" || c === '"') return { k: "lit", value: quoted() };
    if (eat("true")) return { k: "lit", value: true };
    if (eat("false")) return { k: "lit", value: false };
    if (eat("null")) return { k: "lit", value: null };
    const number = read(/-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?/y);
    if (number !== null) return { k: "lit", value: Number(number) };
    const name = read(/[a-z][a-z_0-9]*/y);
    if (name && eat("(")) {
      if (!["length", "count", "match", "search", "value"].includes(name)) throw new JsonPathError(`The function \`${name}()\` is not previewed.`);
      const args: Arg[] = [];
      blank();
      if (!eat(")")) for (;;) {
        blank();
        const start = at;
        let arg: Arg = comparable();
        blank();
        if (["==", "!=", "<", ">", "&&", "||"].some((o) => text.startsWith(o, at))) { at = start; arg = { k: "expr", expr: or() }; }
        args.push(arg); blank();
        if (eat(",")) continue;
        if (eat(")")) break;
        fail("Expected `,` or `)`");
      }
      return { k: "fn", name, args };
    }
    return fail("Expected a value");
  };
  blank();
  if (!eat("$")) fail("A JSONPath starts with `$`");
  const q = query("$");
  blank();
  if (at < text.length) fail("Unexpected text");
  return q;
}

// ---- Running a path ----------------------------------------------------------------------

export type Located = { node: JsonNode; path: (string | number)[] };

function children(node: JsonNode, path: (string | number)[]): Located[] {
  if (node.t === "object") return node.entries.map(([k, v]) => ({ node: v, path: [...path, k] }));
  if (node.t === "array") return node.items.map((v, i) => ({ node: v, path: [...path, i] }));
  return [];
}
function descendants(item: Located, out: Located[] = []): Located[] {
  out.push(item);
  for (const child of children(item.node, item.path)) descendants(child, out);
  return out;
}
function select(sel: Selector, item: Located, root: JsonNode): Located[] {
  const { node, path } = item;
  switch (sel.k) {
    case "name": { if (node.t !== "object") return []; const hit = node.entries.find(([k]) => k === sel.name); return hit ? [{ node: hit[1], path: [...path, sel.name] }] : []; }
    case "wild": return children(node, path);
    case "index": {
      if (node.t !== "array") return [];
      const i = sel.index < 0 ? node.items.length + sel.index : sel.index;
      return i >= 0 && i < node.items.length ? [{ node: node.items[i], path: [...path, i] }] : [];
    }
    case "slice": {
      if (node.t !== "array") return [];
      const len = node.items.length, step = sel.step ?? 1;
      if (step === 0) return [];
      const norm = (i: number) => (i >= 0 ? i : len + i);
      const out: Located[] = [];
      if (step > 0) {
        const lo = Math.min(Math.max(norm(sel.start ?? 0), 0), len), hi = Math.min(Math.max(norm(sel.end ?? len), 0), len);
        for (let i = lo; i < hi; i += step) out.push({ node: node.items[i], path: [...path, i] });
      } else {
        const hi = Math.min(Math.max(norm(sel.start ?? len - 1), -1), len - 1), lo = Math.min(Math.max(norm(sel.end ?? -len - 1), -1), len - 1);
        for (let i = hi; i > lo; i += step) out.push({ node: node.items[i], path: [...path, i] });
      }
      return out;
    }
    case "filter": return children(node, path).filter((child) => truth(sel.expr, child.node, root));
  }
}
function run(query: Query, current: JsonNode, root: JsonNode): Located[] {
  let items: Located[] = [{ node: query.root === "$" ? root : current, path: [] }];
  for (const segment of query.segments) {
    const next: Located[] = [];
    for (const item of items) {
      const bases = segment.descendant ? descendants(item) : [item];
      for (const base of bases) for (const sel of segment.selectors) next.push(...select(sel, base, root));
    }
    items = next;
  }
  return items;
}

const NOTHING = Symbol("nothing");
type Val = unknown | typeof NOTHING;
const plain = (node: JsonNode): unknown => {
  switch (node.t) {
    case "string": return node.value;
    case "number": return Number(node.raw);
    case "literal": return node.value;
    case "array": return node.items.map(plain);
    case "object": return Object.fromEntries(node.entries.map(([k, v]) => [k, plain(v)]));
  }
};
function value(c: Arg, current: JsonNode, root: JsonNode): Val {
  if (c.k === "lit") return c.value;
  if (c.k === "expr") return truth(c.expr, current, root);
  if (c.k === "query") { const found = run(c.query, current, root); return found.length === 1 ? plain(found[0].node) : NOTHING; }
  const args = c.args;
  const nodes = (a: Arg) => (a.k === "query" ? run(a.query, current, root) : []);
  switch (c.name) {
    case "length": {
      const v = value(args[0], current, root);
      if (typeof v === "string") return [...v].length;
      if (Array.isArray(v)) return v.length;
      if (v && typeof v === "object") return Object.keys(v).length;
      return NOTHING;
    }
    case "count": return nodes(args[0]).length;
    case "value": { const found = nodes(args[0]); return found.length === 1 ? plain(found[0].node) : NOTHING; }
    case "match": case "search": {
      const s = value(args[0], current, root), re = value(args[1], current, root);
      if (typeof s !== "string" || typeof re !== "string") return false;
      try { return new RegExp(c.name === "match" ? `^(?:${re})$` : re, "u").test(s); } catch { return false; }
    }
  }
  return NOTHING;
}
function same(a: Val, b: Val): boolean {
  if (a === NOTHING || b === NOTHING) return a === b;
  return JSON.stringify(a) === JSON.stringify(b) || (a !== null && b !== null && typeof a === "object" && typeof b === "object" && JSON.stringify(sortKeys(a)) === JSON.stringify(sortKeys(b)));
}
const sortKeys = (v: unknown): unknown => Array.isArray(v) ? v.map(sortKeys) : v && typeof v === "object" ? Object.fromEntries(Object.entries(v).sort(([a], [b]) => a.localeCompare(b)).map(([k, x]) => [k, sortKeys(x)])) : v;
function less(a: Val, b: Val): boolean {
  return (typeof a === "number" && typeof b === "number" && a < b) || (typeof a === "string" && typeof b === "string" && a < b);
}
function truth(expr: Expr, current: JsonNode, root: JsonNode): boolean {
  switch (expr.k) {
    case "or": return expr.parts.some((p) => truth(p, current, root));
    case "and": return expr.parts.every((p) => truth(p, current, root));
    case "not": return !truth(expr.expr, current, root);
    case "test": {
      if (expr.of.k === "query") return run(expr.of.query, current, root).length > 0;
      const v = value(expr.of, current, root);
      return v === true;
    }
    case "cmp": {
      const a = value(expr.left, current, root), b = value(expr.right, current, root);
      switch (expr.op) {
        case "==": return same(a, b);
        case "!=": return !same(a, b);
        case "<": return less(a, b);
        case ">": return less(b, a);
        case "<=": return less(a, b) || same(a, b);
        case ">=": return less(b, a) || same(a, b);
      }
      return false;
    }
  }
}

/** The values `path` selects in `root`, in order, with their places. Throws a `JsonPathError`
 * for a path that is not valid (or uses something the preview does not read). */
export function queryJson(path: string, root: JsonNode): Located[] {
  return run(parsePath(path), root, root);
}

/** Whether a path is valid; the reason when it is not. */
export function jsonPathProblem(path: string): string | null {
  try { parsePath(path); return null; } catch (error) { return error instanceof Error ? error.message : String(error); }
}
