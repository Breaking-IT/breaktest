/** Forms for TypeScript steps. A request, pause, transaction or parallel written as plain data
 *  is shown to the form inspector as its options; a form edit is written back into the source,
 *  changing only the options that changed. Code is never evaluated. */
import ts from "typescript";
import { getIn, isObject, plain, setIn, type Json } from "./form-value.ts";
import type { OutlineNode } from "./backend.ts";
import { HTTP_METHODS, RESERVED, camelCase, headerSet, nativeCall, spanOf, typescriptOutline } from "./typescript-plan.ts";
import { PROFILE_SECTIONS, withShared } from "./profile-edit.ts";

/** A step as the form inspector reads it. */
export type FormModel = {
  kind: "request" | "think" | "transaction" | "parallel" | "headerProfile" | "flow" | "test" | "profile" | "sharedProfile";
  /** The item as plain data, and its path in it: a step as `{ [kind]: value }` (the options of
   *  a request, the pause, `{ name }` of a transaction, `{ maxConcurrency? }` of a parallel), a
   *  test, profile or header set in a plan. */
  data: Json; path: string[];
  /** What the form leaves to the code, in words for the user. */
  notes: string[];
  /** The profiles the config defines, as a plan (`{ profiles: { id: { default?, … } } }`), for
   *  the forms that choose one; absent when it defines none. */
  plan?: Json;
  textJson?: string;
  requestDefaults?: Fields;
  /** Settings of a flow, test or profile the form cannot read (a spread, a computed object):
   *  their source text, by key. The form shows them and leaves them to the code. */
  computed?: Record<string, string>;
  /** For a profile: the settings of the config's `sharedProfile`, which it starts from. */
  shared?: Json;
};
type Value = string | number | boolean | null | Value[] | { [key: string]: Value };
type Fields = Record<string, Value>;
/** Thrown for a value that is code; the option is then left to the code view. */
class Code extends Error {}

const STALE = "The file changed since this form opened. Reload before editing.";
const source = (text: string) => ts.createSourceFile("flow.ts", text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
const keyOf = (name: ts.PropertyName): string | null => ts.isIdentifier(name) || ts.isStringLiteralLike(name) || ts.isNumericLiteral(name) ? name.text : null;

export function stepCall(root: ts.SourceFile, node: OutlineNode): { call: ts.CallExpression; method: string } | null {
  const { start, end } = spanOf(node);
  let found: ts.Node | undefined;
  const visit = (n: ts.Node) => { if (!found && n.getStart(root) === start && n.end === end) found = n; if (!found) ts.forEachChild(n, visit); };
  visit(root);
  // Through the code around the call (`const r = (await vu.get(…)).text()`): a form edits only its arguments.
  const native = found && nativeCall(found, root);
  return native ? { call: native.call, method: native.method } : null;
}

/** A form value is the text of a template literal as the user reads it: `${expression}` is code
 *  (`${vu.vars.token}`), and `$${` is a `${` of the text itself. These are the parts: text, and
 *  the code between `${` and its `}`, with the braces of the code inside counted. */
function templateParts(text: string): { literal: string; code?: string }[] | null {
  const parts: { literal: string; code?: string }[] = [];
  let literal = "", i = 0;
  while (i < text.length) {
    if (text.startsWith("$${", i)) { literal += "${"; i += 3; continue; }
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

/** An expression shown as `${expression}` and written back as it was. */
function codeValue(root: ts.SourceFile, node: ts.Expression, codes: Map<string, string>): Value {
  const code = node.getText(root), shown = "${" + code + "}";
  if (!templateParts(shown) || templateParts(shown)!.length !== 2) throw new Code();
  codes.set(shown, code);
  return shown;
}
/** Reads data as toValue does, except that a list or object the form cannot read (a spread, a
 *  computed name) is code, as any other expression is: browser settings (browser-settings.ts)
 *  show it as set in code and edit the members around it. */
function looseValue(root: ts.SourceFile, node: ts.Expression, codes: Map<string, string>): Value {
  try { return toValue(root, node, codes, true); }
  catch (error) { if (error instanceof Code) return codeValue(root, node, codes); throw error; }
}
/** Reads data; `codes` remembers which form values stand for an expression that is not a string. */
function toValue(root: ts.SourceFile, node: ts.Expression, codes: Map<string, string>, loose = false): Value {
  const child = (n: ts.Expression) => loose ? looseValue(root, n, codes) : toValue(root, n, codes);
  if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) return literalText(node.text);
  if (ts.isTemplateExpression(node)) {
    // Text that ends in `$` right before `${…}` would read back as `$${`: that one is code.
    if ([node.head, ...node.templateSpans.slice(0, -1).map((s) => s.literal)].some((t) => t.text.endsWith("$"))) throw new Code();
    let text = literalText(node.head.text);
    for (const span of node.templateSpans) text += "${" + span.expression.getText(root) + "}" + literalText(span.literal.text);
    return text;
  }
  if (ts.isNumericLiteral(node)) return Number(node.text);
  if (ts.isPrefixUnaryExpression(node) && node.operator === ts.SyntaxKind.MinusToken && ts.isNumericLiteral(node.operand)) return -Number(node.operand.text);
  if (node.kind === ts.SyntaxKind.TrueKeyword) return true;
  if (node.kind === ts.SyntaxKind.FalseKeyword) return false;
  if (node.kind === ts.SyntaxKind.NullKeyword) return null;
  if (ts.isArrayLiteralExpression(node)) { if (node.elements.some(ts.isSpreadElement)) throw new Code(); return node.elements.map(child); }
  if (ts.isObjectLiteralExpression(node)) {
    const out: { [key: string]: Value } = {};
    for (const p of node.properties) {
      const key = p.name && keyOf(p.name);
      if (key == null) throw new Code();
      if (ts.isPropertyAssignment(p)) out[key] = child(p.initializer);
      else if (ts.isShorthandPropertyAssignment(p)) { out[key] = "${" + key + "}"; codes.set(out[key] as string, key); }
      else throw new Code();
    }
    return out;
  }
  // Any other expression is shown as `${expression}` and written back as it was.
  return codeValue(root, node, codes);
}
/** The value of a member of a flow, test or profile. Browser settings are read loosely
 *  (looseValue): a profile's `browser`, and a flow's `overrides.browser`. */
function memberValue(named: Named, key: string, node: ts.Expression, codes: Map<string, string>): Value {
  if (named.kind === "profile" && key === "browser") return looseValue(named.root, node, codes);
  if (named.kind === "flow" && key === "overrides" && ts.isObjectLiteralExpression(node)) {
    const out: { [key: string]: Value } = {};
    for (const p of node.properties) {
      const name = p.name && keyOf(p.name);
      if (name == null || !ts.isPropertyAssignment(p)) throw new Code();
      out[name] = name === "browser" ? looseValue(named.root, p.initializer, codes) : toValue(named.root, p.initializer, codes);
    }
    return out;
  }
  return toValue(named.root, node, codes);
}

/** Text of the source as a form shows it: a `${` of the text is written `$${`. */
export const literalText = (text: string) => text.replace(/\$\{/g, "$$${");
/** Turn inspector text (including variable substitutions) into a TypeScript string expression. */
export const fieldTextExpression = (text: string) => expression(text, "", new Map());
const identifier = (key: string) => /^[A-Za-z_$][\w$]*$/.test(key);
function expression(value: Value, indent: string, codes: Map<string, string>): string {
  if (typeof value === "string") {
    if (codes.has(value)) return codes.get(value)!;
    const parts = templateParts(value);
    if (!parts) throw new Error("A `${` in this value has no closing `}`. Write `$${` for the text `${`.");
    if (parts.length === 1) return JSON.stringify(parts[0].literal);
    for (const part of parts) if (part.code !== undefined && (!part.code.trim() || (source(`(${part.code});`) as ts.SourceFile & { parseDiagnostics?: unknown[] }).parseDiagnostics?.length)) throw new Error(`\`${part.code}\` is not a TypeScript expression. A variable is \`\${vu.vars.name}\`; write \`$\${\` for the text \`\${\`.`);
    // A variable of the user on its own is text already: `vu.vars.token`, not a template.
    if (parts.length === 2 && !parts[0].literal && !parts[1].literal && /^vu\.vars(\.[A-Za-z_$][\w$]*|\["[^"\\]*"\])$/.test(parts[0].code!.trim())) return parts[0].code!.trim();
    const escape = (text: string) => text.replace(/[\\`]/g, "\\$&").replace(/\$\{/g, "\\${").replace(/\n/g, "\\n").replace(/\r/g, "\\r");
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
/** Whether `name` is a shared header set: a constant of this file that is one, or a name this
 *  file imports that is one of the project's header sets. */
function isHeaderSet(root: ts.SourceFile, name: string, project: readonly string[]): boolean {
  for (const statement of root.statements) {
    if (ts.isVariableStatement(statement) && statement.declarationList.declarations.some((d) => ts.isIdentifier(d.name) && d.name.text === name)) return headerSet(statement) === name;
    if (ts.isImportDeclaration(statement)) {
      const bindings = statement.importClause?.namedBindings;
      if (bindings && ts.isNamedImports(bindings)) for (const item of bindings.elements) if (item.name.text === name) return project.includes(item.propertyName?.text ?? name);
    }
  }
  return false;
}
/** Expand referenced header objects for display without executing project code. */
export async function inheritedHeaders(text: string, file: string, names: string[], files: string[], read: (file: string) => Promise<string>) {
  const modules = new Map([[file, Promise.resolve(source(text))]]);
  async function resolve(path: string, name: string, seen: string[]): Promise<Map<string,string>> {
    const result = new Map<string,string>();
    const key = path + ":" + name;
    if (seen.includes(key)) return result;
    const parents = [...seen, key];
    if (!modules.has(path)) modules.set(path, read(path).then(source));
    const root = await modules.get(path)!;
    for (const stmt of root.statements) {
      if (ts.isImportDeclaration(stmt) && ts.isStringLiteral(stmt.moduleSpecifier) && stmt.moduleSpecifier.text.startsWith(".")) {
        const bindings = stmt.importClause?.namedBindings;
        const imported = bindings && ts.isNamedImports(bindings) && bindings.elements.find(n=>n.name.text===name);
        if (!imported) continue;
        const relative = new URL(stmt.moduleSpecifier.text, new URL(path, "https://project.invalid/")).pathname.slice(1);
        const target = [relative,relative+".ts",relative+"/index.ts",relative.replace(/\.js$/, ".ts")].find(f=>files.includes(f));
        if (target) return resolve(target, imported.propertyName?.text ?? name, parents);
      }
      if (!ts.isVariableStatement(stmt)) continue;
      for (const decl of stmt.declarationList.declarations) {
        if (!ts.isIdentifier(decl.name) || decl.name.text !== name || !decl.initializer) continue;
        const obj = ts.isAsExpression(decl.initializer) ? decl.initializer.expression : decl.initializer;
        if (!ts.isObjectLiteralExpression(obj)) continue;
        for (const item of obj.properties) {
          if (ts.isSpreadAssignment(item) && ts.isIdentifier(item.expression)) {
            for (const [k,v] of await resolve(path,item.expression.text,parents)) result.set(k,v);
          } else if (ts.isPropertyAssignment(item)) {
            const k = keyOf(item.name);
            if (k != null) result.set(k,ts.isStringLiteralLike(item.initializer) ? item.initializer.text : item.initializer.getText(root));
          }
        }
        return result;
      }
    }
    return result;
  }
  return Object.fromEntries(await Promise.all(names.map(async name => [name, Array.from(await resolve(file,name,[]))] as const)));
}

/** The options object of a request as plan fields. */
function requestFields(root: ts.SourceFile, call: ts.CallExpression, method: string, headerSets: readonly string[] = []): Read | null {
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
      // `headers: common`: one shared header set, as `{ ...common }` is.
      if (key === "headers" && ts.isIdentifier(p.initializer) && isHeaderSet(root, p.initializer.text, headerSets)) { fields.useHeaders = [p.initializer.text]; continue; }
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

function read(text: string, node: OutlineNode, project: FormProject = {}): { kind: FormModel["kind"]; call: ts.CallExpression; method: string; root: ts.SourceFile } & Read | null {
  if (node.path[0] !== "@ts") return null;
  const root = source(text), step = stepCall(root, node);
  if (!step) return null;
  const { call, method } = step, codes = new Map<string, string>(), notes: string[] = [];
  const done = (kind: FormModel["kind"], fields: Fields) => ({ kind, call, method, root, fields, codes, notes });
  try {
    if (method === "request" || HTTP_METHODS.includes(method)) { const fields = requestFields(root, call, method, project.headerSets); return fields && { kind: "request", call, method, root, ...fields }; }
    if (method === "sleep" && call.arguments.length === 1) return done("think", { think: toValue(root, call.arguments[0], codes) });
    if (method === "transaction" && (call.arguments.length === 2 || call.arguments.length === 3)) { const name = toValue(root, call.arguments[0], codes); return typeof name === "string" && !codes.has(name) ? done("transaction", { name }) : null; }
    if (method === "parallel") {
      const options = call.arguments[1];
      const fields = options ? toValue(root, options, codes) : {};
      if (!fields || typeof fields !== "object" || Array.isArray(fields)) return null;
      return done("parallel", fields.concurrency === undefined ? {} : { maxConcurrency: fields.concurrency });
    }
  } catch { return null; }
  return null;
}

/** A shared header set: the object of `const name = { … }`, the sets it builds on (spread first)
 *  and its own headers. */
function headerSetAt(text: string, node: OutlineNode): { name: string; object: ts.ObjectLiteralExpression; root: ts.SourceFile; sets: string[]; own: { [key: string]: Value } } | null {
  if (node.kind !== "headerProfile" || node.path[0] !== "@ts") return null;
  const root = source(text), { start, end } = spanOf(node);
  const statement = root.statements.find((s) => s.getStart(root) === start && s.end === end), name = statement && headerSet(statement);
  if (!name) return null;
  const init = (statement as ts.VariableStatement).declarationList.declarations[0].initializer!;
  const object=(ts.isAsExpression(init)?init.expression:init) as ts.ObjectLiteralExpression;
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

/** A pure reorder moves the original header properties and their leading comments. */
function headerOrderEdits(root: ts.SourceFile, object: ts.Expression, before: Fields, after: Fields): Edit[] | undefined {
  if (!ts.isObjectLiteralExpression(object)) return;
  const keys = Object.keys(after);
  if (keys.length !== Object.keys(before).length || keys.some(key => !Object.hasOwn(before, key) || !same(before[key], after[key]))) return;
  const members = object.properties.filter(p => ts.isPropertyAssignment(p) || ts.isShorthandPropertyAssignment(p));
  if (members.length !== keys.length) return;
  const byName = new Map(members.map(p => [keyOf(p.name), p]));
  if (keys.some(key => !byName.has(key))) return;
  return members.flatMap((member, i) => {
    const replacement = byName.get(keys[i])!;
    if (member === replacement) return [];
    return [{ start: member.getFullStart(), end: member.end, text: replacement.getFullText(root) }];
  });
}

/** A flow, test or profile written as data: the object of `flow({ … }, body)`, of a test or
 *  profile of `defineProject({ tests: { id: { … } } })`, or its `sharedProfile`. `path` is where
 *  the form model holds it: `["tests", id]`, `["sharedProfile"]`. */
type Named = { kind: "flow" | "test" | "profile"; shared?: boolean; path: string[]; object: ts.ObjectLiteralExpression; root: ts.SourceFile };
function namedAt(text: string, node: OutlineNode): Named | null {
  if (node.path[0] !== "@ts" || !["flow", "test", "profile", "sharedProfile"].includes(node.kind)) return null;
  const root = source(text), { start, end } = spanOf(node);
  let found: ts.Node | undefined;
  const visit = (n: ts.Node) => { if (!found && n.getStart(root) === start && n.end === end) found = n; if (!found) ts.forEachChild(n, visit); };
  visit(root);
  if (!found) return null;
  if (node.kind === "flow") {
    const expression = ts.isExportAssignment(found) ? found.expression : ts.isVariableStatement(found) ? found.declarationList.declarations[0]?.initializer : undefined;
    const options = expression && ts.isCallExpression(expression) ? expression.arguments[0] : undefined;
    return options && ts.isObjectLiteralExpression(options) ? { kind: "flow", path: ["flows", node.detail || "default"], object: options, root } : null;
  }
  const key = ts.isPropertyAssignment(found) ? keyOf(found.name) : null;
  if (key == null || !ts.isPropertyAssignment(found) || !ts.isObjectLiteralExpression(found.initializer)) return null;
  if (node.kind === "sharedProfile") return { kind: "profile", shared: true, path: ["sharedProfile"], object: found.initializer, root };
  return { kind: node.kind as "test" | "profile", path: [node.kind === "test" ? "tests" : "profiles", key], object: found.initializer, root };
}
/** What the code of a flow keeps for itself: the form shows and writes the rest. */
const FLOW_CODE = ["state", "setup", "teardown"];
const REFERENCE = /^\$\{([A-Za-z_$][\w$]*)\}$/;
type NamedRead = { raw: Fields; shown: Fields; codes: Map<string, string>; notes: string[]; computed: Record<string, string> };
function namedFields(named: Named): NamedRead {
  const codes = new Map<string, string>(), notes: string[] = [], raw: Fields = {}, code: string[] = [], computed: Record<string, string> = {};
  for (const p of named.object.properties) {
    const key = p.name && keyOf(p.name);
    if (ts.isSpreadAssignment(p)) { notes.push(`Settings from \`${p.expression.getText(named.root)}\` are in the code.`); continue; }
    if (key == null || !(ts.isPropertyAssignment(p) || ts.isShorthandPropertyAssignment(p))) { notes.push(`\`${key ?? p.getText(named.root).slice(0, 30)}\` is edited as code.`); continue; }
    if (named.kind === "flow" && FLOW_CODE.includes(key)) { code.push(key); continue; }
    try {
      if (ts.isShorthandPropertyAssignment(p)) { raw[key] = "${" + key + "}"; codes.set(raw[key] as string, key); }
      else raw[key] = memberValue(named, key, p.initializer, codes);
    } catch (error) { if (!(error instanceof Code)) throw error; notes.push(`\`${key}\` is computed and edited as code.`); computed[key] = (ts.isPropertyAssignment(p) ? p.initializer : p).getText(named.root); }
  }
  if (code.length) notes.push(`${code.map((k) => `\`${k}\``).join(", ")} ${code.length === 1 ? "is" : "are"} code and left as it is.`);
  // A workload names its flow as the code does: `flow: login` is `login` in the form.
  const shown: Fields = { ...raw };
  if (named.kind === "test" && Array.isArray(raw.flows)) shown.flows = raw.flows.map((entry) => {
    const flow = entry && typeof entry === "object" && !Array.isArray(entry) ? entry.flow : undefined;
    const name = typeof flow === "string" ? REFERENCE.exec(flow)?.[1] : undefined;
    return name && codes.get(flow as string) === name ? { ...(entry as { [key: string]: Value }), flow: name } : entry;
  });
  return { raw, shown, codes, notes, computed };
}
/** What a form needs to know of the project besides the file of the item. */
export type FormProject = {
  /** The text of the project's `breaktest.config.ts` as Studio holds it (unsaved edits too). */
  config?: string;
  /** The flows of the project (projectFlows). */
  flows?: ProjectFlow[];
  /** The names of the project's shared header sets. */
  headerSets?: string[];
};
/** A flow of the project: its file relative to the project folder ("" for the config), the name
 *  it is exported under (`default` for `export default flow(…)`) and its `name`. */
export type ProjectFlow = { file: string; exportName: string; name: string };
/** The flows of a project's outline. A multi-file outline names a flow `file#export`. */
export function projectFlows(outline: readonly OutlineNode[]): ProjectFlow[] {
  return outline.filter((n) => n.kind === "flow").map((n) => {
    const hash = n.detail.lastIndexOf("#");
    return { file: n.file ?? "", exportName: (hash >= 0 ? n.detail.slice(hash + 1) : n.detail) || "default", name: n.label };
  });
}
const definition = (root: ts.SourceFile) => {
  for (const statement of root.statements) {
    const expression = ts.isExportAssignment(statement) ? statement.expression : ts.isVariableStatement(statement) ? statement.declarationList.declarations[0]?.initializer : undefined;
    if (expression && ts.isCallExpression(expression) && ts.isIdentifier(expression.expression) && expression.expression.text === "defineProject") {
      const options = expression.arguments[0];
      if (options && ts.isObjectLiteralExpression(options)) return options;
    }
  }
};
/** The module a relative import of the config names, as a path in the project without extension. */
function moduleOf(specifier: string): string | null {
  if (!specifier.startsWith(".")) return null;
  const out: string[] = [];
  for (const part of specifier.split("/")) { if (part === "..") { if (!out.pop()) return null; } else if (part !== "." && part) out.push(part); }
  return out.join("/").replace(/\.[cm]?[jt]s$/, "");
}
const moduleOfFile = (file: string) => file.replace(/\.[cm]?[jt]s$/, "");
/** The name the config knows a flow by: a constant of the config, or what it imports it as. */
function flowIdentifier(root: ts.SourceFile, flow: ProjectFlow): string | null {
  if (!flow.file) return flow.exportName !== "default" ? flow.exportName : null;
  const module = moduleOfFile(flow.file);
  for (const statement of root.statements) {
    if (!ts.isImportDeclaration(statement) || !ts.isStringLiteral(statement.moduleSpecifier) || !statement.importClause) continue;
    const from = moduleOf(statement.moduleSpecifier.text);
    if (from !== module && !(from !== null && `${from}/index` === module)) continue;
    const clause = statement.importClause;
    if (flow.exportName === "default" && clause.name) return clause.name.text;
    const bindings = clause.namedBindings;
    if (bindings && ts.isNamedImports(bindings)) for (const item of bindings.elements) if ((item.propertyName?.text ?? item.name.text) === flow.exportName) return item.name.text;
  }
  return null;
}
/** The flows a test of the config can choose, by the name its entries write: the constant or
 *  import of the config. A flow the config does not import yet is `file#export`; choosing it
 *  adds the import (applyForm). */
export function testFlowChoices(config: string, flows: readonly ProjectFlow[]): { id: string; name: string }[] {
  const root = source(config);
  return flows.flatMap((flow) => {
    const id = flowIdentifier(root, flow) ?? (flow.file ? `${flow.file}#${flow.exportName}` : null);
    return id ? [{ id, name: flow.name }] : [];
  });
}
/** Names declared at the top of a file. */
function topNames(root: ts.SourceFile): Set<string> {
  const names = new Set<string>();
  for (const statement of root.statements) {
    if (ts.isImportDeclaration(statement) && statement.importClause) {
      const clause = statement.importClause, bindings = clause.namedBindings;
      if (clause.name) names.add(clause.name.text);
      if (bindings && ts.isNamespaceImport(bindings)) names.add(bindings.name.text);
      if (bindings && ts.isNamedImports(bindings)) for (const item of bindings.elements) names.add(item.name.text);
    } else if (ts.isVariableStatement(statement)) for (const d of statement.declarationList.declarations) { if (ts.isIdentifier(d.name)) names.add(d.name.text); }
    else if ((ts.isFunctionDeclaration(statement) || ts.isClassDeclaration(statement)) && statement.name) names.add(statement.name.text);
  }
  return names;
}
/** The edit that imports a flow of another module into the config, and the name it gets: added to
 *  an import of that module when there is one, else a new import line after the last one. */
function importFlow(ctx: Ctx, flow: ProjectFlow, taken: Set<string>): string {
  const { root } = ctx;
  const wanted = flow.exportName === "default" ? camelCase(flow.file.replace(/\/index\.[cm]?[jt]s$/, "").split("/").at(-1)!.replace(/\.[cm]?[jt]s$/, "")) : flow.exportName;
  let name = RESERVED.includes(wanted) ? `${wanted}Flow` : wanted;
  for (let n = 2; taken.has(name); n++) name = `${wanted}${n}`;
  taken.add(name);
  const imports = root.statements.filter(ts.isImportDeclaration);
  const module = moduleOfFile(flow.file);
  const named = flow.exportName === "default" ? "" : name === flow.exportName ? name : `${flow.exportName} as ${name}`;
  const existing = imports.find((s) => ts.isStringLiteral(s.moduleSpecifier) && moduleOf(s.moduleSpecifier.text) === module && s.importClause && !s.importClause.isTypeOnly && !(s.importClause.namedBindings && ts.isNamespaceImport(s.importClause.namedBindings)));
  const clause = existing?.importClause, bindings = clause?.namedBindings;
  if (clause && named && bindings && ts.isNamedImports(bindings)) {
    const last = bindings.elements.at(-1);
    if (last) ctx.edits.push({ start: last.end, end: last.end, text: `, ${named}` });
    else ctx.edits.push({ start: bindings.getStart(root), end: bindings.end, text: `{ ${named} }` });
    return name;
  }
  if (clause && named && !bindings && clause.name) { ctx.edits.push({ start: clause.name.end, end: clause.name.end, text: `, { ${named} }` }); return name; }
  if (clause && !named && !clause.name && bindings) { ctx.edits.push({ start: clause.getStart(root), end: clause.getStart(root), text: `${name}, ` }); return name; }
  const quote = imports[0] && ts.isStringLiteral(imports[0].moduleSpecifier) && imports[0].moduleSpecifier.getText(root).startsWith("'") ? "'" : '"';
  const semicolon = !imports.length || imports.at(-1)!.getText(root).endsWith(";") ? ";" : "";
  const line = `import ${named ? `{ ${named} }` : name} from ${quote}./${module.replace(/\/index$/, "")}${quote}${semicolon}`;
  if (imports.length) { const at = imports.at(-1)!.end; ctx.edits.push({ start: at, end: at, text: `\n${line}` }); }
  else ctx.edits.push({ start: 0, end: 0, text: `${line}\n` });
  return name;
}
/** The form's workloads as the code writes them: a flow is the constant or import that names it.
 *  A flow chosen as `file#export` is imported first. */
function withFlowReferences(flows: Value, codes: Map<string, string>, resolve: (flow: string) => string | null = () => null): Value {
  if (!Array.isArray(flows)) return flows;
  return flows.map((entry) => {
    let flow = entry && typeof entry === "object" && !Array.isArray(entry) ? entry.flow : undefined;
    if (typeof flow !== "string" || flow.includes("${")) return entry;
    flow = resolve(flow) ?? flow;
    if (!/^[A-Za-z_$][\w$]*$/.test(flow) || flow === "default") throw new Error(`\`${flow}\` cannot be written as the flow of a test. Name the flow with \`const\` in the code.`);
    codes.set("${" + flow + "}", flow);
    return { ...(entry as { [key: string]: Value }), flow: "${" + flow + "}" };
  });
}
/** The profiles a config defines, as the forms that choose one expect them in a plan: which is
 *  the default, and the settings written as data (shown grey where a flow can override them). */
/** The settings of a profile object the form can read, as data. */
function profileData(root: ts.SourceFile, object: ts.Expression): Fields {
  const data: Fields = {};
  if (ts.isObjectLiteralExpression(object)) for (const q of object.properties) {
    const name = q.name && keyOf(q.name);
    if (name == null || !ts.isPropertyAssignment(q)) continue;
    try { data[name] = name === "browser" ? looseValue(root, q.initializer, new Map()) : toValue(root, q.initializer, new Map()); } catch (error) { if (!(error instanceof Code)) throw error; }
  }
  return data;
}
/** The `sharedProfile` of a config as data, when it has one. */
function sharedProfileOf(root: ts.SourceFile): Fields | undefined {
  const shared = definition(root)?.properties.find((p) => p.name && keyOf(p.name) === "sharedProfile");
  return shared && ts.isPropertyAssignment(shared) ? profileData(root, shared.initializer) : undefined;
}
/** The profiles of a config as the engine runs them: each with the shared profile under it. */
function profilesPlan(root: ts.SourceFile): Json | undefined {
  const profiles: Record<string, Fields> = {}, shared = sharedProfileOf(root);
  const list = definition(root)?.properties.find((p) => p.name && keyOf(p.name) === "profiles");
  if (list && ts.isPropertyAssignment(list) && ts.isObjectLiteralExpression(list.initializer)) for (const p of list.initializer.properties) {
    const key = p.name && keyOf(p.name);
    if (key == null) continue;
    const own = ts.isPropertyAssignment(p) ? profileData(root, p.initializer) : {};
    profiles[key] = shared ? withShared(shared, own) as Fields : own;
  }
  return Object.keys(profiles).length ? { profiles } : undefined;
}
/** The CSV files the profiles of a config list, with the column names they declare. A file whose
 *  columns come from its first line has `columns` undefined (csvColumns reads them). */
export function profileCsvFiles(config: string): { file: string; columns?: string[]; delimiter?: string }[] {
  const out: { file: string; columns?: string[]; delimiter?: string }[] = [];
  const profiles = (profilesPlan(source(config)) as { profiles?: Record<string, Fields> } | undefined)?.profiles ?? {};
  for (const profile of Object.values(profiles) as Fields[]) for (const entry of Array.isArray(profile?.files) ? profile.files : []) {
    const options = entry && typeof entry === "object" && !Array.isArray(entry) ? entry : { file: entry };
    const file = typeof options.file === "string" ? options.file : "";
    // A plain path is a CSV file by its extension; `{ file }` is one whatever its extension.
    if (!file || /\.(json|xml)$/i.test(file) || (typeof entry === "string" && !/\.csv$/i.test(file))) continue;
    const declared = Array.isArray(options.variables) ? options.variables.map(String) : undefined;
    if (!declared && options.header === false) continue;
    if (!out.some((o) => o.file === file)) out.push({ file, columns: declared, delimiter: typeof options.delimiter === "string" ? options.delimiter : undefined });
  }
  return out;
}
/** The column names on the first line of a CSV text. */
export function csvColumns(text: string, delimiter = ","): string[] {
  const separator = delimiter === "\\t" ? "\t" : delimiter || ",";
  const line = text.replace(/^﻿/, "").split(/\r?\n/, 1)[0] ?? "";
  const cells: string[] = [];
  let cell = "", quoted = false;
  for (let i = 0; i < line.length; i++) {
    const c = line[i];
    if (c === '"' && quoted && line[i + 1] === '"') { cell += '"'; i++; }
    else if (c === '"') quoted = !quoted;
    else if (!quoted && line.startsWith(separator, i)) { cells.push(cell); cell = ""; i += separator.length - 1; }
    else cell += c;
  }
  cells.push(cell);
  return cells.map((c) => c.trim()).filter(Boolean);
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
  // Items added at the end (a test's new flow entry) go after the last one, in its layout.
  if (ts.isArrayLiteralExpression(node) && Array.isArray(was) && Array.isArray(now) && was.length && now.length > was.length && node.elements.length === was.length && !node.elements.some(ts.isSpreadElement)) {
    was.forEach((value, i) => diffInto(ctx, node.elements[i], value, now[i]));
    const last = node.elements[node.elements.length - 1], at = node.elements.hasTrailingComma ? ctx.current.indexOf(",", last.end) + 1 : last.end;
    const multiline = ctx.current.slice(node.getStart(ctx.root), node.end).includes("\n"), indent = lineIndent(ctx.current, last.getStart(ctx.root));
    const added = now.slice(was.length).map((value) => expression(value, indent, ctx.codes));
    const text = multiline ? added.map((item) => `\n${indent}${item}`).join(",") : added.map((item) => ` ${item}`).join(",");
    ctx.edits.push({ start: at, end: at, text: `${node.elements.hasTrailingComma ? "" : ","}${text}${node.elements.hasTrailingComma ? "," : ""}` });
    return;
  }
  ctx.edits.push({ start: node.getStart(ctx.root), end: node.end, text: expression(now, lineIndent(ctx.current, node.getStart(ctx.root)), ctx.codes) });
}
/** The members of an object that differ; members the form does not know (code) are not touched. */
function diffMembers(ctx: Ctx, object: ts.ObjectLiteralExpression, was: Fields, now: Fields, quoteNames = false) {
  // A renamed map key keeps its value and comments. Removing and inserting the
  // last property as separate edits would leave a leading comma in a one-entry map.
  const removed = Object.keys(was).filter(k=>!Object.hasOwn(now,k));
  const added = Object.keys(now).filter(k=>!Object.hasOwn(was,k));
  const renamed = removed.length===1 && added.length===1 && same(was[removed[0]],now[added[0]])
    ? object.properties.find(p=>ts.isPropertyAssignment(p) && keyOf(p.name)===removed[0]) : undefined;
  if (renamed?.name) ctx.edits.push({start:renamed.name.getStart(ctx.root),end:renamed.name.end,text:identifier(added[0]) && !quoteNames ? added[0] : JSON.stringify(added[0])});
  for (const key of new Set([...Object.keys(was), ...Object.keys(now)])) {
    if (same(was[key], now[key]) || (renamed && (key===removed[0] || key===added[0]))) continue;
    const existing = object.properties.find((p) => p.name && keyOf(p.name) === key);
    const headers = object === ctx.headerOwner && key === "headers";
    const write = (_key: string, value: Value, indent: string) =>
      headers && isObject(value) ? headersText([], value, indent, ctx.codes) : expression(value, indent, ctx.codes);
    if (headers && existing && ts.isPropertyAssignment(existing) && ts.isObjectLiteralExpression(existing.initializer) && isObject(was[key]) && isObject(now[key])) {
      const order = headerOrderEdits(ctx.root, existing.initializer, was[key], now[key]);
      if (order) ctx.edits.push(...order);
      else diffMembers(ctx, existing.initializer, was[key], now[key], true);
      continue;
    }
    if (!headers && existing && ts.isPropertyAssignment(existing) && was[key] !== undefined && now[key] !== undefined) diffInto(ctx, existing.initializer, was[key], now[key]);
    else if (existing && ts.isShorthandPropertyAssignment(existing) && now[key] !== undefined) ctx.edits.push({ start: existing.getStart(ctx.root), end: existing.end, text: `${!quoteNames && identifier(key) ? key : JSON.stringify(key)}: ${write(key, now[key], ctx.indent)}` });
    else putOption(ctx, object, key, now[key], write, false, quoteNames);
  }
}

/** A form model of values read from the source: a copy, as JSON would write it. */
const model = (value: unknown): Json => plain(value);

/** Request defaults in the flow's validation context. A load test can select a different profile. */
function requestDefaults(call: ts.CallExpression, root: ts.SourceFile, config: string | undefined): Fields {
  const profiles = getIn(profilesPlan(config === undefined ? root : source(config)), ["profiles"]);
  const entries = isObject(profiles) ? Object.entries(profiles) : [];
  let profile = entries.find(([, value]) => getIn(value, ["default"]) === true)?.[1]
    ?? (entries.length === 1 ? entries[0][1] : undefined);
  let overrides: Json | undefined;
  for (let parent = call.parent; parent; parent = parent.parent) {
    if (!ts.isCallExpression(parent) || parent.expression.getText(root) !== "flow") continue;
    const options = parent.arguments[0];
    if (options && ts.isObjectLiteralExpression(options)) {
      const { shown } = namedFields({ kind: "flow", path: ["flows", ""], object: options, root });
      if (typeof shown.profile === "string" && isObject(profiles)) profile = profiles[shown.profile] ?? profile;
      overrides = getIn(shown, ["overrides", "http"]);
    }
    break;
  }
  const defaults: Fields = {};
  for (const key of ["responseTimeout", "connectTimeout", "version", "followRedirects"]) {
    const value = getIn(overrides, [key]) ?? getIn(profile, ["http", key]);
    if (value != null) defaults[key === "responseTimeout" ? "timeout" : key] = value;
  }
  return defaults;
}

/** The item as a form model for the form inspector, or null when it is edited as code. */
export function formModel(text: string, node: OutlineNode, project: FormProject = {}): FormModel | null {
  const named = namedAt(text, node);
  if (named) {
    const read = namedFields(named);
    // The profiles are the config's, whichever file the flow is in.
    const config = project.config !== undefined ? source(project.config) : named.root;
    const shared = named.kind === "profile" && !named.shared ? sharedProfileOf(config) : undefined;
    return { kind: named.shared ? "sharedProfile" : named.kind, data: model(setIn({}, named.path, read.shown)), path: named.path, notes: read.notes, plan: profilesPlan(config), ...(Object.keys(read.computed).length ? { computed: read.computed } : {}), ...(shared ? { shared: model(shared) } : {}) };
  }
  const set = headerSetAt(text, node);
  if (set) return { kind: "headerProfile", data: model({ shared: { headers: { [set.name]: set.own } } }), path: ["shared", "headers", set.name], notes: set.sets.length ? [`Builds on ${set.sets.map((s) => `\`${s}\``).join(", ")}: those headers are edited there.`] : [] };
  const step = read(text, node, project);
  if (!step) return null;
  return { kind: step.kind, data: model(step.kind === "think" ? step.fields : { [step.kind]: step.fields }), path: [step.kind], ...(step.kind === "request" ? {textJson:step.textJson, requestDefaults: requestDefaults(step.call, step.root, project.config)} : {}), notes: step.notes };
}

type Edit = { start: number; end: number; text: string };
const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
const lineIndent = (text: string, at: number) => /^[ \t]*/.exec(text.slice(text.lastIndexOf("\n", at - 1) + 1))![0];

/** The order the recorder writes a request's options in; a key not named here is "the rest",
 *  after these and before `after`. */
const OPTION_ORDER = [["name"], ["id"], ["query"], ["headers"], ["body", "json", "form"], ["extract"], ["check", "assert"], [], ["after"]];
const optionRank = (key: string | null): number | undefined => { const rank = OPTION_ORDER.findIndex((keys) => key !== null && keys.includes(key)); return rank < 0 ? undefined : rank; };
type Ctx = { current: string; root: ts.SourceFile; edits: Edit[]; codes: Map<string, string>; indent: string; headerOwner?: ts.ObjectLiteralExpression };
/** Sets, adds or removes one property of an object in the source. */
function putOption(ctx: Ctx, options: ts.ObjectLiteralExpression, key: string, value: Value | undefined, write: (key: string, value: Value, inner: string) => string = (_k, v, inner) => expression(v, inner, ctx.codes), ordered = false, quoteName = false) {
  const { current, root, edits, indent } = ctx;
  const existing = options.properties.find((p) => p.name && keyOf(p.name) === key);
  const multiline = options.getText(root).includes("\n"), inner = multiline && options.properties.length ? lineIndent(current, options.properties[0].getStart(root)) : indent + "    ";
  if (existing && !ts.isPropertyAssignment(existing) && !(value === undefined && ts.isShorthandPropertyAssignment(existing))) throw new Error(`\`${key}\` is written as code in the source.`);
  if (existing && ts.isPropertyAssignment(existing) && value !== undefined) { edits.push({ start: existing.initializer.getStart(root), end: existing.initializer.end, text: write(key, value, multiline ? inner : indent) }); return; }
  if (existing) {
    // Remove the option with its comma; the last one takes the comma before it.
    const index = options.properties.indexOf(existing), last = index === options.properties.length - 1;
    const comma = current.indexOf(",", existing.end), hasComma = comma >= 0 && comma < (last ? options.end : options.properties[index + 1].getStart(root));
    // A comment at the end of the line before belongs to that line, and stays.
    const start = last && !hasComma && index > 0 ? options.properties[index - 1].end : ts.getTrailingCommentRanges(current, existing.getFullStart())?.at(-1)?.end ?? existing.getFullStart();
    edits.push({ start, end: hasComma ? comma + 1 : existing.end, text: "" }); return;
  }
  if (value === undefined) return;
  // A new option goes before the code (`after`), else at the end. A request's goes before the
  // first option the recorder writes after it; options it does not know keep their place.
  const rank = optionRank(key) ?? 7;
  const code = ordered ? options.properties.find((p) => (optionRank(p.name ? keyOf(p.name) : null) ?? -1) > rank)
    : options.properties.find((p) => !ts.isPropertyAssignment(p) && !ts.isShorthandPropertyAssignment(p) && !ts.isSpreadAssignment(p));
  const written = `${!quoteName && identifier(key) ? key : JSON.stringify(key)}: ${write(key, value, multiline ? inner : indent)}`;
  if (code && ordered) {
    // Before the comments written for that option, when it is on a line of its own.
    const lineStart = ts.getTrailingCommentRanges(current, code.getFullStart())?.at(-1)?.end ?? code.getFullStart();
    if (multiline && current.slice(lineStart, code.getStart(root)).includes("\n")) edits.push({ start: lineStart, end: lineStart, text: `\n${inner}${written},` });
    else edits.push({ start: code.getStart(root), end: code.getStart(root), text: multiline ? `${written},\n${inner}` : `${written}, ` });
    return;
  }
  if (code) { const at = code.getStart(root); edits.push({ start: at, end: at, text: multiline ? `${written},\n${inner}` : `${written}, ` }); return; }
  if (!options.properties.length) { edits.push({ start: options.getStart(root), end: options.end, text: `{ ${written} }` }); return; }
  const lastProperty = options.properties[options.properties.length - 1], after = options.properties.hasTrailingComma ? current.indexOf(",", lastProperty.end) + 1 : lastProperty.end;
  // A comment at the end of the last line stays on that line: the new option goes after it.
  const at = multiline && options.properties.hasTrailingComma ? ts.getTrailingCommentRanges(current, after)?.at(-1)?.end ?? after : after;
  edits.push({ start: at, end: at, text: `${options.properties.hasTrailingComma ? "" : ","}${multiline ? `\n${inner}` : " "}${written}${multiline && options.properties.hasTrailingComma ? "," : ""}` });
}


/** Write a single already-serialized expression using the form editor's object layout. */
export function editOptionExpression(root: ts.SourceFile, options: ts.ObjectLiteralExpression, key: string, code: string | undefined): string {
  const current = root.text;
  const edits: Edit[] = [];
  putOption({ current, root, edits, codes: new Map(), indent: lineIndent(current, options.getStart(root)) }, options, key, code, () => code!);
  return edits.reduce((text, edit) => text.slice(0, edit.start) + edit.text + text.slice(edit.end), current);
}

/** Writes a form edit (the form model as the inspector edited it) back into the source. A test's
 *  flow chosen as `file#export` (testFlowChoices) is imported into the file first. */
export function applyForm(current: string, expected: string, node: OutlineNode, edited: unknown, project: FormProject = {}): string {
  if (current !== expected) throw new Error(STALE);
  const form = plain(edited);
  const named = namedAt(current, node);
  if (named) {
    const read = namedFields(named);
    const item = getIn(form, named.path);
    if (!item || typeof item !== "object" || Array.isArray(item)) throw new Error(`The form produced no ${named.kind}.`);
    const next = { ...item } as Fields;
    if (named.kind === "flow" && (next.name === undefined || next.name === "")) throw new Error("A flow needs a name in TypeScript: `flow({ name: … }, …)`.");
    const edits: Edit[] = [], ctx: Ctx = { current, root: named.root, edits, codes: read.codes, indent: lineIndent(current, named.object.getStart(named.root)) };
    if (named.kind === "profile") ctx.headerOwner = named.object;
    if (named.kind === "flow") {
      const overrides = named.object.properties.find(p => p.name && keyOf(p.name) === "overrides");
      if (overrides && next.overrides !== undefined && read.raw.overrides === undefined) {
        throw new Error("This flow computes its overrides. Edit them in the code view.");
      }
      if (overrides && ts.isPropertyAssignment(overrides) && ts.isObjectLiteralExpression(overrides.initializer)) ctx.headerOwner = overrides.initializer;
    }
    if (named.kind === "test" && next.thresholds !== undefined && read.raw.thresholds === undefined &&
        named.object.properties.some(p => p.name && keyOf(p.name) === "thresholds")) {
      throw new Error("This test computes its thresholds. Edit the expression in the code view.");
    }
    // A setting the form could not read is never written over.
    for (const key of Object.keys(read.computed)) if (next[key] !== undefined) throw new Error(`\`${key}\` is computed in the code. Edit it in the code view.`);
    if (named.kind === "test" && next.flows !== undefined) {
      const taken = topNames(named.root), imported = new Map<string, string>();
      next.flows = withFlowReferences(next.flows, read.codes, (chosen) => {
        const hash = chosen.lastIndexOf("#");
        if (hash < 0) return null;
        const flow = (project.flows ?? []).find((f) => f.file === chosen.slice(0, hash) && f.exportName === chosen.slice(hash + 1));
        if (!flow) return null;
        const known = flowIdentifier(named.root, flow);
        if (known) return known;
        if (!flow.file) return null;
        if (!imported.has(chosen)) imported.set(chosen, importFlow(ctx, flow, taken));
        return imported.get(chosen)!;
      });
    }
    diffMembers(ctx, named.object, read.raw, next);
    if (!edits.length) return current;
    let result = current;
    // From the end; insertions at one place keep the order they were made in.
    const order = new Map(edits.map((edit, i) => [edit, i]));
    for (const edit of edits.sort((a, b) => b.start - a.start || order.get(b)! - order.get(a)!)) result = result.slice(0, edit.start) + edit.text + result.slice(edit.end);
    if (typescriptOutline(result).diagnostics.length) throw new Error("The edit would produce invalid TypeScript.");
    return result;
  }
  const set = headerSetAt(current, node);
  if (set) {
    const headers = (form as { shared?: { headers?: Record<string, Value> } })?.shared?.headers?.[set.name];
    if (!headers || typeof headers !== "object" || Array.isArray(headers)) throw new Error("The form produced no headers.");
    if (same(headers, set.own)) return current;
    const order = headerOrderEdits(set.root, set.object, set.own, headers);
    if (order) {
      let result = current;
      for (const edit of order.reverse()) result = result.slice(0, edit.start) + edit.text + result.slice(edit.end);
      return result;
    }
    const result = current.slice(0, set.object.getStart(set.root)) + headersText(set.sets, Object.fromEntries(Object.entries(headers).map(([k, v]) => [k, String(v ?? "")])), "", new Map()) + current.slice(set.object.end);
    if (typescriptOutline(result).diagnostics.length) throw new Error("The edit would produce invalid TypeScript.");
    return result;
  }
  const step = read(current, node, project);
  if (!step) throw new Error("This step is edited as code.");
  const { kind, call, method, root, codes } = step;
  const item = form as Record<string, unknown> | null;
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
    const unknown = Object.keys(next).find((k) => k !== "maxConcurrency");
    if (unknown) throw new Error(`\`${unknown}\` is not available for parallel steps in TypeScript.`);
    if (!same(before.maxConcurrency, next.maxConcurrency)) {
      const options = call.arguments[1], value = next.maxConcurrency;
      // Without `concurrency` every branch starts at once; an options object left empty goes.
      if (value !== undefined && value !== null && (typeof value !== "number" || !Number.isInteger(value) || value < 1)) throw new Error("The concurrency is a whole number of at least 1; leave it empty to start every branch at once.");
      if (!options) { if (value != null) edits.push({ start: call.arguments[0].end, end: call.arguments[0].end, text: `, { concurrency: ${expression(value, indent, codes)} }` }); }
      else if (ts.isObjectLiteralExpression(options) && value == null && options.properties.length === 1 && options.properties[0].name && keyOf(options.properties[0].name) === "concurrency") edits.push({ start: call.arguments[0].end, end: options.end, text: "" });
      else if (ts.isObjectLiteralExpression(options)) setOption(options, "concurrency", value ?? undefined);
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
    } else for (const key of [...changed].sort((a, b) => (optionRank(b) ?? 7) - (optionRank(a) ?? 7))) {
      if (key === "headers" && isObject(before.headers) && isObject(next.headers) && same(before.useHeaders, next.useHeaders)) {
        const property = options!.properties.find(p => p.name && keyOf(p.name) === "headers");
        if (property && ts.isPropertyAssignment(property)) {
          const order = headerOrderEdits(root, property.initializer, before.headers, next.headers);
          if (order) { edits.push(...order); continue; }
        }
      }
      setOption(options!, key, now[key], text, true);
    }
  }

  if (!edits.length) return current;
  let result = current;
  for (const edit of edits.sort((a, b) => b.start - a.start || +(a.start === a.end) - +(b.start === b.end))) result = result.slice(0, edit.start) + edit.text + result.slice(edit.end);
  if (typescriptOutline(result).diagnostics.length) throw new Error("The edit would produce invalid TypeScript.");
  return result;
}

/** The `defineProject` options of a config, its `sharedProfile` and `profiles` properties, and
 *  every profile read as data. A profile the form cannot read whole (a spread, a computed setting)
 *  is refused: its settings cannot be moved. */
function profileSettings(current: string) {
  const root = source(current), project = definition(root);
  if (!project) throw new Error("This file has no `defineProject({ … })`.");
  const member = (key: string) => project.properties.find((p) => p.name && keyOf(p.name) === key);
  const whole = (name: string, read: NamedRead) => { if (read.notes.length) throw new Error(`${name} is partly code (${read.notes[0].replace(/\.$/, "")}). Move its settings in the code view.`); return read; };
  const list = member("profiles");
  const profiles = list && ts.isPropertyAssignment(list) && ts.isObjectLiteralExpression(list.initializer) ? list.initializer.properties.map((p) => {
    const key = p.name && keyOf(p.name);
    if (key == null || !ts.isPropertyAssignment(p) || !ts.isObjectLiteralExpression(p.initializer)) throw new Error(`Profile ${key ?? p.getText(root).slice(0, 30)} is written as code. Write it as an object to share its settings.`);
    return { key, object: p.initializer, read: whole(`Profile ${key}`, namedFields({ kind: "profile", path: ["profiles", key], object: p.initializer, root })) };
  }) : [];
  if (!profiles.length) throw new Error("The shared profile is part of every profile: add a profile first.");
  const sharedMember = member("sharedProfile");
  const shared = sharedMember && ts.isPropertyAssignment(sharedMember) && ts.isObjectLiteralExpression(sharedMember.initializer)
    ? { object: sharedMember.initializer, read: whole("The shared profile", namedFields({ kind: "profile", shared: true, path: ["sharedProfile"], object: sharedMember.initializer, root })) } : undefined;
  if (sharedMember && !shared) throw new Error("The shared profile is written as code. Edit it in the code view.");
  return { root, project, list: list!, sharedMember, shared, profiles };
}
/** The order a profile's settings are written in. */
const PROFILE_ORDER = ["default", "http", "browser", "headers", "cookies", "variables", "files", "assets"];
const isSection = (key: string) => (PROFILE_SECTIONS as readonly string[]).includes(key);
/** One setting to write: `key` of the object at `at` (from the `defineProject` options), set to
 *  `value` or, without one, removed. */
type SetOp = { at: string[]; key: string; value?: Value };
/** Writes the settings one at a time, reading the source again after each: several keys taken out
 *  of one object each find their commas as they then stand. */
function writeSettings(current: string, ops: SetOp[], codes: Map<string, string>): string {
  let text = current;
  for (const op of ops) {
    const root = source(text);
    let object: ts.ObjectLiteralExpression | undefined = definition(root);
    for (const segment of op.at) {
      const p = object?.properties.find((q) => q.name && keyOf(q.name) === segment);
      object = p && ts.isPropertyAssignment(p) && ts.isObjectLiteralExpression(p.initializer) ? p.initializer : undefined;
    }
    if (!object) throw new Error(`\`${[...op.at, op.key].join(".")}\` is written as code. Edit it in the code view.`);
    const edits: Edit[] = [], headers = op.at.at(-1) === "headers";
    const write = (key: string, value: Value, inner: string) => key === "headers" && !headers && isObject(value) ? headersText([], value, inner, codes) : expression(value, inner, codes);
    // A setting new to a profile goes where it is written by hand: `http` before `variables`.
    const rank = (key: string) => PROFILE_ORDER.indexOf(key) < 0 ? PROFILE_ORDER.length : PROFILE_ORDER.indexOf(key);
    const next = op.at.length === 2 && op.value !== undefined && object.getText(root).includes("\n") && !object.properties.some((p) => p.name && keyOf(p.name) === op.key)
      ? object.properties.find((p) => p.name && keyOf(p.name) !== null && rank(keyOf(p.name)!) > rank(op.key)) : undefined;
    if (next) {
      const indent = lineIndent(text, next.getStart(root));
      text = text.slice(0, next.getStart(root)) + `${identifier(op.key) ? op.key : JSON.stringify(op.key)}: ${write(op.key, op.value!, indent)},\n${indent}` + text.slice(next.getStart(root));
      continue;
    }
    putOption({ current: text, root, edits, codes, indent: lineIndent(text, object.getStart(root)) }, object, op.key, op.value, write, false, headers);
    for (const edit of edits.sort((a, b) => b.start - a.start)) text = text.slice(0, edit.start) + edit.text + text.slice(edit.end);
  }
  if (typescriptOutline(text).diagnostics.length) throw new Error("The edit would produce invalid TypeScript.");
  return text;
}

/** Adds `sharedProfile` to the config, before `profiles`, and moves into it what every profile
 *  sets alike: a setting of `http`, `browser`, `headers` or `variables` with the same value in each,
 *  and `files`, `assets` and `cookies` when they are the same everywhere. With one profile it
 *  starts empty. */
export function shareProfiles(current: string, expected: string): string {
  if (current !== expected) throw new Error(STALE);
  const { root, list, sharedMember, profiles } = profileSettings(current);
  if (sharedMember) throw new Error("The project has a shared profile already.");
  const codes = new Map(profiles.flatMap((p) => [...p.read.codes]));
  const common: Fields = {};
  if (profiles.length > 1) {
    const [first, ...rest] = profiles.map((p) => p.read.raw);
    for (const [key, value] of Object.entries(first)) {
      if (key === "default") continue;
      if (isSection(key) && isObject(value)) {
        const settings = Object.entries(value).filter(([name, v]) => rest.every((o) => isObject(o[key]) && Object.hasOwn(o[key], name) && same((o[key] as Fields)[name], v)));
        if (settings.length) common[key] = Object.fromEntries(settings);
      } else if (rest.every((o) => Object.hasOwn(o, key) && same(o[key], value))) common[key] = value;
    }
  }
  const ops: SetOp[] = [];
  for (const p of profiles) for (const [key, value] of Object.entries(p.read.raw)) {
    const moved = common[key], at = ["profiles", p.key];
    if (moved === undefined) continue;
    const left = isSection(key) && isObject(moved) && isObject(value) ? Object.keys(value).filter((name) => !Object.hasOwn(moved, name)) : [];
    if (!left.length) ops.push({ at, key });
    else for (const name of Object.keys(moved as Fields)) ops.push({ at: [...at, key], key: name });
  }
  // The shared profile goes in first, before `profiles`: the removals after it find their places anew.
  const indent = lineIndent(current, list.getStart(root)), inner = indent + "    ";
  const members = Object.entries(common).map(([key, value]) => `${inner}${identifier(key) ? key : JSON.stringify(key)}: ${key === "headers" && isObject(value) ? headersText([], value, inner, codes) : expression(value, inner, codes)},`);
  const at = list.getStart(root);
  const added = current.slice(0, at) + `sharedProfile: ${members.length ? `{\n${members.join("\n")}\n${indent}}` : "{}"},\n${indent}` + current.slice(at);
  return writeSettings(added, ops, codes);
}

/** Takes `sharedProfile` out of the config, writing its settings into every profile first (the
 *  profile's own stay as they are): the profiles run as before. */
export function unshareProfiles(current: string, expected: string): string {
  if (current !== expected) throw new Error(STALE);
  const { shared, profiles } = profileSettings(current);
  if (!shared) throw new Error("The project has no shared profile.");
  const codes = new Map([...shared.read.codes, ...profiles.flatMap((p) => [...p.read.codes])]);
  const ops: SetOp[] = [];
  for (const p of profiles) for (const [key, value] of Object.entries(shared.read.raw)) {
    const own = p.read.raw[key], at = ["profiles", p.key];
    if (own === undefined) ops.push({ at, key, value });
    else if (isSection(key) && isObject(value) && isObject(own)) {
      const taken = (name: string) => Object.keys(own).some((other) => key === "headers" ? other.toLowerCase() === name.toLowerCase() : other === name);
      for (const [name, setting] of Object.entries(value)) if (!taken(name)) ops.push({ at: [...at, key], key: name, value: setting });
    }
  }
  ops.push({ at: [], key: "sharedProfile" });
  return writeSettings(current, ops, codes);
}
