// Translating a script a JMX import left for a person: finding its `TODO(bt import)` marker in
// the TypeScript, what to tell the agent about it, and putting the agent's code in its place.
//
// The importer marks each JSR223 / BeanShell script by the file it saved the original in:
//   sampler:  `// TODO(bt import): translate the JSR223 sampler "X" (groovy, 4 lines) from
//              scripts/x-1a2b3c4d.groovy; …` and the transaction that throws below it;
//   pre-/post-processor, assertion: the same comment, above the request it belonged to.
// Studio (never the agent) edits the file: only that marker block and the request below it,
// and only while the block is exactly as it was when the translation was asked for.

import ts from "typescript";
import { HTTP_METHODS, typescriptOutline } from "./typescript-plan.ts";

export type ScriptKind = "sampler" | "preProcessor" | "postProcessor" | "assertion";
const KINDS: Record<string, ScriptKind> = { sampler: "sampler", "pre-processor": "preProcessor", "post-processor": "postProcessor", assertion: "assertion" };

/** A marker the import wrote for a script. Offsets are into the text it was found in. */
export type Marker = {
  /** The saved original, relative to the project: `scripts/x-1a2b3c4d.groovy`. */
  script: string;
  kind: ScriptKind;
  /** `JSR223 sampler`, `BeanShell post-processor`, … */
  element: string;
  name: string;
  language: string;
  lines: number;
  /** The block: the comment line, and for a sampler the transaction that throws. */
  start: number;
  end: number;
  block: string;
  indent: string;
  /** 1-based line of the comment, and of the step it is about (the transaction or request). */
  line: number;
  targetLine: number;
  /** False when a sampler's transaction is no longer the one the import wrote. */
  intact: boolean;
};

/** What Studio sends with a translation and checks again before it applies the reply. */
export type TranslationJob = {
  script: string;
  kind: ScriptKind;
  element: string;
  name: string;
  language: string;
  /** The marker block, and the request statement it is about (empty for a sampler). */
  marker: string;
  target: string;
  /** The flow and transactions around it. */
  location: string;
};

/** A validated agent reply (translate.rs). */
export type TranslationReply = { statements: string; after: string; requestOptions: string; notes: string };

const MARKER = /^([ \t]*)\/\/ TODO\(bt import\): translate the ((?:JSR223|BeanShell) (sampler|pre-processor|post-processor|assertion)) "(.*)" \(([^,()\n]+), (\d+) lines?\) from (scripts\/[^\s;]+)(?:;[^\n]*)?$/gm;

function lineEnd(text: string, at: number): number {
  const end = text.indexOf("\n", at);
  return end < 0 ? text.length : end;
}
const lineOf = (text: string, at: number) => text.slice(0, at).split("\n").length;
const stripCr = (line: string) => line.replace(/\r$/, "");

/** Every script marker in `text`, in order. */
export function findMarkers(text: string): Marker[] {
  const found: Marker[] = [];
  for (const match of text.matchAll(MARKER)) {
    const [, indent, element, kind, name, language, lines, script] = match;
    const start = match.index!;
    let end = lineEnd(text, start);
    let intact = true;
    if (kind === "sampler") {
      // The transaction that stands in for the sampler: three lines, as the import writes them.
      const next: string[] = [];
      let at = end;
      for (let i = 0; i < 3 && at < text.length; i++) {
        const stop = lineEnd(text, at + 1);
        next.push(stripCr(text.slice(at + 1, stop)));
        at = stop;
      }
      intact = next.length === 3
        && next[0].startsWith(`${indent}await vu.transaction(`) && next[0].endsWith(", async () => {")
        && next[1].trimStart().startsWith("throw new Error(\"not translated: ") && next[1].includes(script) && next[1].startsWith(`${indent} `)
        && next[2] === `${indent}}).catch((error: unknown) => vu.log.warn(String(error)));`;
      if (intact) end = at;
    }
    // The step it is about: the first line below that is not a comment.
    let targetLine = lineOf(text, start) + 1;
    for (let at = lineEnd(text, start); at < text.length; at = lineEnd(text, at + 1), targetLine++) {
      const line = text.slice(at + 1, lineEnd(text, at + 1)).trim();
      if (line && !line.startsWith("//")) break;
    }
    found.push({ script, kind: KINDS[kind], element, name, language: language.trim(), lines: Number(lines), start, end, block: text.slice(start, end), indent, line: lineOf(text, start), targetLine: kind === "sampler" ? lineOf(text, start) + 1 : targetLine, intact });
  }
  return found;
}

/** The script file a report entry (`manual`, status `todo`) names, if it is a script. */
export function scriptOfNote(reason: string): string | null {
  return /^translate the (?:JSR223|BeanShell) (?:sampler|pre-processor|post-processor|assertion) ".*" \([^,()]+, \d+ lines?\) from (scripts\/[^\s;]+)/.exec(reason)?.[1] ?? null;
}

const parse = (text: string) => ts.createSourceFile("translate.ts", text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);

/** The innermost statement whose leading comments hold offset `at`: the one a marker is above. */
function statementAt(root: ts.SourceFile, at: number): ts.Statement | undefined {
  let found: ts.Statement | undefined;
  const visit = (node: ts.Node) => {
    if (node.getFullStart() > at || node.end <= at) return;
    if (node.kind >= ts.SyntaxKind.FirstStatement && node.kind <= ts.SyntaxKind.LastStatement && node.getStart(root) > at) found = node as ts.Statement;
    ts.forEachChild(node, visit);
  };
  visit(root);
  return found;
}

/** The `vu.get(…)` / `vu.request(…)` call of a statement (`await` and `const x =` allowed). */
function requestCall(root: ts.SourceFile, statement: ts.Statement | undefined): ts.CallExpression | undefined {
  let e: ts.Expression | undefined = !statement ? undefined : ts.isExpressionStatement(statement) ? statement.expression : ts.isVariableStatement(statement) ? statement.declarationList.declarations[0]?.initializer : undefined;
  if (e && ts.isAwaitExpression(e)) e = e.expression;
  if (!e || !ts.isCallExpression(e) || !ts.isPropertyAccessExpression(e.expression) || e.expression.expression.getText(root) !== "vu") return undefined;
  const method = e.expression.name.text;
  return HTTP_METHODS.includes(method) || method === "request" ? e : undefined;
}

/** `flow "Users" / transaction "Sign in"`: the flow and transactions around a node. */
function locationOf(root: ts.SourceFile, node: ts.Node | undefined): string {
  const parts: string[] = [];
  for (let at = node?.parent; at; at = at.parent) {
    if (!ts.isCallExpression(at)) continue;
    const callee = at.expression.getText(root);
    const first = at.arguments[0];
    if (callee === "vu.transaction" && first && ts.isStringLiteralLike(first)) parts.unshift(`transaction "${first.text}"`);
    if (callee === "flow" && first && ts.isObjectLiteralExpression(first)) {
      const name = first.properties.find((p) => p.name?.getText(root) === "name");
      parts.unshift(name && ts.isPropertyAssignment(name) && ts.isStringLiteralLike(name.initializer) ? `flow "${name.initializer.text}"` : "a flow");
    }
  }
  return parts.join(" / ");
}

/** The request statement of a marker (not for a sampler), as text, and where it stands. */
function context(text: string, root: ts.SourceFile, marker: Marker): { target: string; location: string; error?: string } {
  const statement = statementAt(root, marker.start);
  const location = locationOf(root, statement);
  if (marker.kind === "sampler") return { target: "", location };
  const call = requestCall(root, statement);
  if (!statement || !call) return { target: "", location, error: `The request below the marker of ${marker.script} was not found; translate it by hand` };
  return { target: text.slice(statement.getStart(root), statement.end), location };
}

/** What to send for a marker, or why it cannot be translated here. */
export function translationJob(text: string, marker: Marker): TranslationJob {
  if (!marker.intact) throw new Error(`The transaction below the marker of ${marker.script} was changed; translate it by hand`);
  const found = context(text, parse(text), marker);
  if (found.error) throw new Error(found.error);
  return { script: marker.script, kind: marker.kind, element: marker.element, name: marker.name, language: marker.language, marker: marker.block, target: found.target, location: found.location };
}

/** The markers of `script` still in `text` exactly as `job` saw its own: same block, same request. */
function stillThere(text: string, root: ts.SourceFile, job: TranslationJob): Marker | undefined {
  return findMarkers(text).find((m) => m.script === job.script && m.intact && m.block === job.marker && context(text, root, m).target === job.target);
}

/** Lines without their common indentation, each non-empty one put at `indent`. */
export function indentLines(code: string, indent: string): string {
  const lines = code.replace(/\r\n/g, "\n").replace(/\s+$/, "").split("\n");
  while (lines.length && !lines[0].trim()) lines.shift();
  const common = Math.min(...lines.filter((l) => l.trim()).map((l) => /^[ \t]*/.exec(l)![0].length));
  return lines.map((l) => (l.trim() ? indent + l.slice(Number.isFinite(common) ? common : 0) : "")).join("\n");
}

/** A property's text where its first line stays put and the others move to `indent`. */
function reindentTail(text: string, indent: string): string {
  const [first, ...rest] = text.split("\n");
  return rest.length ? `${first}\n${indentLines(rest.join("\n"), indent)}` : first;
}

const indentAt = (text: string, at: number) => /^[ \t]*/.exec(text.slice(text.lastIndexOf("\n", at - 1) + 1))![0];
const unit = "    ";
type Edit = { start: number; end: number; text: string };
const apply = (text: string, edit: Edit) => text.slice(0, edit.start) + edit.text + text.slice(edit.end);

/** Adds properties (their text at `indent` → text) to an object literal. */
function addProperties(text: string, root: ts.SourceFile, object: ts.ObjectLiteralExpression, properties: ((indent: string) => string)[]): Edit {
  const start = object.getStart(root);
  const outer = indentAt(text, start);
  if (!text.slice(start, object.end).includes("\n")) {
    // A one-line object becomes one property a line.
    const inner = outer + unit;
    const all = [...object.properties.map((p) => p.getText(root)), ...properties.map((p) => p(inner))];
    return { start, end: object.end, text: `{\n${all.map((p) => inner + p).join(",\n")},\n${outer}}` };
  }
  const last = object.properties.at(-1);
  const inner = last ? indentAt(text, last.getStart(root)) : outer + unit;
  const added = properties.map((p) => p(inner));
  if (!last) return { start: start + 1, end: start + 1, text: added.map((p) => `\n${inner}${p},`).join("") };
  if (object.properties.hasTrailingComma) {
    const comma = text.indexOf(",", last.end) + 1;
    return { start: comma, end: comma, text: added.map((p) => `\n${inner}${p},`).join("") };
  }
  return { start: last.end, end: last.end, text: added.map((p) => `,\n${inner}${p}`).join("") };
}

const keyOf = (root: ts.SourceFile, p: ts.ObjectLiteralElementLike) => (p.name ? (ts.isIdentifier(p.name) || ts.isStringLiteralLike(p.name) ? p.name.text : p.name.getText(root)) : "");

/** One change to a request's options: a property added, merged into, or appended to its hook. */
function optionEdit(text: string, root: ts.SourceFile, call: ts.CallExpression, key: string, property: (indent: string) => string, value: { source: ts.SourceFile; node: ts.Expression } | null, hook: string | null): Edit {
  const index = ts.isPropertyAccessExpression(call.expression) && call.expression.name.text === "request" ? 2 : 1;
  const options = call.arguments[index];
  if (!options) {
    const last = call.arguments.at(-1)!;
    const outer = indentAt(text, call.getStart(root));
    return { start: last.end, end: last.end, text: `, {\n${outer}${unit}${property(outer + unit)},\n${outer}}` };
  }
  if (!ts.isObjectLiteralExpression(options)) throw new Error("The request's options are not written as an object; add the translation by hand");
  const existing = options.properties.find((p) => keyOf(root, p) === key);
  if (!existing) return addProperties(text, root, options, [property]);
  if (hook !== null) return appendToHook(text, root, existing, hook);
  const current = ts.isPropertyAssignment(existing) ? existing.initializer : undefined;
  const added = value?.node;
  if (current && added && ["headers", "query", "extract"].includes(key) && ts.isObjectLiteralExpression(current) && ts.isObjectLiteralExpression(added)) {
    const taken = new Set(current.properties.map((p) => keyOf(root, p)));
    const clash = added.properties.find((p) => taken.has(keyOf(value!.source, p)));
    if (clash) throw new Error(`The request already has the ${key} entry \`${keyOf(value!.source, clash)}\`; add the translation by hand`);
    return addProperties(text, root, current, added.properties.map((p) => (indent: string) => reindentTail(p.getText(value!.source), indent)));
  }
  if (current && added && key === "check") {
    const extra = ts.isArrayLiteralExpression(added) ? added.elements.map((e) => e.getText(value!.source)) : [added.getText(value!.source)];
    if (ts.isArrayLiteralExpression(current)) {
      const last = current.elements.at(-1);
      return last ? { start: last.end, end: last.end, text: extra.map((e) => `, ${e}`).join("") } : { start: current.getStart(root) + 1, end: current.getStart(root) + 1, text: extra.join(", ") };
    }
    return { start: current.getStart(root), end: current.end, text: `[${[current.getText(root), ...extra].join(", ")}]` };
  }
  if (current && added && key === "response") return { start: current.getStart(root), end: current.end, text: added.getText(value!.source) };
  throw new Error(`The request already has \`${key}\`; add the translation by hand`);
}

/** Appends `body` (written for `response` and `sample`) to an existing `after` hook. */
function appendToHook(text: string, root: ts.SourceFile, existing: ts.ObjectLiteralElementLike, body: string): Edit {
  const fn = ts.isMethodDeclaration(existing) ? existing : ts.isPropertyAssignment(existing) && (ts.isArrowFunction(existing.initializer) || ts.isFunctionExpression(existing.initializer)) ? existing.initializer : undefined;
  if (!fn || !fn.body || !ts.isBlock(fn.body)) throw new Error("The request's `after` hook is not a function with a body; add the translation by hand");
  const names = fn.parameters.map((p) => p.name.getText(root));
  const aliases: string[] = [];
  for (const [i, wanted] of ["response", "sample"].entries()) {
    if (names[i] === wanted || !new RegExp(`\\b${wanted}\\b`).test(body)) continue;
    if (!names[i]) throw new Error(`The request's \`after\` hook has no \`${wanted}\` parameter; add the translation by hand`);
    aliases.push(`const ${wanted} = ${names[i]};`);
  }
  const code = aliases.length ? `{\n${indentLines(aliases.join("\n"), unit)}\n${indentLines(body, unit)}\n}` : body;
  const close = fn.body.end - 1;
  const lineStart = text.lastIndexOf("\n", close - 1) + 1;
  if (!text.slice(lineStart, close).trim()) {
    return { start: lineStart, end: lineStart, text: `${indentLines(code, indentAt(text, close) + unit)}\n` };
  }
  const outer = indentAt(text, close);
  return { start: close, end: close, text: `\n${indentLines(code, outer + unit)}\n${outer}` };
}

/** The comment that replaces the marker: the translation stays findable by its script. */
export const translatedComment = (script: string, agent: string) => `// Translated from ${script} by ${agent} — review`;

/**
 * `text` with the agent's code in place of `job`'s marker: a sampler's block replaced by the
 * statements; a pre-processor's comment by the statements, before its request; a post-processor
 * or assertion's `after` and options added to its request. The marker comment becomes
 * `// Translated from scripts/x.groovy by <agent> — review`; everything else stays as it is.
 * Throws when the marker is no longer there as it was, or when the result would not parse.
 */
export function applyTranslation(text: string, job: TranslationJob, reply: TranslationReply, agent: string): string {
  const marker = stillThere(text, parse(text), job);
  if (!marker) throw new Error(`The marker of ${job.script} changed or is gone since the translation was asked for; nothing was written`);
  const sampler = job.kind === "sampler";
  if (sampler && (reply.after.trim() || reply.requestOptions.trim())) throw new Error("A sampler's translation is statements only");
  if (!sampler && job.kind !== "preProcessor" && reply.statements.trim()) throw new Error("This script's translation goes on its request, not in statements");
  if (job.kind === "preProcessor" && reply.after.trim()) throw new Error("A pre-processor's translation has no `after`");
  let next = text;
  // Changes to the request first: they all lie after the marker, so its offsets stay valid.
  const additions: { key: string; property: (indent: string) => string; value: { source: ts.SourceFile; node: ts.Expression } | null; hook: string | null }[] = [];
  if (reply.requestOptions.trim()) {
    const source = parse(`(${reply.requestOptions.trim()});`);
    const statement = source.statements[0];
    const object = statement && ts.isExpressionStatement(statement) && ts.isParenthesizedExpression(statement.expression) ? statement.expression.expression : undefined;
    if (!object || !ts.isObjectLiteralExpression(object)) throw new Error("The request options of the reply are not an object literal");
    for (const p of object.properties) {
      const key = keyOf(source, p);
      if (!key || key === "after") throw new Error(`The request options of the reply cannot be added: \`${p.getText(source)}\``);
      additions.push({ key, property: (indent) => reindentTail(p.getText(source), indent), value: ts.isPropertyAssignment(p) ? { source, node: p.initializer } : null, hook: null });
    }
  }
  if (reply.after.trim()) {
    additions.push({ key: "after", property: (indent) => `after(response, sample) {\n${indentLines(reply.after, indent + unit)}\n${indent}}`, value: null, hook: reply.after });
  }
  for (const addition of additions) {
    const root = parse(next);
    const call = requestCall(root, statementAt(root, marker.start));
    if (!call) throw new Error(`The request below the marker of ${job.script} was not found; nothing was written`);
    next = apply(next, optionEdit(next, root, call, addition.key, addition.property, addition.value, addition.hook));
  }
  const comment = marker.indent + translatedComment(job.script, agent);
  const statements = reply.statements.trim() ? `\n${indentLines(reply.statements, marker.indent)}` : "";
  next = apply(next, { start: marker.start, end: marker.end, text: comment + statements });
  const before = typescriptOutline(text).diagnostics.length;
  const after = typescriptOutline(next).diagnostics;
  if (after.length > before) throw new Error(`With the agent's code the file would not parse (line ${after[0].line}: ${after[0].message}); nothing was written`);
  return next;
}
