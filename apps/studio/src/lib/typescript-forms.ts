/** Forms for TypeScript steps. A request, pause, transaction or parallel written as plain data
 *  is shown to the form inspector as the same step in plan form; a form edit is written back
 *  into the source, changing only the options that changed. Code is never evaluated. */
import ts from "typescript";
import { plain, type Json } from "./form-value.ts";
import type { OutlineNode } from "./backend.ts";
import { HTTP_METHODS, headerSet, spanOf, typescriptOutline } from "./typescript-plan.ts";

/** A step as the form inspector reads it. */
export type FormModel = {
  kind: "request" | "think" | "transaction" | "parallel" | "headerProfile" | "flow" | "test" | "profile";
  /** A plan with the step as the only step of one flow (or with the test, profile or header
   *  set), as plain data, and the item's path in it. */
  data: Json; path: string[];
  /** What the form leaves to the code, in words for the user. */
  notes: string[];
  /** The profiles the file defines, as a plan (`{ profiles: { id: { default? } } }`), for the
   *  forms that choose one; absent when it defines none. */
  plan?: Json;
};
type Value = string | number | boolean | null | Value[] | { [key: string]: Value };
type Fields = Record<string, Value>;
/** Thrown for a value that is code; the option is then left to the code view. */
class Code extends Error {}

const STALE = "The file changed since this form opened. Reload before editing.";
const PATH = ["flows", "flow", "steps", "0"];
const source = (text: string) => ts.createSourceFile("flow.ts", text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
const keyOf = (name: ts.PropertyName): string | null => ts.isIdentifier(name) || ts.isStringLiteralLike(name) || ts.isNumericLiteral(name) ? name.text : null;

function callOf(node: ts.Node): ts.CallExpression | undefined {
  if (ts.isCallExpression(node)) return node;
  if (ts.isAwaitExpression(node) || ts.isParenthesizedExpression(node) || ts.isExpressionStatement(node)) return callOf(node.expression);
  if (ts.isVariableStatement(node) && node.declarationList.declarations.length === 1) { const init = node.declarationList.declarations[0].initializer; return init ? callOf(init) : undefined; }
  if (ts.isReturnStatement(node) && node.expression) return callOf(node.expression);
}
function stepCall(root: ts.SourceFile, node: OutlineNode): { call: ts.CallExpression; method: string } | null {
  const { start, end } = spanOf(node);
  let found: ts.Node | undefined;
  const visit = (n: ts.Node) => { if (!found && n.getStart(root) === start && n.end === end) found = n; if (!found) ts.forEachChild(n, visit); };
  visit(root);
  const call = found && callOf(found);
  return call && ts.isPropertyAccessExpression(call.expression) && call.expression.expression.getText(root) === "vu" ? { call, method: call.expression.name.text } : null;
}

/** Text between `${` and its `}` in a form value, with the braces of the code inside counted. */
function templateParts(text: string): { literal: string; code?: string }[] | null {
  const parts: { literal: string; code?: string }[] = [];
  let literal = "", i = 0;
  while (i < text.length) {
    if (text.startsWith("${", i)) {
      let depth = 1, j = i + 2;
      while (j < text.length && depth) { if (text[j] === "{") depth++; else if (text[j] === "}") depth--; j++; }
      if (depth) return null;
      parts.push({ literal, code: text.slice(i + 2, j - 1) }); literal = ""; i = j;
    } else literal += text[i++];
  }
  parts.push({ literal });
  return parts;
}

/** Reads data; `codes` remembers which form values stand for an expression that is not a string. */
function toValue(root: ts.SourceFile, node: ts.Expression, codes: Map<string, string>): Value {
  if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) { if (node.text.includes("${")) throw new Code(); return node.text; }
  if (ts.isTemplateExpression(node)) {
    let text = node.head.text;
    for (const span of node.templateSpans) text += "${" + span.expression.getText(root) + "}" + span.literal.text;
    if ([node.head.text, ...node.templateSpans.map((s) => s.literal.text)].some((t) => t.includes("${"))) throw new Code();
    return text;
  }
  if (ts.isNumericLiteral(node)) return Number(node.text);
  if (ts.isPrefixUnaryExpression(node) && node.operator === ts.SyntaxKind.MinusToken && ts.isNumericLiteral(node.operand)) return -Number(node.operand.text);
  if (node.kind === ts.SyntaxKind.TrueKeyword) return true;
  if (node.kind === ts.SyntaxKind.FalseKeyword) return false;
  if (node.kind === ts.SyntaxKind.NullKeyword) return null;
  if (ts.isArrayLiteralExpression(node)) { if (node.elements.some(ts.isSpreadElement)) throw new Code(); return node.elements.map((e) => toValue(root, e, codes)); }
  if (ts.isObjectLiteralExpression(node)) {
    const out: { [key: string]: Value } = {};
    for (const p of node.properties) {
      const key = p.name && keyOf(p.name);
      if (key == null) throw new Code();
      if (ts.isPropertyAssignment(p)) out[key] = toValue(root, p.initializer, codes);
      else if (ts.isShorthandPropertyAssignment(p)) { out[key] = "${" + key + "}"; codes.set(out[key] as string, key); }
      else throw new Code();
    }
    return out;
  }
  // Any other expression is shown as `${expression}` and written back as it was.
  const code = node.getText(root), shown = "${" + code + "}";
  if (!templateParts(shown) || templateParts(shown)!.length !== 2) throw new Code();
  codes.set(shown, code);
  return shown;
}

const identifier = (key: string) => /^[A-Za-z_$][\w$]*$/.test(key);
function expression(value: Value, indent: string, codes: Map<string, string>): string {
  if (typeof value === "string") {
    if (codes.has(value)) return codes.get(value)!;
    if (!value.includes("${")) return JSON.stringify(value);
    const parts = templateParts(value);
    if (!parts) throw new Error("A `${` in this value has no closing `}`.");
    for (const part of parts) if (part.code !== undefined && (source(`(${part.code});`) as ts.SourceFile & { parseDiagnostics?: unknown[] }).parseDiagnostics?.length) throw new Error(`\`${part.code}\` is not a TypeScript expression.`);
    // A variable of the user on its own is text already: `vu.vars.token`, not a template.
    if (parts.length === 2 && !parts[0].literal && !parts[1].literal && /^vu\.vars(\.[A-Za-z_$][\w$]*|\["[^"\\]*"\])$/.test(parts[0].code!.trim())) return parts[0].code!.trim();
    const escape = (text: string) => text.replace(/[\\`]/g, "\\$&").replace(/\n/g, "\\n").replace(/\r/g, "\\r");
    return "`" + parts.map((p) => escape(p.literal) + (p.code !== undefined ? "${" + p.code + "}" : "")).join("") + "`";
  }
  if (value === null || typeof value !== "object") return String(value);
  const inner = indent + "    ";
  if (Array.isArray(value)) {
    const items = value.map((v) => expression(v, inner, codes)), line = `[${items.join(", ")}]`;
    return !items.length ? "[]" : line.length <= 100 && !line.includes("\n") ? line : `[\n${items.map((i) => inner + i).join(",\n")},\n${indent}]`;
  }
  const items = Object.entries(value).map(([k, v]) => codes.get(v as string) === k && typeof v === "string" ? k : `${identifier(k) ? k : JSON.stringify(k)}: ${expression(v, inner, codes)}`);
  const line = `{ ${items.join(", ")} }`;
  return !items.length ? "{}" : line.length <= 100 && !line.includes("\n") ? line : `{\n${items.map((i) => inner + i).join(",\n")},\n${indent}}`;
}

type Read = { fields: Fields; codes: Map<string, string>; notes: string[]; textJson?: string; singleCheck?: boolean };
/** Whether a content type is JSON, as the recorder decides: `application/json`, `text/json` or `application/….+json`. */
const jsonType = (type: string) => /^(application\/json|text\/json|application\/[^;\s]+\+json)\s*(;|$)/i.test(type.trim());
/** The `content-type` a request sends from what is written in the file: its own headers, else the
 *  header sets it spreads that are constants of this file (the later set wins). */
function writtenContentType(root: ts.SourceFile, fields: Fields): string | undefined {
  const own = (headers: unknown) => Object.entries((headers && typeof headers === "object" ? headers : {}) as Fields).find(([name]) => name.toLowerCase() === "content-type")?.[1];
  const direct = own(fields.headers);
  if (typeof direct === "string") return direct;
  const sets = new Map<string, ts.ObjectLiteralExpression>();
  for (const statement of root.statements) {
    const declared = ts.isVariableStatement(statement) && statement.declarationList.declarations.length === 1 ? statement.declarationList.declarations[0] : undefined;
    if (declared && ts.isIdentifier(declared.name) && declared.initializer && ts.isObjectLiteralExpression(declared.initializer)) sets.set(declared.name.text, declared.initializer);
  }
  const inSet = (name: string, seen: string[]): string | undefined => {
    const object = sets.get(name);
    if (!object || seen.includes(name)) return undefined;
    let found: string | undefined;
    for (const member of object.properties) {
      if (ts.isSpreadAssignment(member) && ts.isIdentifier(member.expression)) found = inSet(member.expression.text, [...seen, name]) ?? found;
      else if (ts.isPropertyAssignment(member) && member.name && keyOf(member.name)?.toLowerCase() === "content-type" && ts.isStringLiteralLike(member.initializer)) found = member.initializer.text;
    }
    return found;
  };
  let found: string | undefined;
  for (const name of Array.isArray(fields.useHeaders) ? fields.useHeaders : []) found = inSet(String(name), []) ?? found;
  return found;
}
/** The JSON of a text body that is the same JSON as a form shows it: one object or array, written without
 *  spaces or with indentation, each key once and numbers that print back as written. Else undefined. */
export function jsonOfText(text: string): Value | undefined {
  if (!/^\s*[{[]/.test(text)) return undefined;
  try {
    const parsed = JSON.parse(text) as Value;
    const compact = text.replace(/"(?:[^"\\]|\\.)*"|\s+/g, (m) => m[0] === '"' ? m : "");
    return JSON.stringify(parsed) === compact ? parsed : undefined;
  } catch { return undefined; }
}
/** A JSON value as the text of a body: written as the text it replaces was (indented or not). */
export function jsonText(value: Value, like: string): string {
  return /^\s*[{[]\s*\n/.test(like) ? JSON.stringify(value, null, /\n( +)\S/.exec(like)?.[1].length ?? 2) + (like.endsWith("\n") ? "\n" : "") : JSON.stringify(value);
}
/** The options object of a request as plan fields. */
function requestFields(root: ts.SourceFile, call: ts.CallExpression, method: string): Read | null {
  const at = method === "request" ? 1 : 0, target = call.arguments[at], options = call.arguments[at + 1];
  if (!target || (options && !ts.isObjectLiteralExpression(options))) return null;
  const codes = new Map<string, string>(), notes: string[] = [], fields: Fields = {};
  try {
    const verb = method === "request" ? toValue(root, call.arguments[0], codes) : method.toUpperCase();
    if (typeof verb !== "string" || codes.has(verb)) return null;
    if (verb.toUpperCase() !== "GET") fields.method = verb.toUpperCase();
    const url = toValue(root, target, codes);
    if (typeof url !== "string") return null;
    fields[/^[a-z][a-z0-9+.-]*:\/\//i.test(url) || url.startsWith("${") ? "url" : "path"] = url;
  } catch { return null; }
  let singleCheck = false;
  for (const p of options?.properties ?? []) {
    const key = p.name && keyOf(p.name);
    if (ts.isSpreadAssignment(p)) { notes.push(`Options from \`${p.expression.getText(root)}\` are in the code.`); continue; }
    if (key == null || !ts.isPropertyAssignment(p)) { notes.push(key === "after" ? "The code that runs after the response is edited as code." : `\`${key ?? p.getText(root).slice(0, 30)}\` is edited as code.`); continue; }
    try {
      if (key === "headers" && ts.isObjectLiteralExpression(p.initializer)) {
        // Shared header sets are spread first: `{ ...common, accept: "x" }`.
        const sets: string[] = [];
        const rest: { [key: string]: Value } = {};
        let ownSeen = false;
        for (const h of p.initializer.properties) {
          if (ts.isSpreadAssignment(h) && ts.isIdentifier(h.expression) && !ownSeen) { sets.push(h.expression.text); continue; }
          const name = h.name && keyOf(h.name);
          if (name == null || !ts.isPropertyAssignment(h)) throw new Code();
          ownSeen = true; rest[name] = toValue(root, h.initializer, codes);
        }
        if (sets.length) fields.useHeaders = sets;
        if (Object.keys(rest).length || !sets.length) fields.headers = rest;
        continue;
      }
      const value = toValue(root, p.initializer, codes);
      if (key === "check") { fields.assert = Array.isArray(value) ? value : [value]; singleCheck = !Array.isArray(value); }
      else if (key === "json") fields.body = { json: value };
      else fields[key] = value;
    } catch (error) { if (!(error instanceof Code)) throw error; notes.push(`\`${key}\` is computed and edited as code.`); }
  }
  // A text body of a request that sends a JSON content type, and is JSON, is shown as JSON; it is written back as text.
  let textJson: string | undefined;
  if (typeof fields.body === "string" && jsonType(writtenContentType(root, fields) ?? "")) {
    const parsed = jsonOfText(fields.body);
    if (parsed !== undefined) { textJson = fields.body; fields.body = { json: parsed }; }
  }
  return { fields, codes, notes, textJson, singleCheck };
}

function read(text: string, node: OutlineNode): { kind: FormModel["kind"]; call: ts.CallExpression; method: string; root: ts.SourceFile } & Read | null {
  if (node.path[0] !== "@ts") return null;
  const root = source(text), step = stepCall(root, node);
  if (!step) return null;
  const { call, method } = step, codes = new Map<string, string>(), notes: string[] = [];
  const done = (kind: FormModel["kind"], fields: Fields) => ({ kind, call, method, root, fields, codes, notes });
  try {
    if (method === "request" || HTTP_METHODS.includes(method)) { const fields = requestFields(root, call, method); return fields && { kind: "request", call, method, root, ...fields }; }
    if (method === "sleep" && call.arguments.length === 1) return done("think", { think: toValue(root, call.arguments[0], codes) });
    if (method === "transaction" && call.arguments.length === 2) { const name = toValue(root, call.arguments[0], codes); return typeof name === "string" && !codes.has(name) ? done("transaction", { name }) : null; }
    if (method === "parallel") {
      const options = call.arguments[1];
      const fields = options ? toValue(root, options, codes) : {};
      if (!fields || typeof fields !== "object" || Array.isArray(fields)) return null;
      return done("parallel", fields.concurrency === undefined ? {} : { maxConcurrency: fields.concurrency });
    }
  } catch { return null; }
  return null;
}

const wrap = (kind: FormModel["kind"], fields: Fields): unknown => kind === "think" ? fields : { [kind]: kind === "request" ? fields : { ...fields, steps: [] } };

/** A shared header set: the object of `const name = { … }`, the sets it builds on (spread first)
 *  and its own headers. */
function headerSetAt(text: string, node: OutlineNode): { name: string; object: ts.ObjectLiteralExpression; root: ts.SourceFile; sets: string[]; own: { [key: string]: Value } } | null {
  if (node.kind !== "headerProfile" || node.path[0] !== "@ts") return null;
  const root = source(text), { start, end } = spanOf(node);
  const statement = root.statements.find((s) => s.getStart(root) === start && s.end === end), name = statement && headerSet(statement);
  if (!name) return null;
  const object = (statement as ts.VariableStatement).declarationList.declarations[0].initializer as ts.ObjectLiteralExpression;
  const sets = object.properties.filter(ts.isSpreadAssignment).map((p) => p.expression.getText(root));
  const own = Object.fromEntries(object.properties.filter(ts.isPropertyAssignment).map((p) => [keyOf(p.name) ?? "", (p.initializer as ts.StringLiteralLike).text]));
  return { name, root, object, sets, own };
}
/** Headers as the recorder writes them: the sets spread first, then the names, always quoted. */
function headersText(sets: string[], own: { [key: string]: Value }, indent: string, codes: Map<string, string>): string {
  for (const set of sets) if (!identifier(String(set))) throw new Error(`\`${set}\` is not a name of a header set in this file.`);
  const items = [...sets.map((set) => `...${set}`), ...Object.entries(own ?? {}).map(([k, v]) => `${JSON.stringify(k)}: ${expression(v, indent + "    ", codes)}`)];
  const line = `{ ${items.join(", ")} }`;
  return !items.length ? "{}" : line.length <= 100 && !line.includes("\n") ? line : `{\n${items.map((i) => indent + "    " + i).join(",\n")},\n${indent}}`;
}

/** A flow, test or profile written as data: the object of `flow({ … }, body)`, or of a test or
 *  profile of `defineProject({ tests: { id: { … } } })`. */
type Named = { kind: "flow" | "test" | "profile"; id: string; collection: string; object: ts.ObjectLiteralExpression; root: ts.SourceFile };
function namedAt(text: string, node: OutlineNode): Named | null {
  if (node.path[0] !== "@ts" || !["flow", "test", "profile"].includes(node.kind)) return null;
  const root = source(text), { start, end } = spanOf(node);
  let found: ts.Node | undefined;
  const visit = (n: ts.Node) => { if (!found && n.getStart(root) === start && n.end === end) found = n; if (!found) ts.forEachChild(n, visit); };
  visit(root);
  if (!found) return null;
  const kind = node.kind as Named["kind"];
  if (kind === "flow") {
    const expression = ts.isExportAssignment(found) ? found.expression : ts.isVariableStatement(found) ? found.declarationList.declarations[0]?.initializer : undefined;
    const options = expression && ts.isCallExpression(expression) ? expression.arguments[0] : undefined;
    return options && ts.isObjectLiteralExpression(options) ? { kind, id: node.detail || "default", collection: "flows", object: options, root } : null;
  }
  const key = ts.isPropertyAssignment(found) ? keyOf(found.name) : null;
  return key != null && ts.isPropertyAssignment(found) && ts.isObjectLiteralExpression(found.initializer) ? { kind, id: key, collection: kind === "test" ? "tests" : "profiles", object: found.initializer, root } : null;
}
/** What the code of a flow keeps for itself: the form shows and writes the rest. */
const FLOW_CODE = ["state", "setup", "teardown"];
const REFERENCE = /^\$\{([A-Za-z_$][\w$]*)\}$/;
type NamedRead = { raw: Fields; shown: Fields; codes: Map<string, string>; notes: string[] };
function namedFields(named: Named): NamedRead {
  const codes = new Map<string, string>(), notes: string[] = [], raw: Fields = {}, code: string[] = [];
  for (const p of named.object.properties) {
    const key = p.name && keyOf(p.name);
    if (ts.isSpreadAssignment(p)) { notes.push(`Settings from \`${p.expression.getText(named.root)}\` are in the code.`); continue; }
    if (key == null || !(ts.isPropertyAssignment(p) || ts.isShorthandPropertyAssignment(p))) { notes.push(`\`${key ?? p.getText(named.root).slice(0, 30)}\` is edited as code.`); continue; }
    if (named.kind === "flow" && FLOW_CODE.includes(key)) { code.push(key); continue; }
    try {
      if (ts.isShorthandPropertyAssignment(p)) { raw[key] = "${" + key + "}"; codes.set(raw[key] as string, key); }
      else raw[key] = toValue(named.root, p.initializer, codes);
    } catch (error) { if (!(error instanceof Code)) throw error; notes.push(`\`${key}\` is computed and edited as code.`); }
  }
  if (code.length) notes.push(`${code.map((k) => `\`${k}\``).join(", ")} ${code.length === 1 ? "is" : "are"} code and left as it is.`);
  // A workload names its flow as the code does: `flow: login` is `login` in the form.
  const shown: Fields = { ...raw };
  if (named.kind === "test" && Array.isArray(raw.flows)) shown.flows = raw.flows.map((entry) => {
    const flow = entry && typeof entry === "object" && !Array.isArray(entry) ? entry.flow : undefined;
    const name = typeof flow === "string" ? REFERENCE.exec(flow)?.[1] : undefined;
    return name && codes.get(flow as string) === name ? { ...(entry as { [key: string]: Value }), flow: name } : entry;
  });
  return { raw, shown, codes, notes };
}
/** The form's workloads as the code writes them: a flow's name is the constant. */
function withFlowReferences(flows: Value, codes: Map<string, string>): Value {
  if (!Array.isArray(flows)) return flows;
  return flows.map((entry) => {
    const flow = entry && typeof entry === "object" && !Array.isArray(entry) ? entry.flow : undefined;
    if (typeof flow !== "string" || flow.includes("${")) return entry;
    if (!/^[A-Za-z_$][\w$]*$/.test(flow) || flow === "default") throw new Error(`\`${flow}\` cannot be written as the flow of a test. Name the flow with \`const\` in the code.`);
    codes.set("${" + flow + "}", flow);
    return { ...(entry as { [key: string]: Value }), flow: "${" + flow + "}" };
  });
}
/** The profiles a file defines, as the forms that choose one expect them in a plan. */
function profilesPlan(root: ts.SourceFile): Json | undefined {
  const profiles: Record<string, { default?: boolean }> = {};
  for (const statement of root.statements) {
    const expression = ts.isExportAssignment(statement) ? statement.expression : ts.isVariableStatement(statement) ? statement.declarationList.declarations[0]?.initializer : undefined;
    if (!expression || !ts.isCallExpression(expression) || !ts.isIdentifier(expression.expression) || expression.expression.text !== "defineProject") continue;
    const options = expression.arguments[0], list = options && ts.isObjectLiteralExpression(options) ? options.properties.find((p) => p.name && keyOf(p.name) === "profiles") : undefined;
    if (!list || !ts.isPropertyAssignment(list) || !ts.isObjectLiteralExpression(list.initializer)) continue;
    for (const p of list.initializer.properties) {
      const key = p.name && keyOf(p.name);
      if (key == null) continue;
      const mark = ts.isPropertyAssignment(p) && ts.isObjectLiteralExpression(p.initializer) ? p.initializer.properties.find((q) => q.name && keyOf(q.name) === "default") : undefined;
      profiles[key] = mark && ts.isPropertyAssignment(mark) && mark.initializer.kind === ts.SyntaxKind.TrueKeyword ? { default: true } : {};
    }
  }
  return Object.keys(profiles).length ? { profiles } : undefined;
}
/** Writes the difference between two plain values into the expression that holds the first:
 *  only the members that changed, inside objects and lists alike. */
function diffInto(ctx: Ctx, node: ts.Expression, was: Value, now: Value) {
  if (same(was, now)) return;
  const object = (v: Value): v is { [key: string]: Value } => !!v && typeof v === "object" && !Array.isArray(v);
  if (ts.isObjectLiteralExpression(node) && object(was) && object(now)) { diffMembers(ctx, node, was, now); return; }
  if (ts.isArrayLiteralExpression(node) && Array.isArray(was) && Array.isArray(now) && was.length === now.length && node.elements.length === was.length && !node.elements.some(ts.isSpreadElement)) {
    now.forEach((value, i) => diffInto(ctx, node.elements[i], was[i], value));
    return;
  }
  ctx.edits.push({ start: node.getStart(ctx.root), end: node.end, text: expression(now, lineIndent(ctx.current, node.getStart(ctx.root)), ctx.codes) });
}
/** The members of an object that differ; members the form does not know (code) are not touched. */
function diffMembers(ctx: Ctx, object: ts.ObjectLiteralExpression, was: { [key: string]: Value }, now: { [key: string]: Value }) {
  for (const key of new Set([...Object.keys(was), ...Object.keys(now)])) {
    if (same(was[key], now[key])) continue;
    const existing = object.properties.find((p) => p.name && keyOf(p.name) === key);
    if (existing && ts.isPropertyAssignment(existing) && was[key] !== undefined && now[key] !== undefined) diffInto(ctx, existing.initializer, was[key], now[key]);
    else if (existing && ts.isShorthandPropertyAssignment(existing) && now[key] !== undefined) ctx.edits.push({ start: existing.getStart(ctx.root), end: existing.end, text: `${identifier(key) ? key : JSON.stringify(key)}: ${expression(now[key], ctx.indent, ctx.codes)}` });
    else putOption(ctx, object, key, now[key]);
  }
}

/** A form model of values read from the source: a copy, as JSON would write it. */
const model = (value: unknown): Json => plain(value);

/** The step as a plan for the form inspector, or null when it is edited as code. */
export function formModel(text: string, node: OutlineNode): FormModel | null {
  const named = namedAt(text, node);
  if (named) {
    const read = namedFields(named);
    return { kind: named.kind, data: model({ [named.collection]: { [named.id]: read.shown } }), path: [named.collection, named.id], notes: read.notes, plan: profilesPlan(named.root) };
  }
  const set = headerSetAt(text, node);
  if (set) return { kind: "headerProfile", data: model({ shared: { headers: { [set.name]: set.own } } }), path: ["shared", "headers", set.name], notes: set.sets.length ? [`Builds on ${set.sets.map((s) => `\`${s}\``).join(", ")}: those headers are edited there.`] : [] };
  const step = read(text, node);
  if (!step) return null;
  return { kind: step.kind, data: model({ flows: { flow: { steps: [wrap(step.kind, step.fields)] } } }), path: [...PATH, step.kind], notes: step.notes };
}

type Edit = { start: number; end: number; text: string };
const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
const lineIndent = (text: string, at: number) => /^[ \t]*/.exec(text.slice(text.lastIndexOf("\n", at - 1) + 1))![0];

/** The order the recorder writes a request's options in; a key not named here is "the rest",
 *  after these and before `after`. */
const OPTION_ORDER = [["name"], ["id", "rec"], ["query"], ["headers"], ["body", "json", "form"], ["extract"], ["check", "assert"], [], ["after"]];
const optionRank = (key: string | null): number | undefined => { const rank = OPTION_ORDER.findIndex((keys) => key !== null && keys.includes(key)); return rank < 0 ? undefined : rank; };
type Ctx = { current: string; root: ts.SourceFile; edits: Edit[]; codes: Map<string, string>; indent: string };
/** Sets, adds or removes one property of an object in the source. */
function putOption(ctx: Ctx, options: ts.ObjectLiteralExpression, key: string, value: Value | undefined, write: (key: string, value: Value, inner: string) => string = (_k, v, inner) => expression(v, inner, ctx.codes), ordered = false) {
  const { current, root, edits, indent } = ctx;
  const existing = options.properties.find((p) => p.name && keyOf(p.name) === key);
  const multiline = options.getText(root).includes("\n"), inner = multiline && options.properties.length ? lineIndent(current, options.properties[0].getStart(root)) : indent + "    ";
  if (existing && !ts.isPropertyAssignment(existing)) throw new Error(`\`${key}\` is written as code in the source.`);
  if (existing && value !== undefined) { edits.push({ start: existing.initializer.getStart(root), end: existing.initializer.end, text: write(key, value, multiline ? inner : indent) }); return; }
  if (existing) {
    // Remove the option with its comma; the last one takes the comma before it.
    const index = options.properties.indexOf(existing), last = index === options.properties.length - 1;
    const comma = current.indexOf(",", existing.end), hasComma = comma >= 0 && comma < (last ? options.end : options.properties[index + 1].getStart(root));
    const start = last && !hasComma && index > 0 ? options.properties[index - 1].end : existing.getFullStart();
    edits.push({ start, end: hasComma ? comma + 1 : existing.end, text: "" }); return;
  }
  if (value === undefined) return;
  // A new option goes before the code (`after`), else at the end. A request's goes before the
  // first option the recorder writes after it; options it does not know keep their place.
  const rank = optionRank(key) ?? 7;
  const code = ordered ? options.properties.find((p) => (optionRank(p.name ? keyOf(p.name) : null) ?? -1) > rank)
    : options.properties.find((p) => !ts.isPropertyAssignment(p) && !ts.isShorthandPropertyAssignment(p) && !ts.isSpreadAssignment(p));
  const written = `${identifier(key) ? key : JSON.stringify(key)}: ${write(key, value, multiline ? inner : indent)}`;
  if (code && ordered) {
    // Before the comments written for that option, when it is on a line of its own.
    const lineStart = ts.getTrailingCommentRanges(current, code.getFullStart())?.at(-1)?.end ?? code.getFullStart();
    if (multiline && current.slice(lineStart, code.getStart(root)).includes("\n")) edits.push({ start: lineStart, end: lineStart, text: `\n${inner}${written},` });
    else edits.push({ start: code.getStart(root), end: code.getStart(root), text: multiline ? `${written},\n${inner}` : `${written}, ` });
    return;
  }
  if (code) { const at = code.getStart(root); edits.push({ start: at, end: at, text: multiline ? `${written},\n${inner}` : `${written}, ` }); return; }
  if (!options.properties.length) { edits.push({ start: options.getStart(root), end: options.end, text: `{ ${written} }` }); return; }
  const lastProperty = options.properties[options.properties.length - 1], at = options.properties.hasTrailingComma ? current.indexOf(",", lastProperty.end) + 1 : lastProperty.end;
  edits.push({ start: at, end: at, text: `${options.properties.hasTrailingComma ? "" : ","}${multiline ? `\n${inner}` : " "}${written}${multiline && options.properties.hasTrailingComma ? "," : ""}` });
}


/** Writes a form edit (the form model as the inspector edited it) back into the source. */
export function applyForm(current: string, expected: string, node: OutlineNode, edited: unknown): string {
  if (current !== expected) throw new Error(STALE);
  const form = plain(edited);
  const named = namedAt(current, node);
  if (named) {
    const read = namedFields(named);
    const item = (form as Record<string, Record<string, unknown>> | null)?.[named.collection]?.[named.id];
    if (!item || typeof item !== "object" || Array.isArray(item)) throw new Error(`The form produced no ${named.kind}.`);
    const next = { ...item } as Fields;
    if (named.kind === "flow" && (next.name === undefined || next.name === "")) throw new Error("A flow needs a name in TypeScript: `flow({ name: … }, …)`.");
    if (named.kind === "test" && next.flows !== undefined) next.flows = withFlowReferences(next.flows, read.codes);
    const edits: Edit[] = [], ctx: Ctx = { current, root: named.root, edits, codes: read.codes, indent: lineIndent(current, named.object.getStart(named.root)) };
    diffMembers(ctx, named.object, read.raw, next);
    if (!edits.length) return current;
    let result = current;
    for (const edit of edits.sort((a, b) => b.start - a.start)) result = result.slice(0, edit.start) + edit.text + result.slice(edit.end);
    if (typescriptOutline(result).diagnostics.length) throw new Error("The edit would produce invalid TypeScript.");
    return result;
  }
  const set = headerSetAt(current, node);
  if (set) {
    const headers = (form as { shared?: { headers?: Record<string, Value> } })?.shared?.headers?.[set.name];
    if (!headers || typeof headers !== "object" || Array.isArray(headers)) throw new Error("The form produced no headers.");
    if (same(headers, set.own)) return current;
    const result = current.slice(0, set.object.getStart(set.root)) + headersText(set.sets, Object.fromEntries(Object.entries(headers).map(([k, v]) => [k, String(v ?? "")])), "", new Map()) + current.slice(set.object.end);
    if (typescriptOutline(result).diagnostics.length) throw new Error("The edit would produce invalid TypeScript.");
    return result;
  }
  const step = read(current, node);
  if (!step) throw new Error("This step is edited as code.");
  const { kind, call, method, root, codes } = step;
  const item = (form as { flows?: { flow?: { steps?: unknown[] } } })?.flows?.flow?.steps?.[0] as Record<string, unknown> | undefined;
  const next = (kind === "think" ? item : item?.[kind]) as Fields | undefined;
  if (!next || typeof next !== "object") throw new Error("The form produced no step.");
  const before = step.fields, edits: Edit[] = [], indent = lineIndent(current, call.getStart(root));
  const ctx: Ctx = { current, root, edits, codes, indent };
  const setOption = (options: ts.ObjectLiteralExpression, key: string, value: Value | undefined, write?: (key: string, value: Value, inner: string) => string, ordered = false) => putOption(ctx, options, key, value, write, ordered);
  const replace = (target: ts.Node, value: Value) => edits.push({ start: target.getStart(root), end: target.end, text: expression(value, indent, codes) });

  if (kind === "think") { if (!same(before.think, next.think)) replace(call.arguments[0], next.think); }
  else if (kind === "transaction") {
    if (next.delay !== undefined || next.pacing !== undefined) throw new Error("A transaction has no delay or pacing in TypeScript. Add a pause step before it.");
    if (!same(before.name, next.name)) replace(call.arguments[0], String(next.name ?? ""));
  } else if (kind === "parallel") {
    const unknown = Object.keys(next).find((k) => k !== "maxConcurrency" && k !== "steps");
    if (unknown) throw new Error(`\`${unknown}\` is not available for parallel steps in TypeScript.`);
    if (!same(before.maxConcurrency, next.maxConcurrency)) {
      const options = call.arguments[1], value = next.maxConcurrency;
      if (!options) { if (value !== undefined) edits.push({ start: call.arguments[0].end, end: call.arguments[0].end, text: `, { concurrency: ${expression(value, indent, codes)} }` }); }
      else if (ts.isObjectLiteralExpression(options)) setOption(options, "concurrency", value);
    }
  } else {
    const at = method === "request" ? 1 : 0, options = call.arguments[at + 1] as ts.ObjectLiteralExpression | undefined;
    // Method and address.
    const verb = String(next.method ?? "GET").toUpperCase();
    if (verb !== String(before.method ?? "GET")) {
      if (method === "request") replace(call.arguments[0], verb);
      else if (HTTP_METHODS.includes(verb.toLowerCase())) { const name = (call.expression as ts.PropertyAccessExpression).name; edits.push({ start: name.getStart(root), end: name.end, text: verb.toLowerCase() }); }
      else throw new Error(`Write \`vu.request("${verb}", …)\` in the code for this method.`);
    }
    const address = (fields: Fields) => fields.url ?? fields.path ?? "";
    if (!same(address(before), address(next))) replace(call.arguments[at], address(next));
    // Options, each under its TypeScript name.
    // The body that was text: unchanged JSON is that text, edited JSON is text again.
    const options_ = (fields: Fields, edited = false): Fields => {
      const out: Fields = {};
      for (const [key, value] of Object.entries(fields)) {
        if (["method", "url", "path", "useHeaders", "headers"].includes(key)) continue;
        if (key === "before" || key === "after") throw new Error("Scripts are written in the code: use `after(response, sample) { … }` in the request.");
        // One check written as an object stays an object while it is the only one.
        if (key === "assert") { if (Array.isArray(value) && value.length) out.check = step.singleCheck && value.length === 1 ? value[0] : value; }
        else if (key === "body" && value && typeof value === "object" && !Array.isArray(value) && Object.keys(value).length === 1 && "json" in value) {
          if (step.textJson === undefined) out.json = value.json;
          else out.body = !edited || same(value.json, jsonOfText(step.textJson) ?? null) ? step.textJson : jsonText(value.json, step.textJson);
        }
        else out[key] = value;
      }
      if (fields.useHeaders !== undefined || fields.headers !== undefined) out.headers = { sets: fields.useHeaders ?? [], own: fields.headers ?? {} } as unknown as Value;
      return out;
    };
    const was = options_(before), now = options_(next, true), changed = [...new Set([...Object.keys(was), ...Object.keys(now)])].filter((key) => !same(was[key], now[key]));
    const text = (key: string, value: Value, inner: string): string => {
      if (key !== "headers") return expression(value, inner, codes);
      const { sets, own } = value as unknown as { sets: string[]; own: { [key: string]: Value } };
      return headersText(sets, own, inner, codes);
    };
    if (changed.length && !options) {
      const inner = indent + "    ";
      edits.push({ start: call.arguments[at].end, end: call.arguments[at].end, text: `, {\n${changed.filter((k) => now[k] !== undefined).sort((a, b) => (optionRank(a) ?? 7) - (optionRank(b) ?? 7)).map((k) => `${inner}${k}: ${text(k, now[k], inner)},`).join("\n")}\n${indent}}` });
    } else for (const key of [...changed].sort((a, b) => (optionRank(b) ?? 7) - (optionRank(a) ?? 7))) setOption(options!, key, now[key], text, true);
  }

  if (!edits.length) return current;
  let result = current;
  for (const edit of edits.sort((a, b) => b.start - a.start || +(a.start === a.end) - +(b.start === b.end))) result = result.slice(0, edit.start) + edit.text + result.slice(edit.end);
  if (typescriptOutline(result).diagnostics.length) throw new Error("The edit would produce invalid TypeScript.");
  return result;
}
