// Beautify in the code editor: the selected text (or, with nothing selected, what is around the
// cursor) laid out over several lines. JSON gets two-space indentation, an object or array
// literal of a flow one property per line, a string that holds JSON or XML becomes a template
// literal with the same value laid out. Unbeautify does the reverse: the same text on one line
// (a string holding JSON becomes a plain string again). Only layout changes: every token keeps
// its spelling, and a result that would read differently is not offered.

import ts from "typescript";

/** The change Beautify makes: `insert` for `from`–`to`; `what` names what was laid out. */
export type Beautified = { from: number; to: number; insert: string; what: string };
/** Why Beautify is not offered here, in a few words for the menu. */
export type NotBeautified = { reason: string };

/** Larger texts are not parsed when the menu opens. */
const MAX = 5_000_000;
/** Stand-ins for the `${…}` parts of a template literal while its text is laid out. */
const HOLE_OPEN = "", HOLE_CLOSE = "";
const HOLES = /(\d+)/g;

/** The line break and indentation before something at `depth`; nothing on one line (`compact`). */
const indent = (base: string, depth: number, compact = false) => compact ? "" : `\n${base}${"  ".repeat(depth)}`;

/** JSON laid out as `JSON.stringify(value, null, 2)` lays it out, from the raw tokens: keys keep
 * their order, strings their escapes and numbers their spelling. Every line after the first
 * starts with `base`. With `holes`, a run of template stand-ins is a value too. Null when the
 * text is not a JSON object or array. `compact`: on one line, without spaces, as
 * `JSON.stringify(value)` writes it. */
export function layoutJson(raw: string, base = "", holes = false, compact = false): string | null {
  const STRING = /"(?:[^"\\\u0000-\u001f]|\\(?:["\\/bfnrt]|u[0-9a-fA-F]{4}))*"/y;
  const NUMBER = /-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?/y;
  const LITERAL = /true|false|null/y;
  const HOLE = /(?:\d+)+/y;
  let at = 0, out = "";
  const space = () => { while (at < raw.length && (raw[at] === " " || raw[at] === "\t" || raw[at] === "\n" || raw[at] === "\r")) at++; };
  const token = (pattern: RegExp) => {
    pattern.lastIndex = at;
    const match = pattern.exec(raw);
    if (!match) return false;
    out += match[0]; at += match[0].length;
    return true;
  };
  const value = (depth: number): boolean => {
    space();
    const c = raw[at];
    if (c === "{" || c === "[") {
      const close = c === "{" ? "}" : "]";
      out += c; at++; space();
      if (raw[at] === close) { out += close; at++; return true; }
      for (;;) {
        out += indent(base, depth + 1, compact);
        space();
        if (c === "{") {
          if (!token(STRING)) return false;
          space();
          if (raw[at] !== ":") return false;
          out += compact ? ":" : ": "; at++;
        }
        if (!value(depth + 1)) return false;
        space();
        if (raw[at] === ",") { out += ","; at++; continue; }
        if (raw[at] !== close) return false;
        out += indent(base, depth, compact) + close; at++;
        return true;
      }
    }
    if (c === '"') return token(STRING);
    if (holes && c === HOLE_OPEN) return token(HOLE);
    if (c === "-" || (c >= "0" && c <= "9")) return token(NUMBER);
    return token(LITERAL);
  };
  space();
  if (raw[at] !== "{" && raw[at] !== "[") return null;
  if (!value(0)) return null;
  space();
  return at === raw.length ? out : null;
}

type XmlNode =
  | { kind: "text"; text: string }
  | { kind: "atom"; text: string }
  | { kind: "element"; open: string; close: string; start: number; end: number; children: XmlNode[] };

const VOID = new Set(["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"]);

/** XML (or HTML whose elements are closed) with one element per line: an element that holds
 * only text, or text and elements mixed, stays as it is; whitespace between elements becomes
 * the layout. Null when the text is not a balanced list of elements. `compact`: no layout, the
 * elements one after the other. */
export function layoutXml(raw: string, base = "", compact = false): string | null {
  const text = raw.trim();
  if (!text.startsWith("<")) return null;
  const html = /^(?:<!doctype\s+html|<html[\s>])/i.test(text);
  const TAG = /<!--[\s\S]*?-->|<!\[CDATA\[[\s\S]*?\]\]>|<\?[\s\S]*?\?>|<![A-Za-z][^>]*>|<\/([A-Za-z_][\w:.-]*)\s*>|<([A-Za-z_][\w:.-]*)(?:\s+[^\s=/>"']+(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s"'=<>`]+))?)*\s*(\/?)>/y;
  const root: XmlNode[] = [];
  const stack: { name: string; node: Extract<XmlNode, { kind: "element" }> }[] = [];
  const add = (node: XmlNode) => (stack.length ? stack[stack.length - 1].node.children : root).push(node);
  let at = 0;
  while (at < text.length) {
    if (text[at] !== "<") {
      const next = text.indexOf("<", at);
      const end = next < 0 ? text.length : next;
      add({ kind: "text", text: text.slice(at, end) });
      at = end;
      continue;
    }
    TAG.lastIndex = at;
    const match = TAG.exec(text);
    if (!match) return null;
    const [whole, closing, opening, selfClosing] = match;
    const start = at;
    at += whole.length;
    if (closing) {
      const top = stack.pop();
      if (!top || top.name !== closing) return null;
      top.node.close = whole;
      top.node.end = at;
    } else if (opening) {
      const node: Extract<XmlNode, { kind: "element" }> = { kind: "element", open: whole, close: "", start, end: at, children: [] };
      add(node);
      const name = opening.toLowerCase();
      if (selfClosing || (html && VOID.has(name))) continue;
      if (html && (name === "script" || name === "style")) {
        // Their content is text up to their end tag.
        const end = text.toLowerCase().indexOf(`</${name}`, at);
        if (end < 0) return null;
        if (end > at) node.children.push({ kind: "text", text: text.slice(at, end) });
        at = end;
      }
      stack.push({ name: opening, node });
    } else add({ kind: "atom", text: whole });
  }
  if (stack.length) return null;
  const blank = (node: XmlNode) => node.kind === "text" && !node.text.trim();
  const print = (node: XmlNode, depth: number): string => {
    if (node.kind !== "element") return node.text;
    const children = node.children.filter((child) => !blank(child));
    if (!children.length) return node.children.length ? text.slice(node.start, node.end) : node.open + node.close;
    if (children.some((child) => child.kind === "text")) return text.slice(node.start, node.end);
    return node.open + children.map((child) => indent(base, depth + 1, compact) + print(child, depth + 1)).join("") + indent(base, depth, compact) + node.close;
  };
  const top = root.filter((node) => !blank(node));
  if (top.some((node) => node.kind === "text") || !top.some((node) => node.kind === "element")) return null;
  const out = top.map((node) => print(node, 0)).join(indent(base, 0, compact));
  // Only whitespace between tags changed.
  const squash = (s: string) => s.replace(/>\s+</g, "><");
  return squash(out) === squash(text) ? out : null;
}

/** The parts of a parsed text in order, comments left out: what must stay the same. A comma
 * before `}` or `]` is left out too: it means nothing, and one line goes without it. */
function tokens(node: ts.Node, file: ts.SourceFile): string[] {
  const out: string[] = [];
  const visit = (n: ts.Node) => {
    const children = n.getChildren(file);
    if (!children.length) { if (n.kind !== ts.SyntaxKind.EndOfFileToken) out.push(n.getText(file)); return; }
    children.forEach(visit);
  };
  visit(node);
  return out.filter((token, i) => !(token === "," && (out[i + 1] === "}" || out[i + 1] === "]")));
}

/** Whether a comment sits between two tokens of `node`: only spaces and comments can, so a `/`
 * there is one. */
function hasComments(node: ts.Node, file: ts.SourceFile): boolean {
  const leaves: ts.Node[] = [];
  const collect = (n: ts.Node) => { const children = n.getChildren(file); if (children.length) children.forEach(collect); else leaves.push(n); };
  collect(node);
  return leaves.some((leaf, i) => i > 0 && file.text.slice(leaves[i - 1].end, leaf.getStart(file)).includes("/"));
}

/** The text parsed as one expression; null when it is not exactly one. */
function parseExpression(text: string): { file: ts.SourceFile; expression: ts.Expression } | null {
  const file = ts.createSourceFile("beautify.ts", `(${text}\n)`, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
  if ((file as unknown as { parseDiagnostics?: unknown[] }).parseDiagnostics?.length) return null;
  const [statement, ...rest] = file.statements;
  if (!statement || rest.length || !ts.isExpressionStatement(statement) || !ts.isParenthesizedExpression(statement.expression)) return null;
  return { file, expression: statement.expression.expression };
}

/** Properties (`a: 1, b: [2]`) or elements (`1, { b: 2 }`) cut from a larger literal, parsed in
 * an object or array of their own; null when they are not. */
function parseMembers(text: string): { file: ts.SourceFile; expression: ts.ObjectLiteralExpression | ts.ArrayLiteralExpression } | null {
  for (const [open, close] of [["{", "}"], ["[", "]"]]) {
    const parsed = parseExpression(`${open}\n${text}\n${close}`);
    if (parsed && isLiteral(parsed.expression) && members(parsed.expression).length) return { file: parsed.file, expression: parsed.expression };
  }
  return null;
}

const isLiteral = (node: ts.Node): node is ts.ObjectLiteralExpression | ts.ArrayLiteralExpression => ts.isObjectLiteralExpression(node) || ts.isArrayLiteralExpression(node);

/** An object or array literal with each property or element on its own line, nested literals
 * too; anything else in it (calls, template literals, functions) as it is written. `compact`:
 * all on one line, `{ a: 1, b: [1, 2] }`, without a trailing comma. */
function layoutLiteral(node: ts.Expression, file: ts.SourceFile, base: string, compact: boolean, depth = 0): string {
  if (!isLiteral(node) || !members(node).length) return node.getText(file);
  const items = layoutMembers(node, file, base, compact, depth);
  if (compact) return ts.isObjectLiteralExpression(node) ? `{ ${items.join(", ")} }` : `[${items.join(", ")}]`;
  const trailing = members(node).hasTrailingComma;
  const [open, close] = ts.isObjectLiteralExpression(node) ? ["{", "}"] : ["[", "]"];
  return open + items.map((item, i) => indent(base, depth + 1) + item + (i < items.length - 1 || trailing ? "," : "")).join("") + indent(base, depth) + close;
}

const members = (node: ts.ObjectLiteralExpression | ts.ArrayLiteralExpression): ts.NodeArray<ts.Node> => ts.isObjectLiteralExpression(node) ? node.properties : node.elements;

/** The properties or elements of a literal at `depth`, each laid out; their values one deeper. */
function layoutMembers(node: ts.ObjectLiteralExpression | ts.ArrayLiteralExpression, file: ts.SourceFile, base: string, compact: boolean, depth: number): string[] {
  const inner = (expression: ts.Expression) => layoutLiteral(expression, file, base, compact, depth + 1);
  return members(node).map((member) => {
    if (ts.isPropertyAssignment(member)) return `${member.name.getText(file)}: ${inner(member.initializer)}`;
    if (ts.isSpreadAssignment(member) || ts.isSpreadElement(member)) return `...${inner(member.expression)}`;
    if (ts.isExpression(member) && !ts.isObjectLiteralElement(member)) return inner(member);
    return member.getText(file);
  });
}

/** `node` laid out, or why not: it has comments, holes, or the result would read differently.
 * `partOf`: `node` is a stand-in around properties or elements selected from a larger literal
 * (see `parseMembers`): only those are laid out, one per line (all on one line, `compact`). */
function beautifyLiteral(node: ts.ObjectLiteralExpression | ts.ArrayLiteralExpression, file: ts.SourceFile, base: string, compact: boolean, partOf = false): string | NotBeautified {
  if (hasComments(node, file)) return { reason: "It has comments, which would move" };
  let holes = false;
  node.forEachChild(function visit(child) { if (ts.isOmittedExpression(child)) holes = true; else if (isLiteral(child) || ts.isPropertyAssignment(child) || ts.isSpreadElement(child) || ts.isSpreadAssignment(child)) child.forEachChild(visit); });
  if (holes) return { reason: "The array has empty slots" };
  let out: string;
  if (partOf) {
    // The comma after the last one stays: it separates it from what follows the selection.
    const items = layoutMembers(node, file, base, compact, -1);
    out = items.join(compact ? ", " : `,${indent(base, 0)}`) + (members(node).hasTrailingComma ? "," : "");
  } else out = layoutLiteral(node, file, base, compact);
  if (compact && out.includes("\n")) return { reason: "Part of it is written over several lines" };
  const again = partOf ? parseMembers(out) : parseExpression(out);
  const before = tokens(node, file), after = again && isLiteral(again.expression) ? tokens(again.expression, again.file) : null;
  if (!after || after.length !== before.length || after.some((t, i) => t !== before[i])) return { reason: "It cannot be laid out without changing it" };
  return out;
}

type Stringy = ts.StringLiteral | ts.NoSubstitutionTemplateLiteral | ts.TemplateExpression;
const isStringy = (node: ts.Node): node is Stringy => ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node) || ts.isTemplateExpression(node);

/** The deepest node of `file` around `from`–`to`. */
function nodeAround(file: ts.SourceFile, from: number, to: number): ts.Node {
  let node: ts.Node = file;
  for (;;) {
    const child = node.getChildren(file).find((c) => c.getStart(file) <= from && to <= c.end && (from < c.end || c.getStart(file) === c.end));
    if (!child) return node;
    node = child;
  }
}

/** The string literal whose text `from`–`to` is in; not one that only holds it in a `${…}`. */
function stringAround(start: ts.Node): Stringy | null {
  for (let node: ts.Node | undefined = start; node; node = node.parent) {
    if (isStringy(node)) return node;
    if (ts.isTemplateHead(node) || ts.isTemplateMiddle(node) || ts.isTemplateTail(node)) continue;
    if (node.parent && ts.isTemplateSpan(node.parent) && node.parent.expression === node) return null;
  }
  return null;
}

/** The value of a string literal, the `${…}` parts as stand-ins (`holes` has their source). */
function stringValue(node: Stringy, file: ts.SourceFile): { value: string; holes: string[] } | null {
  if (node.parent && ts.isTaggedTemplateExpression(node.parent)) return null;
  const parts = ts.isTemplateExpression(node) ? [node.head.text, ...node.templateSpans.map((span) => span.literal.text)] : [node.text];
  if (parts.some((part) => part === undefined || part.includes(HOLE_OPEN) || part.includes(HOLE_CLOSE))) return null;
  if (!ts.isTemplateExpression(node)) return { value: node.text, holes: [] };
  return {
    value: node.head.text + node.templateSpans.map((span, i) => `${HOLE_OPEN}${i}${HOLE_CLOSE}${span.literal.text}`).join(""),
    holes: node.templateSpans.map((span) => `\${${span.expression.getText(file)}}`),
  };
}

/** `value` as the text of a template literal, the stand-ins back as their `${…}`; `oneLine`
 * writes line breaks as `\n`. */
function templateLiteral(value: string, holes: string[], oneLine = false): string {
  let escaped = value.replace(/\\/g, "\\\\").replace(/`/g, "\\`").replace(/\$\{/g, "\\${").replace(/\r/g, "\\r");
  if (oneLine) escaped = escaped.replace(/\n/g, "\\n");
  return `\`${escaped.replace(HOLES, (_, i: string) => holes[Number(i)])}\``;
}

/** The whitespace at the start of the line `at` is on. */
function lineIndent(doc: string, at: number): string {
  let start = at;
  while (start > 0 && doc[start - 1] !== "\n") start--;
  let end = start;
  while (end < doc.length && (doc[end] === " " || doc[end] === "\t")) end++;
  return doc.slice(start, end);
}

const isSpace = (c: string) => c === " " || c === "\t" || c === "\n" || c === "\r";

/** What Beautify does with `from`–`to` of `doc`, or why it does nothing. `code`: the document
 * is TypeScript or JavaScript, where strings and object literals are found by parsing it.
 * Nothing selected: in code, the string or object literal at the cursor; elsewhere the whole
 * document. */
export function beautify(doc: string, from: number, to: number, code: boolean): Beautified | NotBeautified {
  return reformat(doc, from, to, code, false);
}

/** What Unbeautify does: as Beautify, but the result is on one line. A string comes back as a
 * plain string, or a template literal on one line when it has `${…}` parts. */
export function unbeautify(doc: string, from: number, to: number, code: boolean): Beautified | NotBeautified {
  return reformat(doc, from, to, code, true);
}

function reformat(doc: string, from: number, to: number, code: boolean, compact: boolean): Beautified | NotBeautified {
  let start = from, end = to;
  if (start === end && !code) { start = 0; end = doc.length; }
  while (start < end && isSpace(doc[start])) start++;
  while (end > start && isSpace(doc[end - 1])) end--;
  if (doc.length > MAX) return { reason: "The file is too large" };
  const done = (at: number, until: number, insert: string, what: string): Beautified | NotBeautified =>
    insert === doc.slice(at, until) ? { reason: compact ? "Already on one line" : "Already laid out" } : { from: at, to: until, insert, what };
  const selected = doc.slice(start, end);
  const base = lineIndent(doc, start);

  if (code) {
    const file = ts.createSourceFile("document.ts", doc, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
    const around = nodeAround(file, start, end);
    const string = stringAround(around);
    let why: NotBeautified | null = null;
    if (string) {
      const at = string.getStart(file), until = string.end;
      let first = at + 1, last = until - 1;
      while (first < last && isSpace(doc[first])) first++;
      while (last > first && isSpace(doc[last - 1])) last--;
      if (start !== end && !(start <= first && end >= last)) return { reason: "Select the whole string" };
      const content = stringValue(string, file);
      const stringBase = lineIndent(doc, at);
      const json = content && layoutJson(content.value, stringBase, true, compact);
      const laid = content && (json ?? layoutXml(content.value, stringBase, compact));
      if (content && laid !== null) {
        const literal = compact && !content.holes.length ? JSON.stringify(laid) : templateLiteral(laid, content.holes, compact);
        return done(at, until, literal, json !== null ? "JSON string" : "XML string");
      }
      why = { reason: !content ? "Tagged templates are left as they are" : start === end ? "The string holds no JSON or XML" : "The selection is not JSON or XML" };
      // With nothing selected, the object or array the string is in is next.
      if (start !== end) return why;
    }
    if (start === end) {
      // The innermost object or array around the cursor; on the name of a property, its value.
      // Not out of a function or block the cursor is in.
      for (let node: ts.Node | undefined = around; node; node = node.parent) {
        if (ts.isBlock(node) || ts.isFunctionLike(node) || ts.isClassLike(node)) break;
        const target = ts.isPropertyAssignment(node) ? node.initializer : node;
        if (!isLiteral(target) || !members(target).length) continue;
        const at = target.getStart(file);
        const laid = beautifyLiteral(target, file, lineIndent(doc, at), compact);
        return typeof laid === "string" ? done(at, target.end, laid, ts.isObjectLiteralExpression(target) ? "object" : "array") : laid;
      }
      return why ?? { reason: "Select JSON, or put the cursor in an object, array or string" };
    }
  }

  if (start === end) return { reason: "The file is empty" };
  const json = layoutJson(selected, base, false, compact);
  if (json !== null) return done(start, end, json, "JSON");
  if (code) {
    const parsed = parseExpression(selected);
    if (parsed && isLiteral(parsed.expression)) {
      const laid = beautifyLiteral(parsed.expression, parsed.file, base, compact);
      return typeof laid === "string" ? done(start, end, laid, ts.isObjectLiteralExpression(parsed.expression) ? "object" : "array") : laid;
    }
    const part = parseMembers(selected);
    if (part) {
      const laid = beautifyLiteral(part.expression, part.file, base, compact, true);
      const count = members(part.expression).length;
      const what = ts.isObjectLiteralExpression(part.expression) ? (count > 1 ? "properties" : "property") : (count > 1 ? "elements" : "element");
      return typeof laid === "string" ? done(start, end, laid, what) : laid;
    }
    return { reason: "Select JSON, an object or array, properties or a string" };
  }
  const xml = layoutXml(selected, base, compact);
  if (xml !== null) return done(start, end, xml, /^\s*<(?:!doctype\s+html|html[\s>])/i.test(selected) ? "HTML" : "XML");
  return { reason: from === to ? "The file is not JSON or XML" : "The selection is not JSON or XML" };
}
