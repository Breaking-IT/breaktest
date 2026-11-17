// "Use the variable in N later requests": the requests after a request in the same flow that
// send an extracted value literally, and the edit that sends the variable instead. As the
// JMeter fork's extractor tester does (RegexExtractorGui.findReplacementTargets /
// applyReplacement), only what a later request sends is searched: its address, query, headers
// and body, not its name, id, checks, extractors or code. The edit is one change of the file,
// so one undo step takes all of it back.

import ts from "typescript";
import { isMap, isScalar, isSeq, parseDocument, type Node as YamlNode } from "yaml";
import { writeYaml } from "./yaml-write.ts";
import { templateLiteral } from "./response-actions.ts";
import { spanOf, typescriptOutline } from "./typescript-plan.ts";
import type { OutlineNode } from "./backend.ts";

export type LiteralTarget = { label: string; line: number; count: number };
/** Request options that are not sent, or are code: left alone. */
const NOT_SENT = ["name", "id", "rec", "extract", "check", "assert", "after", "before", "report", "response", "timeout", "connectTimeout", "keepAlive", "version", "followRedirects", "useHeaders"];

/** Occurrences of `needle` in `text` outside `${…}` (a reference stays as it is). */
function spots(text: string, needle: string): number[] {
  if (!needle) return [];
  const blocked: [number, number][] = [];
  for (let at = text.indexOf("${"); at >= 0; at = text.indexOf("${", at + 2)) {
    const close = text.indexOf("}", at);
    if (close < 0) break;
    blocked.push([at, close + 1]);
  }
  const out: number[] = [];
  for (let at = text.indexOf(needle); at >= 0; at = text.indexOf(needle, at + needle.length)) {
    if (!blocked.some(([s, e]) => at < e && at + needle.length > s)) out.push(at);
  }
  return out;
}
const replaceSpots = (text: string, needle: string, by: string) => { let out = text; for (const at of spots(text, needle).reverse()) out = out.slice(0, at) + by + out.slice(at + needle.length); return out; };

/** Why a value is not offered for replacing; null when it can be. */
export function literalProblem(literal: string): string | null {
  if (!literal) return "The value is empty.";
  if (/[\r\n]/.test(literal)) return "The value spans lines.";
  if (literal.includes("${")) return "The value holds `${`.";
  return null;
}

// ---- YAML ----------------------------------------------------------------------------------

type YamlRequest = { node: YamlNode; start: number; label: string; line: number };
function yamlRequests(text: string, requestPath: (string | number)[]): { doc: ReturnType<typeof parseDocument>; source: YamlRequest | null; later: YamlRequest[] } {
  const doc = parseDocument(text);
  const keys = requestPath.map((part) => (typeof part === "string" && /^\d+$/.test(part) ? Number(part) : part));
  // The flow the request is in: its path up to the first `steps`.
  const stepsAt = keys.indexOf("steps");
  const container = stepsAt <= 0 ? doc.contents : doc.getIn(keys.slice(0, stepsAt), true);
  const sourceNode = doc.getIn(keys, true) as YamlNode | undefined;
  const all: YamlRequest[] = [];
  const lineOf = (offset: number) => text.slice(0, offset).split("\n").length;
  const walk = (node: unknown) => {
    if (isMap(node)) for (const pair of node.items) {
      const key = String((pair.key as { value?: unknown })?.value ?? pair.key);
      if (key === "request" && isMap(pair.value)) {
        const request = pair.value, start = request.range?.[0] ?? 0;
        const get = (k: string) => { const v = request.get(k); return v === undefined || v === null ? "" : String(v); };
        all.push({ node: request, start, label: get("name") || `${get("method") || "GET"} ${get("path") || get("url")}`, line: lineOf(start) });
      }
      walk(pair.value);
    } else if (isSeq(node)) node.items.forEach(walk);
  };
  walk(container);
  const source = all.find((r) => r.node === sourceNode) ?? null;
  const end = (sourceNode as { range?: number[] } | undefined)?.range?.[1] ?? Infinity;
  return { doc, source, later: source ? all.filter((r) => r.start >= end) : [] };
}
/** The string values a YAML request sends, each with a way to set it. */
function yamlValues(request: YamlNode): { value: string; set: (next: string) => void }[] {
  const out: { value: string; set: (next: string) => void }[] = [];
  const walk = (node: unknown, top: boolean) => {
    if (isMap(node)) for (const pair of node.items) {
      const key = String((pair.key as { value?: unknown })?.value ?? pair.key);
      if (top && NOT_SENT.includes(key)) continue;
      if (isScalar(pair.value) && typeof pair.value.value === "string") { const scalar = pair.value; out.push({ value: scalar.value as string, set: (next) => { scalar.value = next; } }); }
      else walk(pair.value, false);
    } else if (isSeq(node)) for (const item of node.items) {
      if (isScalar(item) && typeof item.value === "string") out.push({ value: item.value as string, set: (next) => { item.value = next; } });
      else walk(item, false);
    }
  };
  walk(request, true);
  return out;
}

/** The later requests of the flow that send `literal`, with how often. */
export function yamlLiteralUses(text: string, requestPath: (string | number)[], literal: string): LiteralTarget[] {
  if (literalProblem(literal)) return [];
  const needle = templateLiteral(literal);
  const { doc, later } = yamlRequests(text, requestPath);
  if (doc.errors.length) return [];
  return later.map((r) => ({ label: r.label, line: r.line, count: yamlValues(r.node).reduce((n, v) => n + spots(v.value, needle).length, 0) })).filter((t) => t.count > 0);
}

/** The text with `${name}` sent instead of `literal` by the later requests. */
export function yamlUseVariable(text: string, requestPath: (string | number)[], literal: string, name: string): { text: string; replaced: number } {
  const problem = literalProblem(literal);
  if (problem) throw new Error(problem);
  const needle = templateLiteral(literal);
  const { doc, later } = yamlRequests(text, requestPath);
  if (doc.errors.length) throw new Error("Fix the YAML syntax first.");
  let replaced = 0;
  for (const request of later) for (const v of yamlValues(request.node)) {
    const n = spots(v.value, needle).length;
    if (n) { v.set(replaceSpots(v.value, needle, `\${${name}}`)); replaced += n; }
  }
  return { text: replaced ? writeYaml(doc) : text, replaced };
}

// ---- TypeScript --------------------------------------------------------------------------

const VERBS = ["get", "post", "put", "patch", "delete", "request"];
const isRequest = (node: ts.Node): node is ts.CallExpression => ts.isCallExpression(node) && ts.isPropertyAccessExpression(node.expression) && ts.isIdentifier(node.expression.expression) && node.expression.expression.text === "vu" && VERBS.includes(node.expression.name.text);
const keyOf = (name: ts.PropertyName) => (ts.isIdentifier(name) || ts.isStringLiteralLike(name) ? name.text : null);

type Piece = { start: number; end: number; raw: string; kind: "string" | "template" | "part"; node: ts.Node };
/** The literal text a request call sends: strings and the text parts of template strings. */
function sentPieces(root: ts.SourceFile, call: ts.CallExpression): Piece[] {
  const out: Piece[] = [];
  const visit = (node: ts.Node) => {
    if (ts.isPropertyAssignment(node) && ts.isObjectLiteralExpression(node.parent) && node.parent.parent === call && NOT_SENT.includes(keyOf(node.name) ?? "")) return;
    if (ts.isArrowFunction(node) || ts.isFunctionExpression(node) || ts.isMethodDeclaration(node) || ts.isElementAccessExpression(node)) return;
    if (ts.isStringLiteral(node)) {
      if (ts.isPropertyAssignment(node.parent) && node.parent.name === node) return;
      out.push({ start: node.getStart(root) + 1, end: node.end - 1, raw: node.getText(root).slice(1, -1), kind: "string", node });
      return;
    }
    if (ts.isNoSubstitutionTemplateLiteral(node)) { out.push({ start: node.getStart(root) + 1, end: node.end - 1, raw: node.getText(root).slice(1, -1), kind: "template", node }); return; }
    if (ts.isTemplateHead(node) || ts.isTemplateMiddle(node) || ts.isTemplateTail(node)) {
      const s = node.getStart(root) + 1, e = node.end - (ts.isTemplateTail(node) ? 1 : 2);
      out.push({ start: s, end: e, raw: root.text.slice(s, e), kind: "part", node });
      return;
    }
    ts.forEachChild(node, visit);
  };
  for (const arg of call.arguments.slice(call.expression.getText(root).endsWith(".request") ? 1 : 0)) visit(arg);
  return out;
}
/** Text as it is written between the quotes or backticks it stands in. */
const plainIn = (literal: string) => !/[\\'"`]/.test(literal);

function tsRequests(text: string, node: OutlineNode): { root: ts.SourceFile; later: ts.CallExpression[] } {
  const root = ts.createSourceFile("flow.ts", text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
  const { start, end } = spanOf(node);
  let source: ts.CallExpression | undefined;
  const find = (n: ts.Node) => { if (!source && isRequest(n) && n.getStart(root) >= start && n.end <= end) source = n; if (!source) ts.forEachChild(n, find); };
  find(root);
  if (!source) return { root, later: [] };
  // The flow's body: the outermost function the request is in.
  let scope: ts.Node = source;
  for (let up: ts.Node | undefined = source.parent; up; up = up.parent) if (ts.isArrowFunction(up) || ts.isFunctionExpression(up) || ts.isFunctionDeclaration(up)) scope = up;
  const later: ts.CallExpression[] = [];
  const collect = (n: ts.Node) => { if (isRequest(n) && n.getStart(root) >= source!.end) later.push(n); ts.forEachChild(n, collect); };
  collect(scope);
  return { root, later };
}
const tsLabel = (root: ts.SourceFile, call: ts.CallExpression) => {
  const method = (call.expression as ts.PropertyAccessExpression).name.text;
  const options = call.arguments[method === "request" ? 2 : 1];
  const name = options && ts.isObjectLiteralExpression(options) ? options.properties.find((p) => p.name && keyOf(p.name) === "name") : undefined;
  if (name && ts.isPropertyAssignment(name) && ts.isStringLiteralLike(name.initializer)) return name.initializer.text;
  const target = call.arguments[method === "request" ? 1 : 0];
  return `${method === "request" ? (call.arguments[0] && ts.isStringLiteralLike(call.arguments[0]) ? call.arguments[0].text : "REQUEST") : method.toUpperCase()} ${target ? target.getText(root).replace(/^["'`]|["'`]$/g, "") : ""}`;
};

/** The later requests of the flow (after `node`'s call) that send `literal`, with how often. */
export function tsLiteralUses(text: string, node: OutlineNode, literal: string): LiteralTarget[] {
  if (literalProblem(literal) || !plainIn(literal)) return [];
  const { root, later } = tsRequests(text, node);
  return later.map((call) => ({ label: tsLabel(root, call), line: root.getLineAndCharacterOfPosition(call.getStart(root)).line + 1, count: sentPieces(root, call).reduce((n, p) => n + spots(p.raw, literal).length, 0) })).filter((t) => t.count > 0);
}

const reference = (name: string) => (/^[A-Za-z_$][\w$]*$/.test(name) ? `vu.vars.${name}` : `vu.vars[${JSON.stringify(name)}]`);
const inTemplate = (raw: string) => raw.replace(/`/g, "\\`").replace(/\$\{/g, "\\${");

/** The text with `vu.vars.<name>` sent instead of `literal` by the later requests: a string
 * that is the value becomes the variable, one that holds it a template string. */
export function tsUseVariable(text: string, expected: string, node: OutlineNode, literal: string, name: string): { text: string; replaced: number } {
  if (text !== expected) throw new Error("The file changed since this form opened. Reload before editing.");
  const problem = literalProblem(literal) ?? (plainIn(literal) ? null : "The value holds quotes or backslashes; replace it in the code.");
  if (problem) throw new Error(problem);
  const { root, later } = tsRequests(text, node);
  const edits: { start: number; end: number; text: string }[] = [];
  let replaced = 0;
  for (const call of later) for (const piece of sentPieces(root, call)) {
    const n = spots(piece.raw, literal).length;
    if (!n) continue;
    replaced += n;
    const ref = reference(name);
    if (piece.kind === "part") { edits.push({ start: piece.start, end: piece.end, text: replaceSpots(piece.raw, literal, `\${${ref}}`) }); continue; }
    const whole = { start: piece.node.getStart(root), end: piece.node.end };
    if (piece.raw === literal) { edits.push({ ...whole, text: ref }); continue; }
    // A quoted string's escapes stay as written; only a backtick and `${` need one in a template.
    const raw = piece.kind === "string" ? inTemplate(piece.raw.replace(/\\(["'])/g, "$1")) : piece.raw;
    edits.push({ ...whole, text: "`" + replaceSpots(raw, literal, `\${${ref}}`) + "`" });
  }
  let out = text;
  for (const edit of edits.sort((a, b) => b.start - a.start)) out = out.slice(0, edit.start) + edit.text + out.slice(edit.end);
  if (replaced && typescriptOutline(out).diagnostics.length) throw new Error("The edit would produce invalid TypeScript.");
  return { text: out, replaced };
}

/** What the inspector needs to offer "Use the variable in N later requests": the targets, the
 * edit, and taking the edit back. */
export type LiteralAccess = {
  find(literal: string): LiteralTarget[];
  replace(literal: string, name: string): { ok: boolean; message: string };
  /** Takes the last replacement back, when the file is as the replacement left it. */
  undo(): { ok: boolean; message: string };
};

/** Literal access over a file's text: `read` gives the text now, `write` sets it (one edit). */
export function literalAccess(read: () => string, write: (text: string) => void, find: (text: string, literal: string) => LiteralTarget[], use: (text: string, literal: string, name: string) => { text: string; replaced: number }): LiteralAccess {
  let last: { before: string; after: string } | null = null;
  return {
    find: (literal) => { try { return find(read(), literal); } catch { return []; } },
    replace: (literal, name) => {
      try {
        const before = read(), done = use(before, literal, name);
        if (!done.replaced) return { ok: false, message: "No later request sends the value." };
        write(done.text);
        last = { before, after: done.text };
        return { ok: true, message: `${done.replaced} value${done.replaced === 1 ? "" : "s"} replaced with the variable.` };
      } catch (error) { return { ok: false, message: error instanceof Error ? error.message : String(error) }; }
    },
    undo: () => {
      if (!last) return { ok: false, message: "Nothing to undo." };
      if (read() !== last.after) { last = null; return { ok: false, message: "The file changed since; use Edit → Undo." }; }
      write(last.before);
      last = null;
      return { ok: true, message: "Replacement undone." };
    },
  };
}
