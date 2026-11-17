// Assertions and extractors made from a piece of a response: the text selected in a header or
// the body becomes a `contains` check, a regular expression with one group for it, or the
// JSONPath of the JSON value it is. The result is a plain description of the edit, applied to
// the request's YAML as the Assertions and Extractors tabs write it.

import { isMap, isSeq, parseDocument } from "yaml";
import { writeYaml } from "./yaml-write.ts";
import { toRaw, type Laid } from "./format-body.ts";

// ---- Regular expressions -----------------------------------------------------------------

/** Text as a regular expression that matches it literally, in the syntax JavaScript and the
 * engine (Rust, Perl/Java style) read alike. */
export function escapeRegex(text: string): string {
  return text.replace(/[\\^$.|?*+()[\]{}]/g, "\\$&").replace(/\r/g, "\\r").replace(/\n/g, "\\n").replace(/\t/g, "\\t");
}
const escapeClass = (char: string): string => char === "\n" ? "\\n" : char === "\r" ? "\\r" : char === "\t" ? "\\t" : /[\\\]^-]/.test(char) ? `\\${char}` : char;

export type RegexProposal = {
  regex: string;
  /** The regex matches once in the text; otherwise the first of `matches` matches is taken. */
  unique: boolean;
  matches: number;
  /** The first match captures exactly the selection. */
  exact: boolean;
};

/** How far the context on either side may grow. */
const MAX_CONTEXT = 80;

/** Index `at` moved off the middle of a surrogate pair, so a context never splits a character. */
function onCharacter(text: string, at: number, back: boolean): number {
  const low = text.charCodeAt(at), high = text.charCodeAt(at - 1);
  if (at > 0 && at < text.length && low >= 0xdc00 && low <= 0xdfff && high >= 0xd800 && high <= 0xdbff) return back ? at - 1 : at + 1;
  return at;
}

/** Where the context to the left may naturally start: after white space or punctuation that
 * opens a token. */
const BREAK = /[\s,;{}[\]()<>&?]/;

/** The group for the selection. Line ends are named rather than left to `.`, which in the
 * engine also matches `\r`; so both read the expression alike. */
function capture(selection: string, next: string | undefined, hasRight: boolean): string {
  if (/[\r\n]/.test(selection)) return hasRight ? "([\\s\\S]+?)" : "([\\s\\S]+)";
  if (next !== undefined && next !== "\n" && next !== "\r" && !selection.includes(next)) return `([^${escapeClass(next)}\\r\\n]+)`;
  return hasRight ? "([^\\r\\n]+?)" : "([^\\r\\n]+)";
}

/** The whole character (code point) at `at`, or undefined at the end or in the middle of a
 * surrogate pair: a class or a context never holds half a character, which YAML cannot write. */
function characterAt(text: string, at: number): string | undefined {
  const code = text.codePointAt(at);
  if (code === undefined || (code >= 0xd800 && code <= 0xdfff)) return undefined;
  return String.fromCodePoint(code);
}

/** The prefix the engine (Rust `regex`) reads as "`^` matches at line starts"; JavaScript has
 * no inline form of it, so it becomes the `m` flag there. */
const MULTILINE = "(?m)";

/** `regex` compiled the way JavaScript reads what the engine reads. */
export function jsRegex(regex: string, flags = "u"): RegExp {
  return regex.startsWith(MULTILINE) ? new RegExp(regex.slice(MULTILINE.length), `${flags}m`) : new RegExp(regex, flags);
}

function test(text: string, regex: string, start: number, selection: string): { matches: number; exact: boolean } {
  let pattern: RegExp;
  try { pattern = jsRegex(regex, "gud"); } catch { return { matches: 0, exact: false }; }
  let matches = 0, exact = false;
  for (const match of text.matchAll(pattern)) {
    if (matches === 0) exact = match[1] === selection && match.indices?.[1]?.[0] === start;
    matches++;
    if (matches > 1000) break;
  }
  return { matches, exact };
}

/** A regular expression with one group that captures `text.slice(start, end)`: the escaped
 * text around it, grown until the expression matches exactly once in `text` and captures exactly
 * the selection. `floor` is where the left context may not start before (the start of a header
 * line: there it starts at the line's beginning). When no context makes it unique, the
 * proposal takes the first match and says so. */
export function buildRegex(text: string, start: number, end: number, options: { floor?: number; ceiling?: number; lineStart?: boolean } = {}): RegexProposal {
  // Offsets inside a surrogate pair are moved to take the whole character.
  start = onCharacter(text, start, true);
  end = onCharacter(text, end, false);
  const selection = text.slice(start, end);
  const floor = options.floor ?? Math.max(0, start - MAX_CONTEXT);
  const ceiling = options.ceiling ?? text.length;
  const fixedLeft = options.floor !== undefined;
  const build = (left: number, right: number) => {
    const before = text.slice(left, start), after = text.slice(end, right);
    // With `lineStart`, the context starts where a line does (a header line): anchored there,
    // so `location:` is not found inside `x-location:`.
    const anchor = options.lineStart ? `${MULTILINE}^` : left === 0 && !before ? "^" : "";
    const group = capture(selection, end < ceiling ? characterAt(text, end) : undefined, right > end);
    return `${anchor}${escapeRegex(before)}${group}${escapeRegex(after)}`;
  };
  const rights: number[] = [];
  for (let size = 1; ; size *= 2) {
    const right = onCharacter(text, Math.min(ceiling, end + size), false);
    if (!rights.includes(right)) rights.push(right);
    if (right >= ceiling || size >= MAX_CONTEXT) break;
  }
  if (end >= ceiling) rights.splice(0, rights.length, end);
  let fallback: { regex: string; matches: number; exact: boolean } | null = null;
  for (const right of rights) {
    const lefts = fixedLeft ? [floor] : Array.from({ length: start - Math.max(floor, start - MAX_CONTEXT) + 1 }, (_, i) => start - i);
    for (const raw of lefts) {
      const left = onCharacter(text, raw, true);
      if (!fixedLeft && left === start && start > floor) continue; // some context to the left, when there is any
      const regex = build(left, right);
      const found = test(text, regex, start, selection);
      if (found.matches === 1 && found.exact) {
        // Grown back to where a token starts, so the context reads as words rather than a cut.
        let natural = left;
        while (!fixedLeft && natural > floor && start - natural < MAX_CONTEXT && !BREAK.test(text[natural - 1])) natural--;
        if (!fixedLeft && natural !== left && start - natural <= start - left + 24) {
          const grown = build(onCharacter(text, natural, true), right);
          const again = test(text, grown, start, selection);
          if (again.matches === 1 && again.exact) return { regex: grown, unique: true, matches: 1, exact: true };
        }
        return { regex, unique: true, matches: 1, exact: true };
      }
      if (found.exact && (!fallback || found.matches < fallback.matches)) fallback = { regex, ...found };
    }
  }
  if (fallback) return { regex: fallback.regex, unique: false, matches: fallback.matches, exact: true };
  const regex = build(onCharacter(text, Math.max(floor, start - 24), true), rights[0]);
  const found = test(text, regex, start, selection);
  return { regex, unique: found.matches === 1, matches: found.matches, exact: found.exact };
}

// ---- Variable names ----------------------------------------------------------------------

/** A name usable as a variable: letters, digits and `_`, not starting with a digit. */
export function variableName(raw: string): string {
  const words = raw.normalize("NFKD").replace(/[\u0300-\u036f]/g, "").split(/[^A-Za-z0-9_]+/).filter(Boolean);
  if (!words.length) return "";
  const name = words.map((word, i) => (i === 0 ? (word.length > 1 && word === word.toUpperCase() ? word : word[0].toLowerCase() + word.slice(1)) : word[0].toUpperCase() + word.slice(1))).join("").replace(/^_+(?=[A-Za-z])/, "");
  return /^\d/.test(name) ? `_${name}` : name;
}

/** A name for the value selected in `text`, from what stands before it: the JSON key, the name
 * of an HTML input or attribute, the query or form field, the XML element, or the header. */
export function suggestName(text: string, start: number, header?: string): string {
  const before = text.slice(Math.max(0, start - 300), start);
  const json = /"((?:[^"\\]|\\.)+)"\s*:\s*\[?\s*"?$/.exec(before);
  if (json) return variableName(json[1]) || "value";
  const query = /[?&;]([\w.[\]-]+)=[^&=\s"'<>;]*$/.exec(before);
  if (query) return variableName(query[1]) || "value";
  const attribute = /([\w:-]+)\s*=\s*["']?[^"'<>\s]*$/.exec(before);
  if (attribute && /<[^<>]*$/.test(before)) {
    const tag = /<[^<>]*$/.exec(before)![0] + text.slice(start, text.indexOf(">", start) + 1 || undefined);
    if (/^(value|content)$/i.test(attribute[1])) {
      const named = /\b(?:name|id|property|itemprop)\s*=\s*["']([^"']+)["']/i.exec(tag);
      if (named) return variableName(named[1]) || "value";
    }
    return variableName(attribute[1]) || "value";
  }
  const field = /(?:^|[?&;\s])([\w.[\]-]+)=[^&=\s]*$/.exec(before);
  if (field) return variableName(field[1]) || "value";
  const element = /<([\w:.-]+)(?:\s[^<>]*)?>\s*$/.exec(before);
  if (element) return variableName(element[1].replace(/^.*:/, "")) || "value";
  if (header) return variableName(header) || "value";
  const word = /([A-Za-z_][\w-]*)\W{1,3}$/.exec(before);
  return (word && variableName(word[1])) || "value";
}

/** `name`, or `name2`, `name3`… when it is taken. */
export function uniqueName(name: string, taken: Iterable<string>): string {
  const used = new Set(taken);
  let unique = name;
  for (let n = 2; used.has(unique); n++) unique = `${name}${n}`;
  return unique;
}

// ---- JSONPath ----------------------------------------------------------------------------

type Span = { start: number; end: number; path: (string | number)[]; kind: "string" | "number" | "literal" | "container" };

/** Every value of a JSON text with where it stands and its path; null when the text is not JSON. */
export function jsonValues(text: string): Span[] | null {
  const out: Span[] = [];
  let at = 0;
  const fail = (): never => { throw new SyntaxError("not JSON"); };
  const space = () => { while (at < text.length && /[ \t\n\r]/.test(text[at])) at++; };
  const STRING = /"(?:[^"\\\u0000-\u001f]|\\(?:["\\/bfnrt]|u[0-9a-fA-F]{4}))*"/y;
  const NUMBER = /-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?/y;
  const LITERAL = /true|false|null/y;
  const token = (pattern: RegExp) => { pattern.lastIndex = at; const match = pattern.exec(text); if (!match) fail(); at += match![0].length; return match![0]; };
  const value = (path: (string | number)[]) => {
    space();
    const begin = at, c = text[at];
    if (c === "{") {
      at++; space();
      if (text[at] === "}") { at++; } else for (;;) {
        space();
        if (text[at] !== '"') fail();
        const key = JSON.parse(token(STRING)) as string;
        space();
        if (text[at++] !== ":") fail();
        value([...path, key]);
        space();
        if (text[at] === ",") { at++; continue; }
        if (text[at] === "}") { at++; break; }
        fail();
      }
      out.push({ start: begin, end: at, path, kind: "container" });
    } else if (c === "[") {
      at++; space();
      if (text[at] === "]") { at++; } else for (let i = 0; ; i++) {
        value([...path, i]);
        space();
        if (text[at] === ",") { at++; continue; }
        if (text[at] === "]") { at++; break; }
        fail();
      }
      out.push({ start: begin, end: at, path, kind: "container" });
    } else if (c === '"') { token(STRING); out.push({ start: begin, end: at, path, kind: "string" }); }
    else if (c === "-" || (c >= "0" && c <= "9")) { token(NUMBER); out.push({ start: begin, end: at, path, kind: "number" }); }
    else { token(LITERAL); out.push({ start: begin, end: at, path, kind: "literal" }); }
  };
  try { value([]); space(); if (at < text.length) fail(); } catch { return null; }
  return out;
}

/** A key as a JSONPath (RFC 9535) single-quoted name: `\` and `'` escaped, control characters
 * as their short escape or `\uXXXX`; everything else as it is. */
function quotedName(key: string): string {
  const short: Record<string, string> = { "\b": "\\b", "\f": "\\f", "\n": "\\n", "\r": "\\r", "\t": "\\t", "\\": "\\\\", "'": "\\'" };
  return `'${key.replace(/[\u0000-\u001f\\']/g, (c) => short[c] ?? `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`)}'`;
}

/** `$.a.b[0]`, with `['…']` for keys that are not plain ASCII names (the engine's JSONPath
 * reads `$.$ref` as an error, `$['$ref']` as the key). */
export function formatJsonPath(path: (string | number)[]): string {
  return "$" + path.map((part) => typeof part === "number" ? `[${part}]` : /^[A-Za-z_][A-Za-z0-9_]*$/.test(part) ? `.${part}` : `[${quotedName(part)}]`).join("");
}

/** The JSONPath of the string or number value that the selection is exactly: a string's text
 * between its quotes (or with them), a number's digits. */
export function jsonPathAt(text: string, start: number, end: number): string | null {
  const spans = jsonValues(text);
  if (!spans) return null;
  for (const span of spans) {
    if (span.kind === "string" && ((start === span.start + 1 && end === span.end - 1) || (start === span.start && end === span.end))) return formatJsonPath(span.path);
    if (span.kind === "number" && start === span.start && end === span.end) return formatJsonPath(span.path);
  }
  return null;
}

// ---- Selections and what they offer ------------------------------------------------------

/** Where the selected text is: in the status line, a header's value, or the body. Offsets are
 * of the text as the response has it (the body as received, not laid out). */
export type ResponseSelection =
  | { part: "status"; status: number }
  | { part: "header"; name: string; value: string; start: number; end: number; lines: string[] }
  | {
    part: "body"; body: string;
    /** The selection in `body` (raw); equal when it has no certain place there. */
    start: number; end: number;
    contentType: string; truncated?: boolean;
    /** The raw text a `contains` check takes, when it is not `body.slice(start, end)`; null
     * when the selection does not occur in the raw body. */
    contains?: string | null;
    /** Why no `contains` check is offered. */
    noContains?: string;
  };

export type Assertion = Record<string, unknown>;
export type Extractor = Record<string, unknown>;
/** What to add to a request: one assertion, or one extractor under a variable name. */
export type RequestAddition = { kind: "assert"; value: Assertion; label: string } | { kind: "extract"; name: string; value: Extractor; label: string };
/** What a validation run knew of a request: the name in the results, the method and URL as
 * sent, and its `id` (a sample calls it `rec`). Enough to tell whether the request at a place is still that one. */
export type RequestIdentity = { name: string; method?: string | null; url?: string | null; rec?: string | null };
/** The request an edit is for: by where the engine ran it (`sourcePath` of a sample, in plan
 * coordinates) and what it was, or by its file and its path in that file. */
export type RequestTarget = ({ sourcePath: string[] } & RequestIdentity) | { file: string; path: string[]; name?: string };
/** An edit asked for by a view that may not have the plan at hand (a detached results window):
 * plain data only. With `show`, the request is selected in the editor on that tab. */
export type RequestEdit = { target: RequestTarget; add?: RequestAddition; show?: "Assertions" | "Extractors" };
export type RequestEditResult = { ok: boolean; message: string };
/** What a response view can do with a selection: add to the request, and show the tab the
 * addition went to. */
export type ResponseActions = {
  add: (addition: RequestAddition) => Promise<RequestEditResult>;
  show?: (tab: "Assertions" | "Extractors") => void;
  /** Opens the builder of that tab with what the selection proposes (the request form only). */
  pick?: (pick: { selection: ResponseSelection | { part: "headerName"; name: string }; text: string }, tab: "Assertions" | "Extractors") => void;
  /** The request is TypeScript: values are written as text, not as templates (no `$$`). */
  typescript?: boolean;
};

/** The actions for a request of a validation run, sent on as plain edits; none for a
 * transaction or a sample without its place in the plan. */
export function responseActionsFor(sample: { kind: string; name: string; sourcePath?: string[] | null; method?: string | null; url?: string | null; rec?: string | null }, onEdit: ((edit: RequestEdit) => Promise<RequestEditResult>) | undefined): ResponseActions | undefined {
  if (!onEdit || sample.kind !== "request" || !sample.sourcePath?.length) return undefined;
  const target: RequestTarget = { sourcePath: [...sample.sourcePath], name: sample.name, method: sample.method ?? null, url: sample.url ?? null, rec: sample.rec ?? null };
  return { add: (addition) => onEdit({ target, add: addition }), show: (tab) => { void onEdit({ target, show: tab }); } };
}

// ---- Finding the request of a validation run in the plan as it is now ---------------------

/** What an edit from a validation run says when the request it was for cannot be told apart. */
export const PLAN_CHANGED = "The plan changed since this validation run; validate again.";

/** The literal parts of an engine template and its references (`${…}`, nested and quoted text
 * skipped as the engine does), as a regular expression where each reference matches any text. */
function templatePattern(template: string): string {
  let out = "", at = 0;
  while (at < template.length) {
    const dollar = template.indexOf("$", at);
    if (dollar < 0) { out += escapeRegex(template.slice(at)); break; }
    out += escapeRegex(template.slice(at, dollar));
    if (template[dollar + 1] === "$") { out += "\\$"; at = dollar + 2; continue; }
    if (template[dollar + 1] !== "{") { out += "\\$"; at = dollar + 1; continue; }
    let depth = 0, quote = "", i = dollar + 2, close = -1;
    for (; i < template.length; i++) {
      const c = template[i];
      if (quote) { if (c === "\\") i++; else if (c === quote) quote = ""; }
      else if (c === "'" || c === '"') quote = c;
      else if (c === "{") depth++;
      else if (c === "}") { if (depth === 0) { close = i; break; } depth--; }
    }
    if (close < 0) { out += escapeRegex(template.slice(dollar)); break; }
    out += "[\\s\\S]*?";
    at = close + 1;
  }
  return out;
}

/** Whether `text` (a value the engine produced) can be what `template` gave. */
export function templateMatches(template: string, text: string): boolean {
  return new RegExp(`^${templatePattern(template)}$`).test(text);
}

/** Where `stop` first occurs outside `${…}` (as the engine's default request name reads it). */
function outsideBraces(text: string, stop: string): number {
  let depth = 0;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (c === "{") depth++;
    else if (c === "}") depth = Math.max(0, depth - 1);
    else if (depth === 0 && stop.includes(c)) return i;
  }
  return -1;
}

/** The name the engine gives a request without one: its path as written, without query; for
 * a full URL the part after the host. */
export function defaultRequestName(path: string | null, url: string | null): string {
  let written = path ?? "";
  if (path === null && url !== null) {
    const scheme = url.indexOf("://");
    if (scheme < 0) written = url;
    else { const rest = url.slice(scheme + 3), at = outsideBraces(rest, "/?"); written = at < 0 ? "/" : rest.slice(at); }
  }
  const query = outsideBraces(written, "?");
  const name = query < 0 ? written : written.slice(0, query);
  return name || "/";
}

const scalar = (value: unknown): string | null => value === undefined || value === null ? null : String(value);

/** Whether the request written as `request` can be the one the run sent as `identity`: its
 * name (or, without one, its path as written), method and path all agree. */
export function sameRequest(request: Record<string, unknown>, identity: RequestIdentity): boolean {
  const name = scalar(request.name), method = scalar(request.method) ?? "GET";
  const path = scalar(request.path), url = scalar(request.url);
  if (name !== null ? !templateMatches(name, identity.name) : defaultRequestName(path, url) !== identity.name) return false;
  if (identity.method && method.toUpperCase() !== identity.method.toUpperCase()) return false;
  const target = path ?? url;
  if (identity.url && target) {
    // The URL as sent ends with the path as written (the base URL before it, the query after).
    const pattern = new RegExp(`^[\\s\\S]*?${templatePattern(target)}/?(?:[?&#][\\s\\S]*)?$`, "i");
    let decoded = identity.url;
    try { decoded = decodeURI(identity.url); } catch { /* as sent */ }
    if (!pattern.test(identity.url) && !pattern.test(decoded)) return false;
  }
  return true;
}

/** Every request map in a YAML document with its path (`…/request`). */
function requestsIn(node: unknown, path: string[], out: { path: string[]; request: Record<string, unknown> }[]) {
  if (isMap(node)) {
    for (const pair of node.items) {
      const key = String((pair.key as { value?: unknown })?.value ?? pair.key);
      if (key === "request" && isMap(pair.value)) out.push({ path: [...path, key], request: (pair.value.toJSON() ?? {}) as Record<string, unknown> });
      requestsIn(pair.value, [...path, key], out);
    }
  } else if (isSeq(node)) node.items.forEach((item, i) => requestsIn(item, [...path, String(i)], out));
  return out;
}

export type Located = { ok: true; path: string[] } | { ok: false; message: string };

/** Where in `text` (the request's file, as it is now) the request of a validation run is, that
 * stood at `path` when it ran. A request with an `id` is found by it wherever it moved in
 * the file; one without must still be at `path` with the same name, method and path. When
 * that cannot be told for certain, nothing is: the edit would land on another request. */
export function locateRequest(text: string, path: string[], identity: RequestIdentity): Located {
  const doc = parseDocument(text);
  if (doc.errors.length) return { ok: false, message: "Fix the YAML syntax first." };
  const all = requestsIn(doc.contents, [], []);
  const same = (a: string[]) => a.length === path.length && a.every((part, i) => part === path[i]);
  if (identity.rec) {
    const withRec = all.filter((r) => scalar(r.request.id ?? r.request.rec) === identity.rec);
    if (withRec.length === 1) return { ok: true, path: withRec[0].path };
    const here = withRec.find((r) => same(r.path));
    if (withRec.length > 1 && here && sameRequest(here.request, identity)) return { ok: true, path: here.path };
    return { ok: false, message: PLAN_CHANGED };
  }
  const here = all.find((r) => same(r.path));
  if (here && scalar(here.request.id ?? here.request.rec) === null && sameRequest(here.request, identity)) return { ok: true, path: here.path };
  return { ok: false, message: PLAN_CHANGED };
}

const short = (text: string, max = 40) => { const one = text.replace(/\s+/g, " "); return one.length > max ? `${one.slice(0, max - 1)}…` : one; };

/** Text as the engine's template language writes it literally: there `${…}` is a reference and
 * `$$` a `$`, so every `$` is doubled (`contains`, `equals` and header checks are templates;
 * regular expressions without `${` and JSONPaths are not). */
export const templateLiteral = (text: string): string => text.replace(/\$/g, () => "$$");
const templateText = templateLiteral;

/** The text a body selection checks with `contains`: the raw text it stands for, or null when
 * the shown text does not occur in the raw body. */
export function bodyContainsText(selection: Extract<ResponseSelection, { part: "body" }>): string | null {
  if (selection.contains !== undefined) return selection.contains;
  return selection.end > selection.start ? selection.body.slice(selection.start, selection.end) : null;
}

export function assertionFor(selection: ResponseSelection | { part: "headerName"; name: string }, text: string, typescript = false): RequestAddition | null {
  const templateLiteral = (value: string) => (typescript ? value : templateText(value));
  if (selection.part === "headerName") return { kind: "assert", value: { header: { name: selection.name } }, label: `Add assertion: header ${selection.name} is present` };
  if (selection.part === "status") return { kind: "assert", value: { status: selection.status }, label: `Add assertion: status ${selection.status}` };
  if (selection.part === "header") {
    if (!text.trim()) return null;
    return { kind: "assert", value: { header: { name: selection.name, contains: templateLiteral(text) } }, label: `Add assertion: ${selection.name} contains “${short(text)}”` };
  }
  const raw = bodyContainsText(selection);
  if (!raw?.trim()) return null;
  return { kind: "assert", value: { contains: templateLiteral(raw) }, label: `Add assertion: contains “${short(raw)}”` };
}

/** Why a body selection offers no `contains` check, when it does not. */
export function noContainsReason(selection: ResponseSelection | { part: "headerName"; name: string }, text: string): string | null {
  if (selection.part !== "body" || !text.trim()) return null;
  return bodyContainsText(selection)?.trim() ? null : (selection.noContains ?? "The selected text is not in the response as received.");
}

/** A header value as the engine has it in `from: headers` text: only visible ASCII (and tab);
 * a value with anything else is left out there. */
const engineVisible = (value: string) => /^[\t\x20-\x7e]*$/.test(value);

/** The headers text the engine searches with `from: headers`: `name: value` lines, names in
 * lower case, without the headers whose value is not visible ASCII. */
export const engineHeaders = (lines: string[]): string => lines.flatMap((line) => {
  const at = line.indexOf(":");
  const value = line.slice(at + 1).trim();
  return engineVisible(value) ? [`${line.slice(0, at).trim().toLowerCase()}: ${value}\r\n`] : [];
}).join("");

export type ExtractorProposal = { regex: RegexProposal; value: Extractor; name: string; note: string };

/** A regex extractor for the selection, with a name for its variable. */
export function regexExtractor(selection: ResponseSelection): ExtractorProposal | null {
  if (selection.part === "status") return null;
  if (selection.start >= selection.end) return null;
  if (selection.part === "header") {
    const lines = selection.lines.filter((line) => line.includes(":") && !line.startsWith(":"));
    const text = engineHeaders(lines);
    // The selected header's line in that text: the n-th line with this name and value.
    const name = selection.name.toLowerCase();
    let lineStart = -1, offset = 0;
    for (const line of text.split("\r\n")) {
      if (line === `${name}: ${selection.value}`) { lineStart = offset; break; }
      offset += line.length + 2;
    }
    if (lineStart < 0) return null;
    const valueStart = lineStart + name.length + 2;
    const regex = buildRegex(text, valueStart + selection.start, valueStart + selection.end, { floor: lineStart, ceiling: text.indexOf("\r\n", lineStart), lineStart: true });
    return { regex, value: { from: "headers", regex: regex.regex }, name: suggestName(selection.value, selection.start, selection.name), note: note(regex) };
  }
  const regex = buildRegex(selection.body, selection.start, selection.end);
  const extra = selection.truncated ? " Only the start of the body was seen; the rest was not checked." : "";
  return { regex, value: { regex: regex.regex }, name: suggestName(selection.body, selection.start), note: note(regex) + extra };
}

function note(regex: RegexProposal): string {
  if (!regex.exact) return "The expression does not capture exactly the selected text; check it on the Extractors tab.";
  if (!regex.unique) return `The expression matches ${regex.matches} times; the first match is taken.`;
  return "";
}

/** A JSONPath extractor, when the body is JSON and the selection is one string or number. */
export function jsonPathExtractor(selection: ResponseSelection): { value: Extractor; name: string; path: string } | null {
  if (selection.part !== "body" || selection.end <= selection.start) return null;
  const path = jsonPathAt(selection.body, selection.start, selection.end);
  if (!path) return null;
  const last = /(?:\.|\[')([^.[\]']+)'?\]?$/.exec(path)?.[1];
  return { value: { jsonpath: path }, name: (last && variableName(last)) || suggestName(selection.body, selection.start), path };
}

// ---- Applying an addition to the plan text -----------------------------------------------

/** The text with `addition` added to the request at `path` (a request's path as the outline
 * gives it, ending in `request`; in a flow or shared transaction file it starts at `steps`).
 * An assertion is appended to `assert`, unless the same one is there; an extractor is added to
 * `extract` under its name, made unique. */
export function applyAddition(text: string, path: (string | number)[], addition: RequestAddition): { text: string; message: string; name?: string } {
  const doc = parseDocument(text);
  if (doc.errors.length) throw new Error("Fix the YAML syntax first.");
  const keys = path.map((part) => (typeof part === "string" && /^\d+$/.test(part) ? Number(part) : part));
  const request = doc.getIn(keys, true);
  if (!isMap(request)) throw new Error("The request is no longer at its place in the plan.");
  if (addition.kind === "assert") {
    const list = request.get("assert", true);
    const same = JSON.stringify(addition.value);
    if (isSeq(list) && list.items.some((item) => JSON.stringify((item as { toJSON?: () => unknown })?.toJSON?.() ?? item) === same)) return { text, message: "That assertion is already there." };
    if (isSeq(list)) list.add(doc.createNode(addition.value));
    else request.set("assert", doc.createNode([addition.value]));
    return { text: writeYaml(doc), message: "Assertion added." };
  }
  const map = request.get("extract", true);
  const taken = isMap(map) ? map.items.map((pair) => String((pair.key as { value?: unknown })?.value ?? pair.key)) : [];
  const name = uniqueName(addition.name, taken);
  if (isMap(map)) map.set(name, doc.createNode(addition.value));
  else request.set("extract", doc.createNode({ [name]: addition.value }));
  return { text: writeYaml(doc), message: `Extractor “${name}” added.`, name };
}

// ---- From what is on screen to what the response has ---------------------------------------

/** A selection of a head as the right-click menu reads it. Spaces and line breaks at its ends
 * are left out (a triple-click takes the line break too); a selection of a header's name and
 * value is its value; one of the name and the colon is the name. Null when it spans lines. */
export function menuHeadSelection(head: string, start: number, end: number): ResponseSelection | { part: "headerName"; name: string } | null {
  while (start < end && /\s/.test(head[start])) start++;
  while (end > start && /\s/.test(head[end - 1])) end--;
  if (end <= start) return null;
  const direct = selectionInHead(head, start, end);
  if (direct) return direct;
  const lineStart = head.lastIndexOf("\n", start - 1) + 1;
  let lineEnd = head.indexOf("\n", start);
  if (lineEnd < 0) lineEnd = head.length;
  if (end > lineEnd) return null;
  const line = head.slice(lineStart, lineEnd).replace(/\r$/, "");
  const colon = line.indexOf(":", line.startsWith(":") ? 1 : 0);
  if (colon < 0) return null;
  const rest = line.slice(colon + 1);
  const valueStart = lineStart + colon + 1 + (rest.length - rest.trimStart().length);
  if (end <= valueStart) return { part: "headerName", name: line.slice(0, colon).trim() };
  return selectionInHead(head, Math.max(start, valueStart), end);
}

/** A selection `start`–`end` in a head as shown (`HTTP/1.1 200 OK` or `:status: 200`, then
 * `Name: value` lines): the status, a header's value (offsets in the value), or a header's name;
 * null when it spans lines. */
export function selectionInHead(head: string, start: number, end: number): ResponseSelection | { part: "headerName"; name: string } | null {
  const lineStart = head.lastIndexOf("\n", start - 1) + 1;
  let lineEnd = head.indexOf("\n", start);
  if (lineEnd < 0) lineEnd = head.length;
  if (end > lineEnd) return null;
  const line = head.slice(lineStart, lineEnd).replace(/\r$/, "");
  const status = /^HTTP\/[\d.]+ (\d{3})\b/.exec(line) ?? /^:status:\s*(\d{3})\b/.exec(line);
  if (status) return { part: "status", status: Number(status[1]) };
  const colon = line.indexOf(":", line.startsWith(":") ? 1 : 0);
  if (colon < 0) return null;
  const name = line.slice(0, colon).trim();
  if (start - lineStart < colon) return end - lineStart <= colon ? { part: "headerName", name } : null;
  const raw = line.slice(colon + 1);
  const lead = raw.length - raw.trimStart().length;
  const value = raw.trim();
  const valueStart = lineStart + colon + 1 + lead;
  const from = Math.max(0, start - valueStart), to = Math.min(value.length, end - valueStart);
  if (to <= from) return null;
  const lines = head.split(/\r?\n/).filter((l) => l.trim() && !/^HTTP\/[\d.]+ /.test(l));
  return { part: "header", name, value, start: from, end: to, lines };
}

const occurrences = (text: string, piece: string): number[] => {
  const all: number[] = [];
  for (let at = text.indexOf(piece); at >= 0; at = text.indexOf(piece, at + 1)) all.push(at);
  return all;
};

/** What text selected at `start`–`end` of `shown` (the body as on screen) is in `raw` (the body
 * as received). With `laid` (JSON and form data laid out with a map back), the raw text the
 * selection stands for. Without it (a Prettier layout), the same text in the raw body: placed
 * when it occurs once there, or as often as on screen (the layout keeps the order); otherwise
 * only a `contains` check fits, and none when the raw body does not have the text. Null when
 * only layout is selected. */
export function bodySelection(shown: string, raw: string, laid: Laid | null, start: number, end: number, contentType: string, truncated = false): ResponseSelection | null {
  const base = { part: "body" as const, body: raw, contentType, truncated };
  if (shown === raw) return end > start ? { ...base, start, end } : null;
  const piece = shown.slice(start, end);
  if (!piece.trim()) return null;
  if (laid) {
    const mapped = toRaw(laid, start, end);
    return mapped ? { ...base, ...mapped } : null;
  }
  const inRaw = occurrences(raw, piece);
  if (!inRaw.length) return { ...base, start: 0, end: 0, contains: null, noContains: "The pretty-printed text is not in the body as received; select it in the raw view." };
  const inShown = occurrences(shown, piece);
  const nth = inShown.filter((at) => at < start).length;
  if (inRaw.length === 1 || inRaw.length === inShown.length) { const at = inRaw[inRaw.length === 1 ? 0 : nth]; return { ...base, start: at, end: at + piece.length }; }
  // Where in the raw body it is cannot be told: a check that it is there, no extractor.
  return { ...base, start: 0, end: 0, contains: piece };
}
