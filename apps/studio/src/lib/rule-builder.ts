// The guided assertion and extractor builders: their drafts, how a draft is written as the
// engine's check or extractor and read back, and what a piece picked from a response proposes.
// Only what the engine runs is offered (crates/bt-plan/src/model/assert.rs and extract.rs).

import { buildRegex, bodyContainsText, formatJsonPath, jsonPathAt, jsonValues, regexExtractor, suggestName, templateLiteral, uniqueName, variableName, type ResponseSelection } from "./response-actions.ts";
import { jsonText, parseJson, queryJson } from "./json-path.ts";
import { describeInput, statusRange, type Assertion, type Dialect, type Extractor, type ExtractorKind, type PreviewResponse } from "./rule-preview.ts";

// ---- Assertions ----------------------------------------------------------------------------

/** What a check looks at. `body`, `headers`, `url`, `requestHeaders` and `variable` are texts. */
export type AssertTarget = "status" | "header" | "body" | "headers" | "url" | "requestHeaders" | "variable" | "duration" | "size";
export type AssertOp = "is" | "exists" | "equals" | "contains" | "matches" | "atMost" | "between";
export type AssertDraft = {
  target: AssertTarget;
  /** The header's name (target `header`) or the variable's (target `variable`). */
  header: string; variable: string;
  /** For a text: the whole text, or the JSON value at `path`. */
  source: "whole" | "jsonpath"; path: string;
  op: AssertOp;
  negate: boolean;
  /** The expected value as written: codes for a status, text, a pattern, a duration. */
  value: string;
  min: string; max: string;
};

export const ASSERT_TARGETS: { value: AssertTarget; label: string; hint: string }[] = [
  { value: "status", label: "Status", hint: "the status code" },
  { value: "header", label: "A header", hint: "one response header" },
  { value: "body", label: "The body", hint: "the response body" },
  { value: "duration", label: "Response time", hint: "how long the request took" },
  { value: "size", label: "Size", hint: "bytes received" },
  { value: "headers", label: "All headers", hint: "the response headers as text" },
  { value: "url", label: "URL", hint: "the address that answered, after redirects" },
  { value: "requestHeaders", label: "Request as sent", hint: "request line and headers" },
  { value: "variable", label: "A variable", hint: "a value extracted earlier" },
];
const TEXTS: AssertTarget[] = ["body", "headers", "url", "requestHeaders", "variable"];
export const isText = (target: AssertTarget) => TEXTS.includes(target);

/** The conditions the engine has for what a draft looks at. */
export function assertOps(draft: Pick<AssertDraft, "target" | "source">): { value: AssertOp; label: string }[] {
  if (draft.target === "status") return [{ value: "is", label: "is" }];
  if (draft.target === "duration") return [{ value: "atMost", label: "is at most" }];
  if (draft.target === "size") return [{ value: "between", label: "is between" }];
  if (draft.target === "header") return [{ value: "exists", label: "is present" }, { value: "equals", label: "equals" }, { value: "contains", label: "contains" }, { value: "matches", label: "matches regex" }];
  if (draft.source === "jsonpath") return [{ value: "exists", label: "exists" }, { value: "equals", label: "equals" }];
  return [{ value: "contains", label: "contains" }, { value: "equals", label: "equals" }, { value: "matches", label: "matches regex" }];
}
/** JSONPath reads JSON: the body or a variable. */
export const canJsonPath = (target: AssertTarget) => target === "body" || target === "variable";

export const emptyAssertDraft = (target: AssertTarget = "status"): AssertDraft => fixDraft({ target, header: "", variable: "", source: "whole", path: "$.", op: "is", negate: false, value: target === "status" ? "200" : "", min: "", max: "" });

/** The draft with an operation that fits what it looks at. */
export function fixDraft(draft: AssertDraft): AssertDraft {
  const next = { ...draft };
  if (!canJsonPath(next.target)) next.source = "whole";
  const ops = assertOps(next).map((o) => o.value);
  if (!ops.includes(next.op)) next.op = ops[0];
  return next;
}

const typed = (text: string): string | number | boolean => (/^-?\d+(\.\d+)?$/.test(text.trim()) ? Number(text.trim()) : text.trim() === "true" ? true : text.trim() === "false" ? false : text);
const sizeValue = (text: string): string | number => (/^\d+$/.test(text.trim()) ? Number(text.trim()) : text.trim());

/** Status codes as written in the field: `200`, `2xx`, `200, 204`. */
export function statusValue(text: string): unknown {
  const codes = text.split(/[\s,]+|\bor\b/).map((s) => s.trim()).filter(Boolean).map((s) => (/^\d+$/.test(s) ? Number(s) : s));
  return codes.length === 1 ? codes[0] : codes;
}

/** What is wrong with a draft, in words; null when it can be written. */
export function assertProblem(draft: AssertDraft): string | null {
  if (draft.target === "status") {
    const codes = [statusValue(draft.value)].flat();
    if (!codes.length) return "Give a status code, such as 200 or 2xx.";
    const bad = codes.find((code) => !statusRange(code));
    return bad === undefined ? null : `${bad} is not a status code or a class such as 2xx.`;
  }
  if (draft.target === "header" && !/^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/.test(draft.header.trim())) return "Give the header's name.";
  if (draft.target === "variable" && !/^[A-Za-z_][\w.-]*$/.test(draft.variable.trim())) return "Give the variable's name.";
  if (draft.source === "jsonpath" && !draft.path.trim().startsWith("$")) return "A JSONPath starts with $.";
  if (draft.target === "duration" && !/^(\d+(\.\d+)?\s*(ms|s|m|min|h)\s*)+$/.test(draft.value.trim())) return "Give a time such as 500ms or 2s.";
  if (draft.target === "size" && !draft.min.trim() && !draft.max.trim()) return "Give a lower or an upper limit, such as 100KB.";
  if (["contains", "matches"].includes(draft.op) && !draft.value) return draft.op === "matches" ? "Give a regular expression." : "Give the text to look for.";
  return null;
}

/** A draft as the check the engine reads. */
export function assertionFromDraft(draft: AssertDraft): Assertion {
  const wrap = (inner: Assertion): Assertion => (draft.negate ? { not: inner } : inner);
  switch (draft.target) {
    case "status": return wrap({ status: statusValue(draft.value) });
    case "duration": return wrap({ duration: { max: draft.value.trim() } });
    case "size": return wrap({ size: { ...(draft.min.trim() ? { min: sizeValue(draft.min) } : {}), ...(draft.max.trim() ? { max: sizeValue(draft.max) } : {}) } });
    case "header": {
      const name = draft.header.trim();
      if (draft.op === "exists") return wrap({ header: { name } });
      return wrap({ header: { name, [draft.op === "matches" ? "regex" : draft.op]: draft.value } as Assertion["header"] });
    }
  }
  const input: Assertion["in"] | undefined = draft.target === "body" ? undefined : draft.target === "variable" ? { variable: draft.variable.trim() } : draft.target;
  const within = input === undefined ? {} : { in: input };
  if (draft.source === "jsonpath") return wrap({ jsonpath: draft.path.trim(), ...(draft.op === "equals" ? { equals: typed(draft.value) } : {}), ...within });
  if (draft.op === "contains" && draft.negate) return { notContains: draft.value, ...within };
  return wrap({ [draft.op === "matches" ? "regex" : draft.op]: draft.value, ...within } as Assertion);
}

const only = (object: object, allowed: string[]) => Object.keys(object).every((key) => allowed.includes(key));
const text = (value: unknown) => (value === undefined || value === null ? "" : String(value));

/** A check as a builder draft; null when it is more than the builder writes (several
 * conditions, nested `not`): it is then edited as a form. */
export function draftFromAssertion(written: unknown): AssertDraft | null {
  if (!written || typeof written !== "object" || Array.isArray(written)) return null;
  let a = written as Record<string, unknown>, negate = false;
  if (Object.keys(a).length === 1 && a.not && typeof a.not === "object" && !Array.isArray(a.not)) { a = a.not as Record<string, unknown>; negate = true; if ("not" in a || "notContains" in a) return null; }
  const base = emptyAssertDraft("body");
  const target = (input: unknown): Pick<AssertDraft, "target" | "variable"> | null => {
    if (input === undefined || input === null || input === "body") return { target: "body", variable: "" };
    if (typeof input === "object" && typeof (input as { variable?: unknown }).variable === "string") return { target: "variable", variable: (input as { variable: string }).variable };
    return ["headers", "url", "requestHeaders"].includes(String(input)) ? { target: input as AssertTarget, variable: "" } : null;
  };
  if (only(a, ["status"]) && a.status !== undefined) return { ...base, target: "status", op: "is", negate, value: [a.status].flat().map(String).join(", ") };
  if (only(a, ["header"]) && a.header && typeof a.header === "object") {
    const h = a.header as Record<string, unknown>;
    if (!only(h, ["name", "contains", "equals", "regex"]) || ["contains", "equals", "regex"].filter((k) => h[k] != null).length > 1) return null;
    const op: AssertOp = h.contains != null ? "contains" : h.equals != null ? "equals" : h.regex != null ? "matches" : "exists";
    return { ...base, target: "header", header: text(h.name), op, negate, value: text(h.contains ?? h.equals ?? h.regex) };
  }
  if (only(a, ["duration"]) && a.duration && typeof a.duration === "object" && only(a.duration, ["max"])) return { ...base, target: "duration", op: "atMost", negate, value: text((a.duration as { max?: unknown }).max) };
  if (only(a, ["maxDuration"]) && a.maxDuration != null) return { ...base, target: "duration", op: "atMost", negate, value: text(a.maxDuration) };
  if (only(a, ["size"]) && a.size && typeof a.size === "object" && only(a.size, ["min", "max"])) { const s = a.size as { min?: unknown; max?: unknown }; return { ...base, target: "size", op: "between", negate, min: text(s.min), max: text(s.max) }; }
  if (only(a, ["maxSize"]) && a.maxSize != null) return { ...base, target: "size", op: "between", negate, max: text(a.maxSize) };
  const where = target(a.in);
  if (!where) return null;
  if (only(a, ["notContains", "in"]) && a.notContains != null && !negate) return { ...base, ...where, op: "contains", negate: true, value: text(a.notContains) };
  if (only(a, ["jsonpath", "equals", "in"]) && a.jsonpath != null && canJsonPath(where.target)) return { ...base, ...where, source: "jsonpath", path: text(a.jsonpath), op: a.equals != null ? "equals" : "exists", negate, value: text(a.equals) };
  for (const [key, op] of [["contains", "contains"], ["equals", "equals"], ["regex", "matches"]] as const) {
    if (only(a, [key, "in"]) && a[key] != null) return { ...base, ...where, op, negate, value: text(a[key]) };
  }
  return null;
}

// ---- Extractors ----------------------------------------------------------------------------

export type ExtractFrom = "body" | "headers" | "status" | "url" | "requestHeaders" | "variable";
export type ExtractDraft = {
  name: string;
  from: ExtractFrom; variable: string;
  kind: ExtractorKind;
  /** The regex, JSONPath, header name, CSS selector or XPath. */
  expression: string;
  /** Regex: the group (default 1), or a JMeter template such as `$1$-$2$`. CSS: the attribute. */
  group: string; template: string; useTemplate: boolean;
  left: string; right: string;
  fragment: boolean;
  which: "first" | "all" | "random" | "n"; n: string;
  hasDefault: boolean; default: string;
  required: "auto" | "yes" | "no";
  /** Options the builder leaves as they are (`namespaces`, `compat`). */
  extra: Record<string, unknown>;
};

export const EXTRACT_KINDS: { value: ExtractorKind; label: string; hint: string }[] = [
  { value: "regex", label: "Regular expression", hint: "a group of a match" },
  { value: "jsonpath", label: "JSONPath", hint: "a value of a JSON text" },
  { value: "boundary", label: "Between boundaries", hint: "the text between a left and a right text" },
  { value: "header", label: "Header", hint: "a response header's value" },
  { value: "css", label: "CSS selector", hint: "an element's text or attribute in HTML" },
  { value: "xpath", label: "XPath", hint: "a node of XML or HTML" },
  { value: "whole", label: "Whole text", hint: "everything the source has" },
];
export const EXTRACT_FROM: { value: ExtractFrom; label: string }[] = [
  { value: "body", label: "Body" }, { value: "headers", label: "Response headers" }, { value: "status", label: "Status" },
  { value: "url", label: "URL" }, { value: "requestHeaders", label: "Request as sent" }, { value: "variable", label: "A variable" },
];

export const emptyExtractDraft = (name = ""): ExtractDraft => ({ name, from: "body", variable: "", kind: "regex", expression: "", group: "1", template: "$1$", useTemplate: false, left: "", right: "", fragment: false, which: "first", n: "1", hasDefault: false, default: "", required: "auto", extra: {} });

const KNOWN = ["from", "source", "regex", "jsonpath", "header", "css", "xpath", "fragment", "boundary", "group", "template", "which", "match", "required", "default"];
export function draftFromExtractor(name: string, written: unknown): ExtractDraft {
  const e = (written && typeof written === "object" ? written : {}) as Extractor & Record<string, unknown>;
  const draft = emptyExtractDraft(name);
  const from = e.from ?? (e.source === "responseHeaders" ? "headers" : "body");
  if (from && typeof from === "object") { draft.from = "variable"; draft.variable = text((from as { variable?: unknown }).variable); }
  else draft.from = (EXTRACT_FROM.find((f) => f.value === from)?.value ?? "body");
  draft.kind = e.regex != null ? "regex" : e.jsonpath != null ? "jsonpath" : e.header != null ? "header" : e.css != null ? "css" : e.xpath != null ? "xpath" : e.boundary != null ? "boundary" : "whole";
  draft.expression = text(e.regex ?? e.jsonpath ?? e.header ?? e.css ?? e.xpath);
  if (e.group != null) draft.group = text(e.group);
  else if (draft.kind === "css") draft.group = "";
  if (e.template != null) { draft.template = text(e.template); draft.useTemplate = true; }
  draft.left = text(e.boundary?.left); draft.right = text(e.boundary?.right);
  draft.fragment = e.fragment === true;
  const which = e.which ?? e.match;
  if (which === "all" || which === "random") draft.which = which;
  else if (which != null && String(which) !== "1" && /^\d+$/.test(String(which))) { draft.which = "n"; draft.n = String(which); }
  if (e.default != null) { draft.hasDefault = true; draft.default = text(e.default); }
  draft.required = e.required === true ? "yes" : e.required === false ? "no" : "auto";
  draft.extra = Object.fromEntries(Object.entries(e).filter(([key]) => !KNOWN.includes(key)));
  return draft;
}

/** A draft as the extractor the engine reads; options at their defaults are left out. */
export function extractorFromDraft(draft: ExtractDraft): Extractor {
  const out: Record<string, unknown> = {};
  if (draft.from === "variable") out.from = { variable: draft.variable.trim() };
  else if (draft.from !== "body") out.from = draft.from;
  switch (draft.kind) {
    case "regex":
      out.regex = draft.expression;
      if (draft.useTemplate) out.template = draft.template;
      else if (draft.group.trim() && draft.group.trim() !== "1") out.group = /^\d+$/.test(draft.group.trim()) ? Number(draft.group.trim()) : draft.group.trim();
      break;
    case "jsonpath": out.jsonpath = draft.expression.trim(); break;
    case "header": out.header = draft.expression.trim(); break;
    case "css": out.css = draft.expression; if (draft.group.trim()) out.group = draft.group.trim(); break;
    case "xpath": out.xpath = draft.expression; if (draft.fragment) out.fragment = true; break;
    case "boundary": out.boundary = { left: draft.left, right: draft.right }; break;
    case "whole": break;
  }
  if (draft.which === "all" || draft.which === "random") out.which = draft.which;
  else if (draft.which === "n" && /^\d+$/.test(draft.n.trim()) && draft.n.trim() !== "1") out.which = Number(draft.n.trim());
  if (draft.hasDefault) out.default = draft.default;
  if (draft.required !== "auto") out.required = draft.required === "yes";
  return { ...out, ...draft.extra } as Extractor;
}

export function extractProblem(draft: ExtractDraft, taken: string[]): string | null {
  if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(draft.name)) return "The variable's name: letters, digits and _, not starting with a digit.";
  if (taken.includes(draft.name)) return `There is already an extractor ${draft.name} on this request.`;
  if (draft.from === "variable" && !draft.variable.trim()) return "Give the variable to read.";
  if (["regex", "jsonpath", "header", "css", "xpath"].includes(draft.kind) && !draft.expression.trim()) return `Give the ${draft.kind === "jsonpath" ? "JSONPath" : draft.kind === "header" ? "header's name" : draft.kind === "css" ? "CSS selector" : draft.kind === "xpath" ? "XPath" : "regular expression"}.`;
  if (draft.kind === "jsonpath" && !draft.expression.trim().startsWith("$")) return "A JSONPath starts with $.";
  if (draft.kind === "boundary" && !draft.left && !draft.right) return "Give a left or a right boundary.";
  if (draft.which === "n" && !/^[1-9]\d*$/.test(draft.n.trim())) return "The match number starts at 1.";
  return null;
}

// ---- What a pick proposes ----------------------------------------------------------------

/** A piece of a response the user picked: a selection, or a click on a header line or a value. */
export type PickedPart = { selection: ResponseSelection | { part: "headerName"; name: string }; text: string };

/** A `contains` or `equals` value as the plan writes it. */
const written = (value: string, dialect: Dialect) => (dialect === "yaml" ? templateLiteral(value) : value);

/** The JSON value a body selection is exactly, with its path. */
function jsonPick(selection: Extract<ResponseSelection, { part: "body" }>): { path: string; value: string } | null {
  if (selection.end <= selection.start) return null;
  // A string or a number (`jsonPathAt`), or `true`, `false` or `null`, which a check can test.
  const literal = jsonValues(selection.body)?.find((span) => span.kind === "literal" && span.start === selection.start && span.end === selection.end);
  const path = jsonPathAt(selection.body, selection.start, selection.end) ?? (literal ? formatJsonPath(literal.path) : null);
  if (!path) return null;
  const root = parseJson(selection.body);
  const found = root ? queryJson(path, root)[0] : undefined;
  return found ? { path, value: jsonText(found.node) } : null;
}

/** The check a pick proposes: on the status, a header (present, its whole value, or part of
 * it), a JSON value of the body by its path, or text the body contains. */
export function proposeAssertion(pick: PickedPart, dialect: Dialect): AssertDraft | null {
  const { selection } = pick;
  if (selection.part === "status") return { ...emptyAssertDraft("status"), value: String(selection.status) };
  if (selection.part === "headerName") return fixDraft({ ...emptyAssertDraft("header"), header: selection.name.toLowerCase(), op: "exists" });
  if (selection.part === "header") {
    const piece = selection.value.slice(selection.start, selection.end);
    if (!piece.trim()) return null;
    const whole = selection.start === 0 && selection.end === selection.value.length;
    return fixDraft({ ...emptyAssertDraft("header"), header: selection.name.toLowerCase(), op: whole ? "equals" : "contains", value: written(piece, dialect) });
  }
  const json = jsonPick(selection);
  if (json) return fixDraft({ ...emptyAssertDraft("body"), source: "jsonpath", path: json.path, op: "equals", value: written(json.value, dialect) });
  const raw = bodyContainsText(selection);
  if (!raw?.trim()) return null;
  return fixDraft({ ...emptyAssertDraft("body"), op: "contains", value: written(raw, dialect) });
}

/** Left and right boundaries around `text.slice(start, end)`: as short as they can be while
 * the first value between them is the selection. */
export function boundaryFor(text: string, start: number, end: number): { left: string; right: string; matches: number } | null {
  if (end <= start) return null;
  const selection = text.slice(start, end);
  const firstBetween = (left: string, right: string): { value: string; at: number } | null => {
    const s = text.indexOf(left);
    if (s < 0) return null;
    const e = text.indexOf(right, s + left.length);
    return e < 0 ? null : { value: text.slice(s + left.length, e), at: s + left.length };
  };
  const count = (left: string, right: string) => { let n = 0, at = 0; for (;;) { const s = text.indexOf(left, at); if (s < 0) break; const e = text.indexOf(right, s + left.length); if (e < 0) break; n++; at = e + right.length; if (n > 999) break; } return n; };
  for (let rightSize = 1; rightSize <= Math.min(8, text.length - end) || (end === text.length && rightSize === 1); rightSize++) {
    const right = text.slice(end, end + rightSize);
    if (right && selection.includes(right)) continue;
    for (let leftSize = 1; leftSize <= Math.min(80, start); leftSize++) {
      const left = text.slice(start - leftSize, start);
      const first = firstBetween(left, right);
      if (first && first.at === start && first.value === selection) return { left, right, matches: count(left, right) };
    }
    if (end === text.length) break;
  }
  return null;
}

/** The extractor a pick proposes, named after what stands before the value:
 * a JSON value by its JSONPath; a whole header value by the header's name, part of one by a
 * regular expression on the headers; text of an HTML or other body by a regular expression
 * that captures exactly the selection (`buildRegex`). */
export function proposeExtractor(pick: PickedPart, taken: string[] = []): ExtractDraft | null {
  const { selection } = pick;
  const named = (draft: ExtractDraft) => ({ ...draft, name: uniqueName(draft.name || "value", taken) });
  if (selection.part === "status") return named({ ...emptyExtractDraft("status"), from: "status", kind: "whole" });
  if (selection.part === "headerName") return named({ ...emptyExtractDraft(variableName(selection.name) || "header"), kind: "header", expression: selection.name.toLowerCase() });
  if (selection.part === "header") {
    if (selection.start === 0 && selection.end === selection.value.length) return named({ ...emptyExtractDraft(variableName(selection.name) || "header"), kind: "header", expression: selection.name.toLowerCase() });
    const regex = regexExtractor(selection);
    if (!regex) return null;
    return named({ ...emptyExtractDraft(regex.name), from: "headers", kind: "regex", expression: regex.value.regex as string });
  }
  if (selection.end <= selection.start) return null;
  const json = jsonPick(selection);
  if (json) {
    const last = /(?:\.|\[')([^.[\]']+)'?\]?$/.exec(json.path)?.[1];
    return named({ ...emptyExtractDraft((last && variableName(last)) || suggestName(selection.body, selection.start)), kind: "jsonpath", expression: json.path });
  }
  const regex = regexExtractor(selection);
  if (!regex) return null;
  return named({ ...emptyExtractDraft(regex.name), kind: "regex", expression: regex.value.regex as string });
}

/** The expression of `kind` for the same pick, when the user switches kinds after picking. */
export function expressionFor(kind: ExtractorKind, pick: PickedPart): Partial<ExtractDraft> | null {
  const { selection } = pick;
  if (selection.part === "status" || selection.part === "headerName") return null;
  if (kind === "header" && selection.part === "header") return { from: "body", expression: selection.name.toLowerCase() };
  if (kind === "regex") { const regex = regexExtractor(selection); return regex ? { from: regex.value.from === "headers" ? "headers" : "body", expression: regex.value.regex as string } : null; }
  if (selection.part !== "body") return null;
  if (kind === "jsonpath") { const json = jsonPick(selection); return json ? { from: "body", expression: json.path } : null; }
  if (kind === "boundary") { const b = boundaryFor(selection.body, selection.start, selection.end); return b ? { from: "body", left: b.left, right: b.right } : null; }
  return null;
}

/** The same regex `buildRegex` makes, for callers that have only a text and offsets. */
export const regexFor = (text: string, start: number, end: number) => buildRegex(text, start, end);

/** A short label for a response source. */
export const sourceLabel = (response: PreviewResponse) => `${response.label}: ${response.status}${response.statusText ? ` ${response.statusText}` : ""}`;
export const inputLabel = describeInput;
