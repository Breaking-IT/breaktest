// Previews of a request's checks and extractors against a response Studio has: the recorded
// one, or the request's last validation response. Each runs as the engine runs it
// (crates/bt-engine/src/exec/extract.rs and exec/assert.rs): the same inputs, the same order of
// conditions, the same match numbers, groups, defaults and messages. Regular expressions go
// through `engine-regex.ts`, JSONPath through `json-path.ts`; what the preview cannot read the
// way the engine does is said in `notes` or `unavailable`, never guessed.

import { allMatches, engineRegex } from "./engine-regex.ts";
import { jsonText, parseJson, queryJson, type JsonNode } from "./json-path.ts";
import type { Recorded, Variable } from "./recorded.ts";

// ---- Responses ----------------------------------------------------------------------------

export type PreviewResponse = {
  source: "recorded" | "validation";
  /** What the user sees as the response's name: "Recorded" or "Last validation". */
  label: string;
  status: number;
  statusText?: string;
  httpVersion?: string;
  /** `Name: value` lines, without HTTP/2 pseudo headers. */
  headers: string[];
  body: string | null;
  bodyTruncated?: boolean;
  /** Why there is no body text (binary, not kept). */
  bodyNote?: string;
  ms: number | null;
  /** Bytes received for the response, as the size check counts them, when known. */
  size: number | null;
  /** What `size` is when it is not what the engine counts. */
  sizeNote?: string;
  url: string | null;
  /** The request as sent: request line and headers. */
  requestHead: string | null;
  /** The user's variables after the request (validation responses). */
  variables?: Record<string, string>;
};

const realHeaders = (lines: string[]) => lines.filter((line) => line.includes(":") && !line.startsWith(":") && line.trim());

export function responseFromRecorded(recorded: Recorded): PreviewResponse {
  const { request, response } = recorded;
  const body = response.body;
  return {
    source: "recorded", label: "Recorded response",
    status: response.status, statusText: response.statusText, httpVersion: response.httpVersion,
    headers: realHeaders(response.headers),
    body: body?.text ?? null, bodyTruncated: !!body?.truncated,
    bodyNote: !body ? undefined : body.binary ? "The body is binary; it is not previewed." : body.omitted ? `The body was not kept: ${body.omitted}.` : undefined,
    ms: recorded.timings?.total ?? null,
    size: body ? body.size : 0,
    sizeNote: "The recorded body's size; the engine counts the bytes received.",
    url: request.url,
    requestHead: [`${request.method} ${request.url}`, ...realHeaders(request.headers)].join("\r\n") + "\r\n",
  };
}

/** A validation sample as a preview response. */
export function responseFromSample(sample: { status: number; ms: number; received: number; url: string | null; requestHeaders: string | null; responseHeaders: string | null; responseBody: string | null; method?: string | null; variables?: Variable[] | null }, label = "Last validation response"): PreviewResponse {
  const lines = (sample.responseHeaders ?? "").split(/\r?\n/);
  const first = /^HTTP\/[\d.]+ \d{3}/.test(lines[0] ?? "") ? lines.shift()! : "";
  const statusText = /^HTTP\/[\d.]+ \d{3} ?(.*)$/.exec(first)?.[1] || undefined;
  return {
    source: "validation", label,
    status: sample.status, statusText, httpVersion: /^(HTTP\/[\d.]+)/.exec(first)?.[1],
    headers: realHeaders(lines),
    body: sample.responseBody,
    ms: sample.ms, size: sample.received,
    url: sample.url,
    requestHead: sample.requestHeaders,
    variables: sample.variables ? Object.fromEntries(sample.variables.map((v) => [v.name, v.value])) : undefined,
  };
}

type SampleLike = Parameters<typeof responseFromSample>[0] & { kind?: string; rec?: string | null; sourcePath?: string[] | null };
/** The last response of a request in a validation run's results: by its `id`, by its place in
 * a TypeScript file (`span`, UTF-8 offsets as the engine gives them) or by its path in a plan. */
export function lastSampleFor(items: readonly unknown[], match: { id?: string; path?: string[]; span?: { start: number; end: number } }): SampleLike | null {
  for (let i = items.length - 1; i >= 0; i--) {
    const s = items[i] as SampleLike | null;
    if (!s || typeof s !== "object" || s.kind !== "request" || typeof s.status !== "number") continue;
    if (match.id) { if (s.rec === match.id) return s; continue; }
    const at = s.sourcePath;
    if (!at) continue;
    if (match.span && at[0] === "@ts" && Number(at[2]) === match.span.start && Number(at[3]) === match.span.end) return s;
    if (match.path && at.length === match.path.length && at.every((part, j) => part === match.path![j])) return s;
  }
  return null;
}

/** A header value as the engine reads it (`HeaderValue::to_str`): visible ASCII and tab only. */
const visible = (value: string) => /^[\t\x20-\x7e]*$/.test(value);
export const splitHeader = (line: string): [string, string] => { const at = line.indexOf(":"); return [line.slice(0, at).trim(), line.slice(at + 1).trim()]; };

/** The values of a header, any case, as the engine has them. */
export function headerValues(response: PreviewResponse, name: string): string[] {
  const wanted = name.trim().toLowerCase();
  return response.headers.map(splitHeader).filter(([n, v]) => n.toLowerCase() === wanted && visible(v)).map(([, v]) => v);
}

/** The response headers as one text, as `from: headers` reads them: `name: value\r\n` lines,
 * names in lower case. `lines[i]` is the header line each text line came from. */
export function headersText(response: PreviewResponse): { text: string; lines: number[] } {
  let text = "";
  const lines: number[] = [];
  response.headers.forEach((line, i) => {
    const [name, value] = splitHeader(line);
    if (!visible(value)) return;
    text += `${name.toLowerCase()}: ${value}\r\n`;
    lines.push(i);
  });
  return { text, lines };
}

export type Input = "body" | "headers" | "status" | "url" | "requestHeaders" | { variable: string };
export const inputName = (input: unknown): Input => {
  if (input && typeof input === "object" && typeof (input as { variable?: unknown }).variable === "string") return { variable: (input as { variable: string }).variable };
  return (["body", "headers", "status", "url", "requestHeaders"] as const).find((name) => name === input) ?? "body";
};
export const describeInput = (input: Input): string => typeof input === "object" ? `variable ${input.variable}` : input === "requestHeaders" ? "request headers" : input === "url" ? "URL" : input;

/** The text an extractor reads or a check tests; null when the preview does not have it. */
export function inputText(response: PreviewResponse, input: Input): { text: string } | { missing: string } {
  if (typeof input === "object") {
    const value = response.variables?.[input.variable];
    return value === undefined ? { missing: `The value of variable ${input.variable} is not known here.` } : { text: value };
  }
  switch (input) {
    case "body": return response.body === null ? { missing: response.bodyNote ?? "The response has no body text." } : { text: response.body };
    case "headers": return { text: headersText(response).text };
    case "status": return { text: String(response.status) };
    case "url": return response.url === null ? { missing: "The URL is not known." } : { text: response.url };
    case "requestHeaders": return response.requestHead === null ? { missing: "The request headers are not known." } : { text: response.requestHead };
  }
}

// ---- Values written in the plan ------------------------------------------------------------

/** How values are written: YAML plans write templates (`${name}`, `$$` for `$`); TypeScript
 * writes text, with `${expression}` in the form for a value that is code. */
export type Dialect = "yaml" | "typescript";

/** The text a written value stands for, or the variables it needs when they are not known. */
export function resolveValue(written: string, dialect: Dialect, variables?: Record<string, string>): { text: string } | { needs: string } {
  let out = "", at = 0;
  while (at < written.length) {
    const dollar = written.indexOf("$", at);
    if (dollar < 0) { out += written.slice(at); break; }
    out += written.slice(at, dollar);
    if (dialect === "yaml" && written[dollar + 1] === "$") { out += "$"; at = dollar + 2; continue; }
    if (written[dollar + 1] !== "{") { out += "$"; at = dollar + 1; continue; }
    const close = written.indexOf("}", dollar);
    if (close < 0) { out += written.slice(dollar); break; }
    const inner = written.slice(dollar + 2, close).trim();
    const name = /^(?:vu\.vars\.)?([A-Za-z_][\w]*)$/.exec(inner)?.[1] ?? /^vu\.vars\[["']([^"']+)["']\]$/.exec(inner)?.[1];
    const known = name !== undefined ? variables?.[name] : undefined;
    if (known === undefined) return { needs: inner };
    out += known;
    at = close + 1;
  }
  return { text: out };
}

const scalarText = (value: unknown): string => typeof value === "string" ? value : value === null || value === undefined ? "" : String(value);

// ---- Extractors ----------------------------------------------------------------------------

export type Extractor = {
  from?: unknown; source?: string; regex?: string; jsonpath?: string; header?: string; css?: string; xpath?: string;
  namespaces?: Record<string, string>; fragment?: boolean; boundary?: { left: string; right: string };
  group?: string | number; template?: string; which?: string | number; match?: string | number; required?: boolean; default?: string; compat?: string;
};
export type ExtractorKind = "regex" | "jsonpath" | "header" | "css" | "xpath" | "boundary" | "whole";
export const extractorKind = (e: Extractor): ExtractorKind =>
  e.regex !== undefined && e.regex !== null ? "regex" : e.jsonpath != null ? "jsonpath" : e.header != null ? "header" : e.css != null ? "css" : e.xpath != null ? "xpath" : e.boundary != null ? "boundary" : "whole";
export const extractorInput = (e: Extractor): Input => e.from !== undefined && e.from !== null ? inputName(e.from) : e.source === "responseHeaders" ? "headers" : "body";

/** Where a match is, for showing it in the response: in the body (offsets in the body text) or
 * in a header line (its index in `headers`, offsets in its value). */
export type Place = { in: "body"; start: number; end: number } | { in: "header"; line: number; start: number; end: number };
export type FoundValue = { value: string; place?: Place; groups?: (string | undefined)[] };

export type ExtractPreview = {
  /** Every value found, in order: match number n is `found[n - 1]`. */
  found: FoundValue[];
  /** Which match is taken. */
  which: "first" | "random" | "all" | number;
  /** The index in `found` of the value taken (null with `all`, `random` or nothing found). */
  chosen: number | null;
  /** What the variable gets; null when it is left unset (or as it was). With `all` in YAML the
   * matches one per line; in TypeScript see `list`. */
  value: string | null;
  /** In TypeScript, an extractor with `all` stores an array: every match in order, `[default]`
   * or `[]` when nothing matched. Null otherwise. */
  list: string[] | null;
  usedDefault: boolean;
  /** The request fails: nothing found, no default, required. */
  problem: string | null;
  /** The extractor cannot be compiled (as the engine would report it). */
  error: string | null;
  /** The preview cannot run it; the reason. */
  unavailable: string | null;
  notes: string[];
};

function which(e: Extractor): ExtractPreview["which"] {
  const raw = e.which ?? e.match;
  if (raw === "random" || raw === "all") return raw;
  const n = typeof raw === "number" ? raw : typeof raw === "string" && /^\d+$/.test(raw.trim()) ? Number(raw) : null;
  return n === null ? "first" : Math.max(1, Math.floor(n));
}

/** JMeter template parts: `$1$` is group 1, everything else text. */
export function parseTemplate(template: string): (string | number)[] {
  const parts: (string | number)[] = [];
  let text = "", rest = template;
  for (let start = rest.indexOf("$"); start >= 0; start = rest.indexOf("$")) {
    const after = rest.slice(start + 1), digits = /^\d+/.exec(after)?.[0] ?? "";
    if (digits && after[digits.length] === "$") {
      text += rest.slice(0, start);
      if (text) parts.push(text);
      text = ""; parts.push(Number(digits)); rest = after.slice(digits.length + 1);
    } else { text += rest.slice(0, start + 1); rest = after; }
  }
  text += rest;
  if (text) parts.push(text);
  return parts;
}

/** Places of a match in the input text, as places in the response. */
function placeIn(input: Input, response: PreviewResponse, start: number, end: number): Place | undefined {
  if (input === "body") return { in: "body", start, end };
  if (input !== "headers") return undefined;
  const { text, lines } = headersText(response);
  let lineStart = 0;
  for (let i = 0; i < lines.length; i++) {
    const lineEnd = text.indexOf("\r\n", lineStart);
    if (start >= lineStart && start <= lineEnd) {
      const name = splitHeader(response.headers[lines[i]])[0];
      const valueStart = lineStart + name.length + 2;
      return { in: "header", line: lines[i], start: Math.max(0, start - valueStart), end: Math.max(0, Math.min(end, lineEnd) - valueStart) };
    }
    lineStart = lineEnd + 2;
  }
  return undefined;
}

/** The values of a JSONPath, with their places when the input is the body. */
function jsonPathValues(path: string, text: string, input: Input): { found: FoundValue[] } | { error: string } | { notJson: true } {
  const root = parseJson(text);
  if (!root) return { notJson: true };
  try {
    return { found: queryJson(path, root).map(({ node }) => ({ value: jsonText(node), place: input === "body" ? { in: "body" as const, start: node.start, end: node.end } : undefined })) };
  } catch (error) { return { error: error instanceof Error ? error.message : String(error) }; }
}

/** CSS and XPath run in the browser's own HTML and XML parsers; elsewhere they are not previewed. */
function domValues(e: Extractor, kind: "css" | "xpath", text: string): { found: FoundValue[]; notes: string[] } | { unavailable: string } | { error: string } {
  const Parser = (globalThis as { DOMParser?: typeof DOMParser }).DOMParser;
  if (!Parser) return { unavailable: `${kind === "css" ? "CSS" : "XPath"} extractors are previewed in the app only.` };
  const xml = /^\s*<\?xml/.test(text) || (kind === "xpath" && !/<html[\s>]/i.test(text) && /^\s*</.test(text));
  const doc = new Parser().parseFromString(text, xml ? "application/xml" : "text/html");
  if (kind === "css") {
    let nodes: Element[];
    try { nodes = [...doc.querySelectorAll(e.css!)]; } catch (error) { return { error: `invalid CSS selector: ${error instanceof Error ? error.message : error}` }; }
    const attribute = e.group === undefined || e.group === null ? null : String(e.group);
    return { found: nodes.flatMap((node) => attribute === null ? [{ value: node.textContent ?? "" }] : node.hasAttribute(attribute) ? [{ value: node.getAttribute(attribute)! }] : []), notes: ["Read with the browser's HTML parser; the engine's (html5ever) builds the same tree for well-formed pages."] };
  }
  const notes = ["Read with the browser's XPath 1.0; the engine's XPath 2 functions (lower-case, matches, …) and `*:name` are not previewed."];
  const namespaces = e.namespaces ?? {};
  try {
    const result = doc.evaluate(e.xpath!, doc, (prefix) => (prefix ? namespaces[prefix] ?? doc.documentElement?.lookupNamespaceURI(prefix) ?? null : null), XPathResult.ANY_TYPE, null);
    if (result.resultType === XPathResult.STRING_TYPE) return { found: [{ value: result.stringValue }], notes };
    if (result.resultType === XPathResult.NUMBER_TYPE) return { found: [{ value: String(result.numberValue) }], notes };
    if (result.resultType === XPathResult.BOOLEAN_TYPE) return { found: [{ value: String(result.booleanValue) }], notes };
    const found: FoundValue[] = [];
    const serializer = typeof XMLSerializer === "undefined" ? null : new XMLSerializer();
    for (let node = result.iterateNext(); node; node = result.iterateNext()) found.push({ value: e.fragment && serializer ? serializer.serializeToString(node) : node.textContent ?? "" });
    return { found, notes };
  } catch (error) { return { error: `invalid XPath: ${error instanceof Error ? error.message : error}` }; }
}

/** What the extractor `name` takes from `response`, as the engine would. */
export function previewExtractor(name: string, e: Extractor, response: PreviewResponse, dialect: Dialect = "yaml"): ExtractPreview {
  const kind = extractorKind(e), input = extractorInput(e), take = which(e);
  const base: ExtractPreview = { found: [], which: take, chosen: null, value: null, list: null, usedDefault: false, problem: null, error: null, unavailable: null, notes: [] };
  const what = `${kind === "whole" ? "a value" : kind === "boundary" ? `boundaries \`${e.boundary?.left ?? ""}\` … \`${e.boundary?.right ?? ""}\`` : `${kind === "jsonpath" ? "JSONPath" : kind === "css" ? "CSS selector" : kind === "xpath" ? "XPath" : kind} \`${e[kind as "regex"]}\``} in ${describeInput(input) === "body" ? "the body" : `the ${describeInput(input)}`}`;
  let found: FoundValue[] = [];
  if (kind === "header") {
    if (!/^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/.test(e.header ?? "")) return { ...base, error: `\`${e.header ?? ""}\` is not a valid header name` };
    if (input === "requestHeaders") {
      const head = inputText(response, input);
      if ("missing" in head) return { ...base, unavailable: head.missing };
      found = head.text.split(/\r?\n/).slice(1).flatMap((line) => { const at = line.indexOf(":"); return at > 0 && line.slice(0, at).trim().toLowerCase() === e.header!.toLowerCase() ? [{ value: line.slice(at + 1).trim() }] : []; });
    } else {
      const wanted = e.header!.toLowerCase();
      response.headers.forEach((line, i) => { const [n, v] = splitHeader(line); if (n.toLowerCase() === wanted && visible(v)) found.push({ value: v, place: { in: "header", line: i, start: 0, end: v.length } }); });
    }
  } else {
    const source = inputText(response, input);
    if ("missing" in source) return { ...base, unavailable: source.missing };
    const text = source.text;
    if (kind === "regex") {
      const compiled = engineRegex(e.regex!, text);
      base.notes.push(...compiled.notes);
      if (compiled.error) return { ...base, error: `\`${e.regex}\` is not a valid regular expression: ${compiled.error}` };
      if (!compiled.regex) return { ...base, unavailable: compiled.unsupported };
      const asked = typeof e.group === "number" ? e.group : typeof e.group === "string" && /^\d+$/.test(e.group) ? Number(e.group) : 1;
      // A group the pattern does not have is the whole match, as in the engine.
      const group = compiled.groups < asked ? 0 : asked;
      const template = e.template != null ? parseTemplate(e.template) : null;
      for (const match of allMatches(compiled.regex, text)) {
        const groups = [...match];
        if (template) { found.push({ value: template.map((p) => typeof p === "number" ? match[p] ?? "" : p).join(""), place: placeIn(input, response, match.index, match.index + match[0].length), groups }); continue; }
        if (match[group] === undefined) continue;
        const at = match.indices?.[group];
        found.push({ value: match[group], place: at ? placeIn(input, response, at[0], at[1]) : undefined, groups });
      }
    } else if (kind === "jsonpath") {
      const result = jsonPathValues(e.jsonpath!, text, input);
      if ("error" in result) return { ...base, error: result.error };
      if ("found" in result) found = result.found;
      else base.notes.push(`The ${describeInput(input)} is not JSON.`);
    } else if (kind === "css" || kind === "xpath") {
      const result = domValues(e, kind, text);
      if ("unavailable" in result) return { ...base, unavailable: result.unavailable };
      if ("error" in result) return { ...base, error: result.error };
      found = result.found; base.notes.push(...result.notes);
    } else if (kind === "boundary") {
      const left = e.boundary?.left ?? "", right = e.boundary?.right ?? "";
      let at = 0;
      for (;;) {
        const start = text.indexOf(left, at);
        if (start < 0) break;
        const from = start + left.length, end = text.indexOf(right, from);
        if (end < 0) break;
        found.push({ value: text.slice(from, end), place: placeIn(input, response, from, end) });
        at = end + right.length;
        if (!left && !right) break;
      }
    } else found.push({ value: text, place: input === "body" ? { in: "body", start: 0, end: text.length } : undefined });
  }
  let chosen: number | null = null, value: string | null = null;
  if (found.length) {
    if (take === "first") chosen = 0;
    else if (typeof take === "number") chosen = take <= found.length ? take - 1 : null;
    if (take === "all") value = found.map((f) => f.value).join("\n");
    else if (take === "random") value = found[0].value;
    else if (chosen !== null) value = found[chosen].value;
  }
  let usedDefault = false;
  if (value === null && e.default !== undefined && e.default !== null) {
    const resolved = resolveValue(String(e.default), dialect, response.variables);
    value = "text" in resolved ? resolved.text : `\${${resolved.needs}}`;
    usedDefault = true;
  }
  const required = e.required ?? (e.default === undefined || e.default === null);
  const problem = value === null && required ? `extractor \`${name}\` found nothing: ${what}` : null;
  if (take === "random" && found.length > 1) base.notes.push(`One of the ${found.length} matches is taken at random each time.`);
  const list = dialect === "typescript" && take === "all" ? (found.length ? found.map((f) => f.value) : value !== null ? [value] : []) : null;
  return { ...base, found, chosen, value, list, usedDefault, problem };
}

/** How code reads an all-match variable in TypeScript: the expression of each element as the
 * preview lists them, and a hint with the exact expressions for the first element, the count and
 * a loop. */
export function listUse(name: string): { element: (index: number) => string; hint: string } {
  const ref = /^[A-Za-z_$][\w$]*$/.test(name) ? `vu.vars.${name}` : `vu.vars[${JSON.stringify(name)}]`;
  return {
    element: (index) => `${ref}[${index}]`,
    hint: `${ref}[0] is the first match, ${ref}.length the count; for (const value of ${ref}) { … } goes through them.`,
  };
}

// ---- Checks --------------------------------------------------------------------------------

export type Assertion = {
  status?: unknown; header?: { name: string; contains?: string; equals?: string; regex?: string };
  contains?: string; notContains?: string; regex?: string; jsonpath?: string; equals?: unknown; in?: unknown;
  size?: { min?: unknown; max?: unknown }; duration?: { max?: unknown }; maxDuration?: unknown; maxSize?: unknown; not?: Assertion;
};

export type CondPreview = {
  /** The condition in plain words, as it must hold ("status is 200", "body does not contain x"). */
  words: string;
  /** Whether it holds as wanted; null when it cannot be told here. */
  pass: boolean | null;
  /** What the response has, for the user to compare. */
  actual: string;
  /** The engine's message when it fails; why it cannot be told when `pass` is null. */
  message: string | null;
  notes: string[];
  /** Where the tested part is in the response, for showing it. */
  place?: Place;
};
export type CheckPreview = { pass: boolean | null; conds: CondPreview[] };

const short = (text: string, max = 80) => ([...text].length > max ? `${[...text].slice(0, max).join("")}…` : text);

/** A status code or class as accepted codes, as the engine reads it. */
export function statusRange(code: unknown): [number, number] | null {
  const text = String(code).trim();
  if (/^\d+$/.test(text)) { const n = Number(text); return n >= 100 && n <= 599 ? [n, n] : null; }
  const m = /^([1-5])[xX][xX]$/.exec(text);
  return m ? [Number(m[1]) * 100, Number(m[1]) * 100 + 99] : null;
}
export const statusCodes = (status: unknown): unknown[] => (Array.isArray(status) ? status : [status]);
const rangesText = (ranges: [number, number][]) => ranges.map(([lo, hi]) => (lo === hi ? String(lo) : hi - lo === 99 && lo % 100 === 0 ? `${lo / 100}xx` : `${lo}-${hi}`)).join(" or ");

/** A size as the engine reads it: bytes, or text with B, KB, MB, GB (units of 1024). */
export function sizeBytes(size: unknown): number | null {
  if (typeof size === "number") return size;
  const m = /^\s*([\d.]+)\s*([a-zA-Z]*)\s*$/.exec(String(size ?? ""));
  if (!m) return null;
  const factor: Record<string, number> = { "": 1, b: 1, kb: 1024, kib: 1024, k: 1024, mb: 1 << 20, mib: 1 << 20, m: 1 << 20, gb: 1 << 30, gib: 1 << 30, g: 1 << 30 };
  const f = factor[m[2].toLowerCase()];
  return f === undefined || Number.isNaN(Number(m[1])) ? null : Math.round(Number(m[1]) * f);
}
/** A duration as the engine reads it (`500ms`, `2s`, `1m30s`), in milliseconds. */
export function durationMs(duration: unknown): number | null {
  if (duration === 0 || duration === "0") return 0;
  const text = String(duration ?? "").trim();
  if (!text) return null;
  let total = 0, rest = text;
  while (rest) {
    const m = /^([\d.]+)\s*(ms|s|min|m|h)/.exec(rest);
    if (!m) return null;
    total += Number(m[1]) * ({ ms: 1, s: 1000, m: 60000, min: 60000, h: 3600000 } as Record<string, number>)[m[2]];
    rest = rest.slice(m[0].length);
  }
  return total;
}
const ms = (value: number) => (value >= 1000 ? `${+(value / 1000).toFixed(2)}s` : `${+value.toFixed(1)}ms`);

/** The conditions of a check as the engine compiles them, each with whether it must hold. */
type Cond = { want: boolean; test: Test };
type Test =
  | { k: "status"; ranges: [number, number][]; written: unknown }
  | { k: "header"; name: string; op: null | { k: "contains" | "equals" | "regex"; value: string } }
  | { k: "text"; input: Input; op: { k: "contains" | "equals" | "regex"; value: string } }
  | { k: "jsonpath"; input: Input; path: string; equals: string | null }
  | { k: "size"; min: number | null; max: number | null }
  | { k: "duration"; max: number };
export function conditions(a: Assertion, want = true, out: Cond[] = []): Cond[] {
  const input = a.in !== undefined && a.in !== null ? inputName(a.in) : "body";
  if (a.status !== undefined && a.status !== null) out.push({ want, test: { k: "status", ranges: statusCodes(a.status).map(statusRange).filter((r): r is [number, number] => !!r), written: a.status } });
  if (a.header) {
    const h = a.header;
    const op = h.contains != null ? { k: "contains" as const, value: scalarText(h.contains) } : h.equals != null ? { k: "equals" as const, value: scalarText(h.equals) } : h.regex != null ? { k: "regex" as const, value: scalarText(h.regex) } : null;
    out.push({ want, test: { k: "header", name: String(h.name ?? "").trim(), op } });
  }
  if (a.contains != null) out.push({ want, test: { k: "text", input, op: { k: "contains", value: scalarText(a.contains) } } });
  if (a.notContains != null) out.push({ want: !want, test: { k: "text", input, op: { k: "contains", value: scalarText(a.notContains) } } });
  if (a.regex != null) out.push({ want, test: { k: "text", input, op: { k: "regex", value: scalarText(a.regex) } } });
  if (a.jsonpath != null) out.push({ want, test: { k: "jsonpath", input, path: scalarText(a.jsonpath), equals: a.equals === undefined || a.equals === null ? null : scalarText(a.equals) } });
  else if (a.equals !== undefined && a.equals !== null) out.push({ want, test: { k: "text", input, op: { k: "equals", value: scalarText(a.equals) } } });
  const min = a.size?.min != null ? sizeBytes(a.size.min) : null;
  const max = a.size?.max != null ? sizeBytes(a.size.max) : a.maxSize != null ? sizeBytes(a.maxSize) : null;
  if (min !== null || max !== null) out.push({ want, test: { k: "size", min, max } });
  const limit = a.duration?.max != null ? durationMs(a.duration.max) : a.maxDuration != null ? durationMs(a.maxDuration) : null;
  if (limit !== null) out.push({ want, test: { k: "duration", max: limit } });
  if (a.not) conditions(a.not, !want, out);
  return out;
}

const quote = (text: string) => `“${short(text, 60)}”`;
/** One condition in plain words, as it must hold. */
function condWords({ want, test }: Cond): string {
  const not = want ? "" : "not ";
  switch (test.k) {
    case "status": return `status is ${not}${statusCodes(test.written).map(String).join(" or ")}`;
    case "header": {
      if (!test.op) return `header ${test.name} is ${want ? "present" : "absent"}`;
      const verb = { contains: want ? "contains" : "does not contain", equals: want ? "equals" : "does not equal", regex: want ? "matches" : "does not match" }[test.op.k];
      return `header ${test.name} ${verb} ${test.op.k === "regex" ? `/${test.op.value}/` : quote(test.op.value)}`;
    }
    case "text": {
      const what = describeInput(test.input), plural = test.input === "headers" || test.input === "requestHeaders";
      const verb = { contains: want ? (plural ? "contain" : "contains") : plural ? "do not contain" : "does not contain", equals: want ? (plural ? "equal" : "equals") : plural ? "do not equal" : "does not equal", regex: want ? (plural ? "match" : "matches") : plural ? "do not match" : "does not match" }[test.op.k];
      return `${what} ${verb} ${test.op.k === "regex" ? `/${test.op.value}/` : quote(test.op.value)}`;
    }
    case "jsonpath": {
      const what = test.input === "body" ? "body" : describeInput(test.input);
      return test.equals === null ? `${what} ${test.path} ${want ? "exists" : "does not exist"}` : `${what} ${test.path} ${want ? "equals" : "does not equal"} ${quote(test.equals)}`;
    }
    case "size": {
      const range = test.min !== null && test.max !== null ? `between ${bytes(test.min)} and ${bytes(test.max)}` : test.min !== null ? `at least ${bytes(test.min)}` : `at most ${bytes(test.max!)}`;
      return `size is ${not}${range}`;
    }
    case "duration": return `response time is ${not}at most ${ms(test.max)}`;
  }
}
const bytes = (n: number) => (n >= 1 << 20 && n % (1 << 20) === 0 ? `${n / (1 << 20)} MB` : n >= 1024 && n % 1024 === 0 ? `${n / 1024} KB` : `${n} B`);

/** A check in plain words: its conditions joined with "and". */
export function describeCheck(a: Assertion): string {
  const conds = conditions(a);
  return conds.length ? conds.map(condWords).join(" and ") : "(empty check)";
}

/** An extractor in plain words: what it reads, how, and which match. */
export function describeExtractor(name: string, e: Extractor): string {
  const kind = extractorKind(e), input = extractorInput(e);
  const where = input === "body" ? "body" : describeInput(input);
  const how = kind === "jsonpath" ? `${where} ${e.jsonpath}` : kind === "header" ? `header ${e.header}${input === "requestHeaders" ? " (sent)" : ""}` : kind === "regex" ? `${where} regex /${e.regex}/${e.template != null ? ` as ${e.template}` : e.group != null && String(e.group) !== "1" ? ` group ${e.group}` : ""}` : kind === "css" ? `${where} CSS ${e.css}${e.group != null ? ` @${e.group}` : ""}` : kind === "xpath" ? `${where} XPath ${e.xpath}` : kind === "boundary" ? `${where} between ${quote(e.boundary?.left ?? "")} and ${quote(e.boundary?.right ?? "")}` : `the whole ${where}`;
  const take = which(e);
  const match = take === "first" ? "" : take === "all" ? ", all matches" : take === "random" ? ", a random match" : `, match ${take}`;
  const fallback = e.default != null ? `, default ${quote(String(e.default))}` : "";
  const optional = e.required === false ? ", optional" : "";
  return `${name} ← ${how}${match}${fallback}${optional}`;
}

/** The response's text a condition tests, resolved; or why it cannot be told. */
function cond(c: Cond, response: PreviewResponse, dialect: Dialect): CondPreview {
  const words = condWords(c), want = c.want, notes: string[] = [];
  const result = (held: boolean, actual: string, message: string, place?: Place): CondPreview => ({ words, pass: held === want, actual, message: held === want ? null : message, notes, place });
  const unknown = (why: string): CondPreview => ({ words, pass: null, actual: "", message: why, notes });
  const expected = (value: string): { text: string } | { needs: string } => resolveValue(value, dialect, response.variables);
  const t = c.test;
  switch (t.k) {
    case "status": {
      const held = t.ranges.some(([lo, hi]) => response.status >= lo && response.status <= hi);
      return result(held, String(response.status), want ? `status ${response.status}, expected ${rangesText(t.ranges)}` : `status ${response.status}, which \`not\` excludes`);
    }
    case "header": {
      const lines = response.headers.map((line, i) => [i, ...splitHeader(line)] as const).filter(([, n, v]) => n.toLowerCase() === t.name.toLowerCase() && visible(v));
      const values = lines.map(([, , v]) => v);
      const place = lines.length ? { in: "header" as const, line: lines[0][0], start: 0, end: lines[0][2].length } : undefined;
      if (!t.op) return result(values.length > 0, values.length ? values.join(", ") : "(absent)", want ? `header \`${t.name}\` is missing` : `header \`${t.name}\` is present`, place);
      let wanted: string;
      if (t.op.k === "regex") wanted = t.op.value;
      else { const e = expected(t.op.value); if ("needs" in e) return unknown(`Uses \${${e.needs}}, which is known only when the test runs.`); wanted = e.text; }
      let held = false;
      for (const value of values) {
        if (t.op.k === "contains") held = value.includes(wanted);
        else if (t.op.k === "equals") held = value === wanted;
        else {
          const rx = engineRegex(wanted, value);
          notes.push(...rx.notes);
          if (rx.error) return { ...unknown(`header check: \`${wanted}\` is not a valid regular expression: ${rx.error}`), pass: false };
          if (!rx.regex) return unknown(rx.unsupported ?? "Not previewed.");
          held = allMatches(rx.regex, value, 1).length > 0;
        }
        if (held) break;
      }
      if (!values.length) return { words, pass: !want, actual: "(absent)", message: want ? `header \`${t.name}\` is missing` : null, notes, place };
      const how = { contains: "contain", equals: "be", regex: "match" }[t.op.k];
      return result(held, values.join(", "), want ? `header \`${t.name}\` is \`${short(values.join(", "))}\`, expected it to ${how} \`${wanted}\`` : `header \`${t.name}\` is \`${short(values.join(", "))}\`, which \`not\` excludes`, place);
    }
    case "text": {
      const source = inputText(response, t.input);
      if ("missing" in source) return unknown(source.missing);
      const text = source.text, what = t.input === "body" ? "the body" : `the ${describeInput(t.input)}`;
      const plural = t.input === "headers" || t.input === "requestHeaders";
      const [does, is, s] = plural ? ["do", "are", ""] : ["does", "is", "s"];
      if (t.op.k === "regex") {
        const rx = engineRegex(t.op.value, text);
        notes.push(...rx.notes);
        if (rx.error) return { ...unknown(`check: \`${t.op.value}\` is not a valid regular expression: ${rx.error}`), pass: false };
        if (!rx.regex) return unknown(rx.unsupported ?? "Not previewed.");
        const first = allMatches(rx.regex, text, 1)[0];
        const place = first ? placeIn(t.input, response, first.index, first.index + first[0].length) : undefined;
        return result(!!first, first ? first[0] : "(no match)", want ? `${what} ${does} not match \`${t.op.value}\`` : `${what} match${plural ? "" : "es"} \`${t.op.value}\``, place);
      }
      const e = expected(t.op.value);
      if ("needs" in e) return unknown(`Uses \${${e.needs}}, which is known only when the test runs.`);
      if (t.op.k === "contains") {
        const at = e.text ? text.indexOf(e.text) : 0;
        return result(at >= 0, at >= 0 ? `found at ${at}` : "(not found)", want ? `${what} ${does} not contain \`${e.text}\`` : `${what} contain${s} \`${e.text}\``, at >= 0 ? placeIn(t.input, response, at, at + e.text.length) : undefined);
      }
      return result(text === e.text, short(text), want ? `${what} ${is} \`${short(text)}\`, expected \`${e.text}\`` : `${what} ${is} \`${e.text}\`, which \`not\` excludes`);
    }
    case "jsonpath": {
      const source = inputText(response, t.input);
      if ("missing" in source) return unknown(source.missing);
      const root: JsonNode | null = parseJson(source.text);
      if (!root) return { words, pass: !want, actual: "(not JSON)", message: want ? `${t.input === "body" ? "the body" : `the ${describeInput(t.input)}`} is not JSON` : null, notes };
      let found;
      try { found = queryJson(t.path, root); } catch (error) { return { ...unknown(error instanceof Error ? error.message : String(error)), pass: false }; }
      const values = found.map(({ node }) => jsonText(node));
      let wanted: string | null = null;
      if (t.equals !== null) { const e = expected(t.equals); if ("needs" in e) return unknown(`Uses \${${e.needs}}, which is known only when the test runs.`); wanted = e.text; }
      const held = values.length > 0 && (wanted === null || values.includes(wanted));
      const hit = wanted === null ? found[0] : found[values.indexOf(wanted)] ?? found[0];
      const place = hit && t.input === "body" ? { in: "body" as const, start: hit.node.start, end: hit.node.end } : undefined;
      const message = want ? (!values.length ? `\`${t.path}\` selects nothing` : `\`${t.path}\` is \`${values[0]}\`, expected \`${wanted}\``) : wanted !== null ? `\`${t.path}\` is \`${wanted}\`, which \`not\` excludes` : `\`${t.path}\` selects \`${values[0]}\`, which \`not\` excludes`;
      return result(held, values.length ? values.map((v) => short(v, 40)).join(", ") : "(nothing)", message, place);
    }
    case "size": {
      if (response.size === null) return unknown("The size of this response is not known.");
      if (response.sizeNote) notes.push(response.sizeNote);
      const held = (t.min === null || response.size >= t.min) && (t.max === null || response.size <= t.max);
      const bounds = t.min !== null && t.max !== null ? `${t.min} to ${t.max} bytes` : t.min !== null ? `at least ${t.min} bytes` : `limit ${t.max}`;
      return result(held, bytes(response.size), want ? `received ${response.size} bytes, ${bounds}` : `received ${response.size} bytes, which \`not\` excludes (${bounds})`);
    }
    case "duration": {
      if (response.ms === null) return unknown("The time of this response is not known.");
      if (response.source === "recorded") notes.push("The time the recording took; a test run takes its own time.");
      const held = response.ms <= t.max;
      return result(held, ms(response.ms), want ? `took ${ms(response.ms)}, limit ${ms(t.max)}` : `took ${ms(response.ms)}, within ${ms(t.max)}, which \`not\` excludes`);
    }
  }
}

/** Whether `response` passes check `a`, condition by condition. */
export function previewCheck(a: Assertion, response: PreviewResponse, dialect: Dialect = "yaml"): CheckPreview {
  const conds = conditions(a).map((c) => cond(c, response, dialect));
  const pass = conds.some((c) => c.pass === false) ? false : conds.some((c) => c.pass === null) || !conds.length ? null : true;
  return { pass, conds };
}

/** The rule a request has besides its checks: a 4xx or 5xx fails unless a check names a status
 * it must have. The message when it applies to `response`. */
export function defaultStatusProblem(checks: Assertion[], response: PreviewResponse): string | null {
  if (response.status < 400) return null;
  const all = checks.flatMap((a) => conditions(a));
  if (all.some((c) => c.want && c.test.k === "status")) return null;
  if (all.some((c) => !c.want && c.test.k === "status" && c.test.ranges.some(([lo, hi]) => response.status >= lo && response.status <= hi))) return null;
  return `status ${response.status}`;
}
