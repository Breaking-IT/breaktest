// A project's `include` list (breaktest.yaml): the files that belong to the project. Nothing
// is read that the list does not cover; see docs/PLAN-FORMAT-V3.md.
//
// This is a line-for-line port of the engine's crates/bt-plan/src/include.rs: the list is
// changed as text, so comments, alignment, indentation and line ends stay as they are, and the
// result is read back to make sure it is the old list with the change. Both are tested with
// the cases in crates/bt-plan/src/include-cases.json and must give the same text.
import { isMap, isScalar, isSeq, parseDocument, type Node } from "yaml";
import { parsed } from "./yaml-cache.ts";

const MANIFEST = "breaktest.yaml";
const clean = (path: string) => path.replace(/\\/g, "/").split("/").filter((part) => part && part !== ".").join("/");
const isYaml = (file: string) => /\.ya?ml$/i.test(file);
const isPattern = (entry: string) => /[*?]/.test(entry);

/** The `include` entries written in a manifest; none when it has no list or cannot be read. */
export function includeEntries(manifest: string): string[] {
  try {
    const list = parsed(manifest).get("include", true);
    return isSeq(list) ? list.items.flatMap((item) => isScalar(item) && typeof item.value === "string" ? [item.value] : []) : [];
  } catch { return []; }
}

/** Whether an include entry is a pattern (`flows/checkout-*.yaml`) or a folder written as one
 * (`flows/`): something that names no single file. */
export const isPatternOrFolder = (entry: string) => isPattern(entry) || /[\\/]$/.test(entry);

/** A glob on `/`-separated paths: `*` and `?` within one part, `**` across parts. */
function globMatches(pattern: string, path: string): boolean {
  const part = (p: string, name: string): boolean => {
    if (!p) return !name;
    if (p[0] === "*") return part(p.slice(1), name) || (!!name && part(p, name.slice(1)));
    return !!name && (p[0] === "?" || p[0] === name[0]) && part(p.slice(1), name.slice(1));
  };
  const parts = (ps: string[], names: string[]): boolean => {
    if (!ps.length) return !names.length;
    if (ps[0] === "**") return parts(ps.slice(1), names) || (names.length > 0 && parts(ps, names.slice(1)));
    return names.length > 0 && part(ps[0], names[0]) && parts(ps.slice(1), names.slice(1));
  };
  return parts(pattern.split("/").filter(Boolean), path.split("/"));
}

/** Whether one of the entries includes `file` (relative to the manifest), going by the names:
 * a folder entry covers the YAML files directly in it, a pattern the YAML files it matches;
 * neither covers a hidden file (`.name.yaml`), which is included only by name. */
export function includeCovers(entries: string[], file: string): boolean {
  const name = clean(file);
  const slash = name.lastIndexOf("/");
  const folder = slash < 0 ? "" : name.slice(0, slash), base = name.slice(slash + 1);
  const yaml = isYaml(name);
  return entries.some((raw) => {
    const entry = clean(raw);
    if (isPattern(entry)) {
      // Hidden files and folders below the fixed part of the pattern are left out.
      const parts = entry.split("/");
      let fixed = 0;
      while (fixed < parts.length && !isPattern(parts[fixed])) fixed++;
      return yaml && !name.split("/").slice(fixed).some((part) => part.startsWith(".")) && globMatches(entry, name);
    }
    return entry === name || (yaml && entry === folder && !base.startsWith("."));
  });
}

/** Whether an entry names files in `folder` without naming the folder: a single file in it, or
 * a pattern that can match files in it. */
function touches(raw: string, folder: string): boolean {
  const slashed = raw.replace(/\\/g, "/"), entry = clean(slashed);
  if (isPattern(entry)) {
    const parts = entry.split("/");
    const folders = parts[parts.length - 1] === "**" ? entry : parts.slice(0, -1).join("/");
    return globMatches(folders, folder);
  }
  const slash = entry.lastIndexOf("/");
  return !slashed.endsWith("/") && isYaml(entry) && (slash < 0 ? "" : entry.slice(0, slash)) === folder;
}

/** The entry that includes the new file `file`, or null when an entry covers it already. That
 * is its folder (`flows/`) when no entry names files in that folder yet; when entries do (a
 * pattern such as `flows/checkout-*.yaml`, or single files), the folder would read files they
 * leave out on purpose, so it is the file itself. So is a hidden file or one at the top. */
export function includeEntryFor(entries: string[], file: string): string | null {
  if (includeCovers(entries, file)) return null;
  const name = clean(file), slash = name.lastIndexOf("/");
  if (slash < 0) return name;
  const folder = name.slice(0, slash);
  if (name.slice(slash + 1).startsWith(".") || entries.some((entry) => touches(entry, folder))) return name;
  return `${folder}/`;
}

/** The manifest text with an entry that includes the new file `file` (see includeEntryFor), or
 * null when an entry covers it already. Throws when the list cannot be changed as text. */
export function ensureIncluded(manifest: string, file: string): string | null {
  const entry = includeEntryFor(includeEntries(manifest), file);
  return entry === null ? null : addInclude(manifest, entry);
}

// ---- Writing a scalar in a flow list, as the engine's write::flow_scalar does. ----

const isControl = (c: string) => /\p{Cc}/u.test(c);

/** Whether YAML reads this text back as the same string when written without quotes. */
function isPlain(text: string): boolean {
  if (!text) return false;
  const first = text[0];
  if (text !== text.trim() || /[\n\r\t]/.test(text)) return false;
  if ("-?:,[]{}#&*!|>'\"%@`".includes(first)) return false;
  if (text.includes(": ") || text.includes(" #") || text.endsWith(":")) return false;
  const lower = text.toLowerCase();
  if (["null", "~", "true", "false", "yes", "no", "on", "off", "y", "n"].includes(lower)) return false;
  const chars = [...text];
  const numeric = chars.every((c) => /[0-9]/.test(c) || "+-._eExXoO:abcdefABCDEF".includes(c)) && chars.some((c) => /[0-9]/.test(c));
  const special = [".inf", ".nan"].includes(lower.replace(/^[+-]+/, ""));
  return !(numeric || special) && chars.every((c) => !isControl(c));
}

function quoted(text: string): string {
  let out = '"';
  for (const c of text) {
    if (c === '"') out += '\\"';
    else if (c === "\\") out += "\\\\";
    else if (c === "\n") out += "\\n";
    else if (c === "\r") out += "\\r";
    else if (c === "\t") out += "\\t";
    else if (isControl(c) || ["\u{feff}", "\u{2028}", "\u{2029}", "\u{85}"].includes(c)) out += `\\u${c.codePointAt(0)!.toString(16).padStart(4, "0")}`;
    else out += c;
  }
  return out + '"';
}

const flowScalar = (text: string) => isPlain(text) && !/[,[\]{}]/.test(text) ? text : quoted(text);

// ---- The manifest as lines, with where its keys and items start. ----

type Place = [line: number, column: number];

interface Manifest {
  eol: string;
  lines: string[];
  /** The top-level keys with where each starts. */
  keys: { key: string; at: Place }[];
  /** The value of `include`: undefined without the key. */
  include: { at: Place; value: Node | null } | undefined;
  /** Where each item of a list `include` starts. */
  places: Place[];
  /** The value of `include`, as read. */
  value: unknown;
}

/** 1-based line and column of an offset in `text`. */
function placeOf(text: string, offset: number): Place {
  let line = 1, start = 0;
  for (let at = text.indexOf("\n"); at !== -1 && at < offset; at = text.indexOf("\n", at + 1)) { line++; start = at + 1; }
  return [line, offset - start + 1];
}

/** The manifest read for a change, or the reason it cannot be: a message, or null when it is
 * not YAML at all. */
function read(manifest: string): Manifest | { error: string } {
  const doc = parseDocument(manifest);
  if (doc.errors.length) {
    const error = doc.errors[0];
    return { error: `${MANIFEST} line ${error.linePos?.[0].line ?? 1}: ${error.message.split("\n")[0]}` };
  }
  if (!isMap(doc.contents)) return { error: `${MANIFEST} is not a plan` };
  const keys = doc.contents.items.map((pair) => ({ key: String(isScalar(pair.key) ? pair.key.value : pair.key), at: placeOf(manifest, (pair.key as Node)?.range?.[0] ?? 0) }));
  const pair = doc.contents.items.find((pair) => isScalar(pair.key) && pair.key.value === "include");
  const value = (pair?.value ?? null) as Node | null;
  const include = pair ? { at: placeOf(manifest, (pair.key as Node).range?.[0] ?? 0), value } : undefined;
  const places = isSeq(value) ? value.items.map((item) => placeOf(manifest, (item as Node).range?.[0] ?? 0)) : [];
  return {
    eol: manifest.includes("\r\n") ? "\r\n" : "\n",
    lines: manifest.split("\n").map((line) => line.endsWith("\r") ? line.slice(0, -1) : line),
    keys, include, places, value: (doc.toJS() as Record<string, unknown> | null)?.include,
  };
}

/** The list `include` holds in `text`, or undefined when it does not read. */
function listIn(text: string): unknown {
  const doc = parseDocument(text);
  if (doc.errors.length || !isMap(doc.contents)) return undefined;
  return (doc.toJS() as Record<string, unknown>).include;
}
const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

const isNullNode = (node: Node | null) => node === null || (isScalar(node) && node.value === null);

/** The key line `text` with the value after the key at `column` replaced by `value`, its
 * comment kept: for `include:`, `include: null` and `include: ~`. */
function setValue(text: string, column: number, value: string): string | null {
  const start = column - 1;
  const colon = text.indexOf(":", start);
  if (colon < 0) return null;
  const raw = text.slice(colon + 1);
  const word = ["null", "Null", "NULL", "~", "[]"].find((word) => raw.trimStart().startsWith(word));
  const after = word ? raw.trimStart().slice(word.length) : raw;
  if (!(after.trim() === "" || after.trimStart().startsWith("#"))) return null;
  return `${text.slice(0, colon + 1)} ${value}${after.trim() === "" ? "" : after}`;
}

/** Whether the items at `places` are a block list under the key at `keyLine`: each `- item` on
 * a line of its own. */
function blockList(lines: string[], keyLine: number, places: Place[]): boolean {
  return places.every(([line]) => line > keyLine && (lines[line - 1] ?? "").trimStart().startsWith("- "))
    && places.every((place, index) => index === 0 || places[index - 1][0] < place[0]);
}

/** The offset just after the scalar that starts at `from` in a flow list. */
function afterScalar(line: string, from: number): number | null {
  if (from > line.length) return null;
  const quote = line[from];
  if (quote !== '"' && quote !== "'") return from;
  let escaped = false;
  for (let index = from + 1; index < line.length; index++) {
    const c = line[index];
    if (escaped) escaped = false;
    else if (c === "\\" && quote === '"') escaped = true;
    else if (c === quote) return index + 1;
  }
  return null;
}

/** The offset just after the scalar that starts at `from` in a flow list, a plain one
 * included: up to the next `,` or `]`, without the spaces before it. */
function itemEnd(line: string, from: number): number | null {
  if (from > line.length) return null;
  if (line[from] === '"' || line[from] === "'") return afterScalar(line, from);
  const rest = line.slice(from);
  const end = rest.search(/[,\]]/);
  return end < 0 ? null : from + rest.slice(0, end).trimEnd().length;
}

/** The manifest text with `entry` added at the end of `include`. A list on one line
 * (`include: [flows/]`) and a block list keep their style; `include:` without a value gets
 * `[entry]`; a manifest without the key gets `include: [entry]` after its name and description.
 * Throws when the list cannot be extended as text. */
export function addInclude(manifest: string, entry: string): string {
  const manual = `add \`${entry}\` to \`include\` in ${MANIFEST}`;
  const fail = (why: string): never => { throw new Error(`${why}; ${manual}`); };
  const read_ = read(manifest);
  if ("error" in read_) return fail(read_.error);
  const { eol, lines, keys, include, places } = read_;
  const written = flowScalar(entry);
  let expected: unknown[] = [];
  if (include && isSeq(include.value)) {
    expected = [...(read_.value as unknown[])];
    const keyLine = include.at[0];
    const text = lines[keyLine - 1] ?? fail(`\`include\` could not be extended`);
    if (places.every(([line]) => line === keyLine)) {
      // `include: [a, b]` on one line: before its `]`.
      const last = places[places.length - 1];
      const from = last ? afterScalar(text, last[1] - 1) : (text.indexOf("[") < 0 ? null : text.indexOf("[") + 1);
      if (from === null) return fail(`\`include\` could not be extended`);
      const found = text.slice(from).indexOf("]");
      if (found < 0) return fail(`\`include\` could not be extended`);
      const close = from + found;
      const before = text.slice(0, close).trimEnd();
      lines[keyLine - 1] = `${before}${places.length ? ", " : ""}${written}${text.slice(close)}`;
    } else if (places.length && blockList(lines, keyLine, places)) {
      // A block list: one more `- entry` under the last.
      const last = places[places.length - 1][0];
      const text = lines[last - 1];
      const indent = text.slice(0, text.length - text.trimStart().length);
      lines.splice(last, 0, `${indent}- ${written}`);
    } else {
      return fail("`include` is written in a way that cannot be extended here");
    }
  } else if (include && isNullNode(include.value)) {
    // `include:` with nothing after it: the list it stands for.
    const [keyLine, column] = include.at;
    const next = setValue(lines[keyLine - 1] ?? "", column, `[${written}]`);
    if (next === null) return fail(`\`include\` could not be extended`);
    lines[keyLine - 1] = next;
  } else if (!include) {
    // After version, name and description: before the comments of the next key.
    const head = ["version", "name", "description"];
    const heads = keys.filter(({ key }) => head.includes(key)).map(({ at }) => at[0]);
    const lastHead = heads.length ? Math.max(...heads) : undefined;
    const after = keys.map(({ at }) => at[0]).filter((line) => lastHead === undefined || line > lastHead);
    const next = after.length ? Math.min(...after) : undefined;
    let at: number;
    if (next !== undefined) at = next - 1;
    else { while (lines.length && lines[lines.length - 1].trim() === "") lines.pop(); at = lines.length; }
    if (lastHead !== undefined) {
      while (at > 0 && (lines[at - 1].trim() === "" || lines[at - 1].trimStart().startsWith("#"))) at--;
    }
    lines.splice(at, 0, `include: [${written}]`);
    if (next === undefined) lines.push("");
  } else {
    return fail("`include` is not a list");
  }
  const text = lines.join(eol);
  expected.push(entry);
  // Whatever the layout was, the result must read as the old list plus the entry.
  if (!same(listIn(text), expected)) return fail("`include` could not be extended");
  return text;
}

/** The manifest text without the `include` entry that names exactly the file `file`, or null
 * when no entry does (folders and patterns are left alone), or the manifest cannot be read.
 * Throws when the list cannot be changed as text. */
export function removeInclude(manifest: string, file: string): string | null {
  const manual = `remove \`${file}\` from \`include\` in ${MANIFEST}`;
  const fail = (why: string): never => { throw new Error(`${why}; ${manual}`); };
  const read_ = read(manifest);
  if ("error" in read_ || !read_.include || !isSeq(read_.include.value)) return null;
  const { eol, lines, include, places } = read_;
  const items = read_.value as unknown[];
  const target = clean(file);
  const index = items.findIndex((item) => typeof item === "string" && !isPattern(item) && !item.replace(/\\/g, "/").endsWith("/") && clean(item) === target);
  if (index < 0) return null;
  const [keyLine, keyColumn] = include.at;
  if (places.every(([line]) => line === keyLine)) {
    // `include: [a, b]` on one line: the item and the comma before it (after it, when first).
    const text = lines[keyLine - 1] ?? fail("`include` could not be changed");
    const endOf = (at: number) => itemEnd(text, places[at][1] - 1) ?? fail("`include` could not be changed");
    const start = places[index][1] - 1;
    const end = endOf(index);
    const [from, to] = index > 0 ? [endOf(index - 1), end] : items.length > 1 ? [start, places[1][1] - 1] : [start, end];
    lines[keyLine - 1] = text.slice(0, from) + text.slice(to);
  } else if (blockList(lines, keyLine, places)) {
    // A block list: the item's line; the last item leaves `include: []`.
    lines.splice(places[index][0] - 1, 1);
    if (items.length === 1) lines[keyLine - 1] = setValue(lines[keyLine - 1], keyColumn, "[]") ?? fail("`include` could not be changed");
  } else {
    return fail("`include` is written in a way that cannot be changed here");
  }
  const text = lines.join(eol);
  if (!same(listIn(text), items.filter((_, at) => at !== index))) return fail("`include` could not be changed");
  return text;
}
