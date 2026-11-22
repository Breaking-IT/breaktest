// "Use the variable in N later requests": the requests after a request in the same flow that
// send an extracted value literally, and the edit that sends the variable instead. As the
// JMeter fork's extractor tester does (RegexExtractorGui.findReplacementTargets /
// applyReplacement), only what a later request sends is searched: its address, query, headers
// and body, not its name, id, checks, extractors or code. The edit is one change of the file,
// so one undo step takes all of it back.

import ts from "typescript";
import { HTTP_METHODS, parseSource, spanOf, typescriptOutline } from "./typescript-plan.ts";
import type { OutlineNode } from "./backend.ts";

export type LiteralTarget = { label: string; line: number; count: number };
/** Options whose literal values can be sent by an HTTP or socket sampler. */
const SENT = ["auth", "headers", "query", "body", "json", "url", "payload", "host"];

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
// ---- TypeScript --------------------------------------------------------------------------

const VERBS = [...HTTP_METHODS, "request", "wsConnect", "sseConnect", "wsSend", "udpSend"];
const isRequest = (node: ts.Node): node is ts.CallExpression => ts.isCallExpression(node) && ts.isPropertyAccessExpression(node.expression) && ts.isIdentifier(node.expression.expression) && node.expression.expression.text === "vu" && VERBS.includes(node.expression.name.text);
const keyOf = (name: ts.PropertyName) => (ts.isIdentifier(name) || ts.isStringLiteralLike(name) ? name.text : null);

type Piece = { start: number; end: number; value: string; part: boolean };
/** The literal text a request call sends: strings and the text parts of template strings. */
function sentPieces(root: ts.SourceFile, call: ts.CallExpression): Piece[] {
  const out: Piece[] = [];
  const visit = (node: ts.Node) => {
    if (ts.isPropertyAssignment(node)) {
      if (node.parent.parent === call && !SENT.includes(keyOf(node.name) ?? "")) return;
      visit(node.initializer);
      return;
    }
    if (ts.isTemplateExpression(node)) {
      visit(node.head);
      for (const span of node.templateSpans) visit(span.literal);
      return;
    }
    if (ts.isStringLiteralLike(node)) {
      out.push({ start: node.getStart(root), end: node.end, value: node.text, part: false });
      return;
    }
    if (ts.isTemplateHead(node) || ts.isTemplateMiddle(node) || ts.isTemplateTail(node)) {
      out.push({ start: node.getStart(root) + 1, end: node.end - (ts.isTemplateTail(node) ? 1 : 2), value: node.text, part: true });
      return;
    }
    if (ts.isObjectLiteralExpression(node)) {
      for (const property of node.properties) if (ts.isPropertyAssignment(property)) visit(property);
    } else if (ts.isArrayLiteralExpression(node)) {
      for (const element of node.elements) visit(element);
    } else if (ts.isParenthesizedExpression(node) || ts.isAsExpression(node) || ts.isSatisfiesExpression(node)) {
      visit(node.expression);
    } else if (ts.isBinaryExpression(node) && node.operatorToken.kind === ts.SyntaxKind.PlusToken) {
      visit(node.left);
      visit(node.right);
    } else if (ts.isConditionalExpression(node)) {
      visit(node.whenTrue);
      visit(node.whenFalse);
    }
  };
  for (const arg of call.arguments.slice(call.expression.getText(root).endsWith(".request") ? 1 : 0)) visit(arg);
  return out;
}
function tsRequests(text: string, node: OutlineNode): { root: ts.SourceFile; later: ts.CallExpression[] } {
  const root = parseSource(text, "flow.ts");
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
  const socket = !HTTP_METHODS.includes(method) && method !== "request";
  const options = call.arguments[socket ? 0 : method === "request" ? 2 : 1];
  const name = options && ts.isObjectLiteralExpression(options) ? options.properties.find((p) => p.name && keyOf(p.name) === "name") : undefined;
  if (name && ts.isPropertyAssignment(name) && ts.isStringLiteralLike(name.initializer)) return name.initializer.text;
  if (socket) return method;
  const target = call.arguments[method === "request" ? 1 : 0];
  return `${method === "request" ? (call.arguments[0] && ts.isStringLiteralLike(call.arguments[0]) ? call.arguments[0].text : "REQUEST") : method.toUpperCase()} ${target ? target.getText(root).replace(/^["'`]|["'`]$/g, "") : ""}`;
};

/** The later requests of the flow (after `node`'s call) that send `literal`, with how often. */
export function tsLiteralUses(text: string, node: OutlineNode, literal: string): LiteralTarget[] {
  if (!literal) return [];
  const { root, later } = tsRequests(text, node);
  return later.map((call) => ({ label: tsLabel(root, call), line: root.getLineAndCharacterOfPosition(call.getStart(root)).line + 1, count: sentPieces(root, call).reduce((n, p) => n + spots(p.value, literal).length, 0) })).filter((t) => t.count > 0);
}

export type TextRange = { from: number; to: number };
export type LiteralMatch = TextRange & { label: string; line: number; before: string; after: string };

export function tsLiteralMatches(text: string, node: OutlineNode, literal: string): LiteralMatch[] {
  if (!literal) return [];
  const { root, later } = tsRequests(text, node);
  const matches: LiteralMatch[] = [];
  for (const call of later) for (const piece of sentPieces(root, call)) {
    const start = piece.start + (piece.part ? 0 : 1);
    const plain = text.slice(start, piece.end - (piece.part ? 0 : 1)) === piece.value;
    for (const offset of spots(piece.value, literal)) {
      const from = plain ? start + offset : piece.start;
      matches.push({ label: tsLabel(root, call), line: root.getLineAndCharacterOfPosition(from).line + 1,
        from, to: plain ? from + literal.length : piece.end,
        before: (text.slice(Math.max(call.getStart(root), start - 240), start) + piece.value.slice(Math.max(0, offset - 240), offset)).slice(-240),
        after: (piece.value.slice(offset + literal.length, offset + literal.length + 240) + text.slice(piece.end - (piece.part ? 0 : 1), Math.min(call.end, piece.end + 240))).slice(0, 240) });
    }
  }
  return matches;
}

export const variableReference = (name: string, index?: number) => (/^[A-Za-z_$][\w$]*$/.test(name) ? `vu.vars.${name}` : `vu.vars[${JSON.stringify(name)}]`) + (index === undefined ? "" : `[${index}]`);
const inTemplate = (value: string) => JSON.stringify(value).slice(1, -1).replace(/`/g, "\\`").replace(/\$\{/g, "\\${");

/** The text with `vu.vars.<name>` sent instead of `literal` by the later requests: a string
 * that is the value becomes the variable, one that holds it a template string. */
export function tsUseVariable(text: string, expected: string, node: OutlineNode, literal: string, name: string, index?: number, only?: number): { text: string; replaced: number; selection?: TextRange } {
  if (text !== expected) throw new Error("The file changed since this form opened. Reload before editing.");
  const { root, later } = tsRequests(text, node);
  const edits: { start: number; end: number; text: string }[] = [];
  let replaced = 0;
  let ordinal = 0;
  let selection: TextRange | undefined;
  for (const call of later) for (const piece of sentPieces(root, call)) {
    const matches = spots(piece.value, literal).filter(() => ordinal++ === only || only === undefined);
    if (!matches.length) continue;
    replaced += matches.length;
    const ref = variableReference(name, index);
    let replacement = ref;
    let offset = 0;
    if (piece.part || piece.value !== literal) {
      let from = 0;
      let contents = "";
      for (const at of matches) {
        contents += inTemplate(piece.value.slice(from, at));
        if (at === matches[0]) offset = (piece.part ? 0 : 1) + contents.length + 2;
        contents += "${" + ref + "}";
        from = at + literal.length;
      }
      contents += inTemplate(piece.value.slice(from));
      replacement = piece.part ? contents : "`" + contents + "`";
    }
    selection ??= { from: piece.start + offset, to: piece.start + offset + ref.length };
    edits.push({ start: piece.start, end: piece.end, text: replacement });
  }
  let out = text;
  for (const edit of edits.sort((a, b) => b.start - a.start)) out = out.slice(0, edit.start) + edit.text + out.slice(edit.end);
  if (replaced && typescriptOutline(out).diagnostics.length) throw new Error("The edit would produce invalid TypeScript.");
  return { text: out, replaced, selection };
}

/** What the inspector needs to offer "Use the variable in N later requests": the targets, the
 * edit, and taking the edit back. */
export type LiteralAccess = {
  review?: (name: string, literal: string, index?: number) => void;
  find(literal: string): LiteralTarget[];
  replace(literal: string, name: string, index?: number): { ok: boolean; message: string };
  /** Takes the last replacement back, when the file is as the replacement left it. */
  undo(): { ok: boolean; message: string };
};

/** Literal access over a file's text: `read` gives the text now, `write` sets it (one edit). */
export function literalAccess(read: () => string, write: (text: string) => void, find: (text: string, literal: string) => LiteralTarget[], use: (text: string, literal: string, name: string, index?: number) => { text: string; replaced: number }): LiteralAccess {
  let last: { before: string; after: string } | null = null;
  return {
    find: (literal) => { try { return find(read(), literal); } catch { return []; } },
    replace: (literal, name, index) => {
      try {
        const before = read(), done = use(before, literal, name, index);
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
