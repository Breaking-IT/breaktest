import { HTTP_METHODS } from "./http-methods.ts";
import { isMatchKind, isStreamKind, matchKindFor, matchLabels, streamLabels, type MatchKind } from "./stream-steps.ts";
/** Structural TypeScript editing. Never evaluates the file or rewrites unsupported code. */
import ts from "typescript";
import { tsContainer } from "./outline-rules.ts";
import { checkMoveScope } from "./move-scope.ts";
import { countedLoop, renameLoopVariable } from "./counted-loop.ts";
import type { Checked, OutlineNode } from "./backend.ts";
import { indentWidth } from "./editor-files.ts";

export type SourceSpan = { start: number; end: number; revision: string };
/** `unit` is what moves with the node when it is not the node itself: the branch around a
 *  single step of `vu.parallel`. */
export type TypeScriptNode = OutlineNode & { source: SourceSpan; sampleName?: string | null; rec?: string; unit?: { start: number; end: number }; delay?: Delay; sleepProfile?: string; sleepVariables?: Record<string,string> };export { HTTP_METHODS };
export const isTypeScript = (file: string) => /\.[cm]?[jt]s$/.test(file);
export function sourceRevision(text: string): string {
  let a = 2166136261;
  for (let i = 0; i < text.length; i++) a = Math.imul(a ^ text.charCodeAt(i), 16777619);
  return `${text.length}:${(a >>> 0).toString(16)}`;
}
// All Studio source files use the same TypeScript grammar. Keep the current and
// immediately preceding trees for source edits and their syntax verification.
const recent: ts.SourceFile[] = [];
export function parseSource(text: string, file: string) {
  const cached = recent.find(root => root.text === text);
  if (cached) return cached;
  const root = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
  recent.unshift(root);
  if (recent.length > 3) recent.pop();
  return root;
}
const parse = parseSource;
function invalid(text: string) {
  return !!(parse(text, "flow.ts") as ts.SourceFile & {parseDiagnostics: ts.Diagnostic[]}).parseDiagnostics.length;
}
function name(node: ts.PropertyName | ts.Expression | undefined): string {
  return node && (ts.isIdentifier(node) || ts.isStringLiteralLike(node) || ts.isNumericLiteral(node)) ? node.text : "";
}
/** The inline request options we can edit without evaluating the helper. Leave
 * opaque expressions intact so callers can distinguish them from absent options. */
export function requestOptions(arg: ts.Expression | undefined): ts.Expression | undefined {
  function unwrap(expr: ts.Expression): ts.Expression {
    while (ts.isParenthesizedExpression(expr) || ts.isAsExpression(expr) || ts.isSatisfiesExpression(expr))
      expr = expr.expression;
    return expr;
  }
  if (!arg) return undefined;
  const expr = unwrap(arg);
  if (ts.isCallExpression(expr) && ts.isIdentifier(expr.expression) && expr.expression.text === "mergeOptions" && expr.arguments.length) {
    const base = unwrap(expr.arguments[0]);
    if (ts.isObjectLiteralExpression(base)) return base;
  }
  return expr;
}

function property(object: ts.Node | undefined, key: string): ts.ObjectLiteralElementLike | undefined {
  return object && ts.isObjectLiteralExpression(object) ? object.properties.find(p => p.name && name(p.name) === key) : undefined;
}
function value(object: ts.Node | undefined, key: string): ts.Expression | undefined {
  const p = property(object, key); return p && ts.isPropertyAssignment(p) ? p.initializer : undefined;
}

function hasResponseRule(options: ts.Node | undefined, key: "check" | "extract"): boolean {
  const prop = property(options, key);
  if (!prop) return false;
  if (ts.isShorthandPropertyAssignment(prop)) return true;
  if (!ts.isPropertyAssignment(prop)) return false;
  let rule = prop.initializer;
  while (ts.isParenthesizedExpression(rule) || ts.isAsExpression(rule) || ts.isSatisfiesExpression(rule)) rule = rule.expression;
  if (ts.isObjectLiteralExpression(rule)) return rule.properties.length > 0;
  if (ts.isArrayLiteralExpression(rule)) return rule.elements.length > 0;
  return rule.kind !== ts.SyntaxKind.NullKeyword && !(ts.isIdentifier(rule) && rule.text === "undefined");
}

export function typeScriptProjectName(text: string, file: string): string | null {
  for (const statement of parse(text, file).statements) {
    const expression = ts.isExportAssignment(statement) ? statement.expression : callOf(statement);
    if (!expression || !ts.isCallExpression(expression) || name(expression.expression) !== "defineProject") continue;
    const title = value(expression.arguments[0], "name");
    if (title && ts.isStringLiteralLike(title) && title.text.trim()) return title.text.trim();
  }
  return null;
}
function callOf(node: ts.Node): ts.CallExpression | undefined {
  if (ts.isCallExpression(node)) return node;
  if (ts.isAwaitExpression(node) || ts.isParenthesizedExpression(node)) return callOf(node.expression);
  if (ts.isExpressionStatement(node)) return callOf(node.expression);
  if (ts.isVariableStatement(node) && node.declarationList.declarations.length === 1) {
    const init = node.declarationList.declarations[0].initializer; return init ? callOf(init) : undefined;
  }
  if (ts.isReturnStatement(node) && node.expression) return callOf(node.expression);
}
/** The samplers whose result code goes on to use: `vu.get(…)`, …, `vu.udpReceive(…)`,
 *  `vu.wsReceive(…)`, `vu.sample(…)`. */
const isSamplerMethod = (method: string): boolean =>
  method === "request" || HTTP_METHODS.includes(method) || isStreamKind(method) || method === "udpSend" || method === "udpReceive" || method === "sample";
/** A native call (`vu.method(…)`) that a statement is, and the code written around it. */
export type NativeCall = { call: ts.CallExpression; method: string; wrapper: string };
const brief = (text: string, max = 32): string => { const flat = text.replace(/\s+/g, " ").trim(); return flat.length > max ? flat.slice(0, max - 1) + "…" : flat; };
/** The `vu.method(…)` call a statement is: as it is (`await vu.get(…);`), or with code around
 *  its result that a form can leave alone: a declaration or assignment (`const r = await …`,
 *  `r = …`), `return`, and for a sampler a chain on the result (`(await vu.udpReceive(…)).text()`,
 *  `.status`, `[0]`, `!`, `as T`). `wrapper` says what is around it, for the explorer:
 *  `→ request · .text()`. Code in any other place (an argument, an operand) is not a wrapper:
 *  the statement stays code. */
export function nativeCall(node: ts.Node, root: ts.SourceFile): NativeCall | undefined {
  let target = "", expr: ts.Node = node;
  if (ts.isExpressionStatement(expr)) expr = expr.expression;
  else if (ts.isVariableStatement(expr)) {
    const declarations = expr.declarationList.declarations;
    if (declarations.length !== 1 || !declarations[0].initializer) return undefined;
    target = declarations[0].name.getText(root); expr = declarations[0].initializer;
  } else if (ts.isReturnStatement(expr)) {
    if (!expr.expression) return undefined;
    target = "return"; expr = expr.expression;
  }
  const strip = (n: ts.Node): ts.Node => ts.isParenthesizedExpression(n) ? strip(n.expression) : n;
  const assigned = strip(expr);
  let assignment = false;
  if (!target && ts.isBinaryExpression(assigned) && assigned.operatorToken.kind === ts.SyntaxKind.EqualsToken
      && (ts.isIdentifier(assigned.left) || ts.isPropertyAccessExpression(assigned.left) || ts.isElementAccessExpression(assigned.left))) {
    target = assigned.left.getText(root); expr = assigned.right; assignment = true;
  }
  const chain: string[] = [];
  for (;;) {
    if (ts.isAwaitExpression(expr) || ts.isParenthesizedExpression(expr)) { expr = expr.expression; continue; }
    if (ts.isNonNullExpression(expr)) { chain.unshift("!"); expr = expr.expression; continue; }
    if (ts.isAsExpression(expr) || ts.isSatisfiesExpression(expr)) { chain.unshift(` ${ts.isAsExpression(expr) ? "as" : "satisfies"} ${brief(expr.type.getText(root), 20)}`); expr = expr.expression; continue; }
    if (ts.isPropertyAccessExpression(expr)) { chain.unshift(`${expr.questionDotToken ? "?." : "."}${expr.name.getText(root)}`); expr = expr.expression; continue; }
    if (ts.isElementAccessExpression(expr)) { chain.unshift(`${expr.questionDotToken ? "?." : ""}[${brief(expr.argumentExpression.getText(root), 16)}]`); expr = expr.expression; continue; }
    if (!ts.isCallExpression(expr)) return undefined;
    const callee = expr.expression;
    if (ts.isPropertyAccessExpression(callee) && callee.expression.getText(root) === "vu") {
      const method = callee.name.text;
      // Controllers (`vu.transaction`, `vu.parallel`, …) keep the shapes they always had.
      if ((chain.length || assignment) && !isSamplerMethod(method)) return undefined;
      const parts = [target && (target === "return" ? "return" : `→ ${brief(target)}`), chain.join("").trim()].filter(Boolean);
      return { call: expr, method, wrapper: parts.join(" · ") };
    }
    // A method called on the result: `.text()`, `.json()`, `.then(…)`.
    if (!ts.isPropertyAccessExpression(callee) && !ts.isElementAccessExpression(callee)) return undefined;
    chain.unshift(`${expr.questionDotToken ? "?." : ""}(${expr.arguments.length ? "…" : ""})`);
    expr = callee;
  }
}
/** The code a wrapped step is written in, with the call's arguments left out: what the form
 *  leaves alone, `const request = (await vu.udpReceive(…)).text();`. Null for a step that is
 *  the call alone. */
export function wrapperCode(text: string, node: OutlineNode): string | null {
  if (!node.wrapper) return null;
  const { root, syntax } = selected(text, node), call = vuCall(syntax, root);
  if (!call) return null;
  const start = syntax.getStart(root);
  return brief(text.slice(start, call.arguments.pos) + (call.arguments.length ? "…" : "") + text.slice(call.arguments.end, syntax.end), 160);
}
/** The `vu.method(…)` call of a step, through the code that wraps it (nativeCall). */
const vuCall = (node: ts.Node, root: ts.SourceFile): ts.CallExpression | undefined => nativeCall(node, root)?.call;
/** The name of `const name = { "header": "text", … }`, at the top of a file. */
export function headerSet(node: ts.Node): string | null {
  if (!ts.isVariableStatement(node) || node.declarationList.declarations.length !== 1) return null;
  const { name: declared, initializer: init } = node.declarationList.declarations[0];
  const initializer=init && ts.isAsExpression(init) && init.type.getText()==="const" ? init.expression : init;
  if (!ts.isIdentifier(declared) || !initializer || !ts.isObjectLiteralExpression(initializer) || !initializer.properties.length) return null;
  // Other sets it builds on are spread first: `{ ...browserHeaders, "accept": "*/*" }`.
  const own = initializer.properties.findIndex((p) => !(ts.isSpreadAssignment(p) && ts.isIdentifier(p.expression)));
  return own >= 0 && initializer.properties.slice(own).every((p) => ts.isPropertyAssignment(p) && !ts.isComputedPropertyName(p.name) && (ts.isStringLiteral(p.initializer) || ts.isNoSubstitutionTemplateLiteral(p.initializer))) ? declared.text : null;
}
/** The `default` property of a profile written as `name: { default: true, … }`. */
function defaultOf(item: ts.Node): ts.PropertyAssignment | undefined {
  const found = ts.isPropertyAssignment(item) ? property(item.initializer, "default") : undefined;
  return found && ts.isPropertyAssignment(found) ? found : undefined;
}
const defaultMark = (item: ts.Node): boolean => defaultOf(item)?.initializer.kind === ts.SyntaxKind.TrueKeyword;
function callback(node: ts.Node | undefined): ts.ConciseBody | undefined {
  return node && (ts.isArrowFunction(node) || ts.isFunctionExpression(node)) ? node.body : undefined;
}
/** `vu.get(…)`, `vu.post(…)`, …, `vu.request(…)`: a request, which a parallel block takes as a
 *  branch written directly in its array. */
function isRequestCall(node: ts.Node): node is ts.CallExpression {
  return ts.isCallExpression(node) && ts.isPropertyAccessExpression(node.expression) && ts.isIdentifier(node.expression.expression) && node.expression.expression.text === "vu"
    && (isStreamKind(node.expression.name.text) || ["request", "udpSend", "udpReceive"].includes(node.expression.name.text) || HTTP_METHODS.includes(node.expression.name.text));
}
/** A pause as written in `vu.sleep(…)`: each bound is a duration text, a variable of the user
 *  (`vu.vars.x`) or something that is only known when the test runs. */
type Bound = { text: string } | { variable: string } | null;
export type Delay = { shape: "fixed" | "random" | "gaussian"; bounds: Bound[] };
const VARIABLE = /^vu\.vars(?:\.([A-Za-z_$][\w$]*)|\[\s*(?:"([^"\\]*)"|'([^'\\]*)')\s*\])$/;
function boundOf(node: ts.Expression | undefined, root: ts.SourceFile): Bound {
  if (!node) return null;
  if (ts.isStringLiteralLike(node)) return { text: node.text };
  const found = VARIABLE.exec(node.getText(root).trim());
  const variable = found && (found[1] ?? found[2] ?? found[3]);
  return variable ? { variable } : null;
}
function delayOf(argument: ts.Expression | undefined, root: ts.SourceFile): Delay {
  if (argument && ts.isObjectLiteralExpression(argument) && argument.properties.length === 1) {
    for (const shape of ["fixed", "random", "gaussian"] as const) {
      const inner = value(argument, shape);
      if (!inner) continue;
      if (shape === "fixed") return { shape, bounds: [boundOf(inner, root)] };
      return { shape, bounds: [boundOf(value(inner, "min"), root), boundOf(value(inner, "max"), root)] };
    }
  }
  return { shape: "fixed", bounds: [boundOf(argument, root)] };
}
/** The seconds of a duration as the engine reads it: `500ms`, `5s`, `1.5m`, `1m30s`, `0`. */
export function durationSeconds(text: string): number | null {
  text = text.trim();
  if (text === "0") return 0;
  const parts = [...text.matchAll(/(\d+(?:\.\d+)?|\.\d+)\s*(ms|s|min|m|h)/g)];
  if (!parts.length || parts.map(p => p[0].replace(/\s+/g, "")).join("") !== text.replace(/\s+/g, "")) return null;
  const scale: Record<string, number> = { ms: 0.001, s: 1, m: 60, min: 60, h: 3600 };
  return parts.reduce((sum, p) => sum + parseFloat(p[1]) * scale[p[2]], 0);
}
/** Two significant digits are enough to judge a pause: `8.9`, `18`, `750`. */
const trim = (n: number) => String(n >= 10 ? Math.round(n) : Math.round(n * 10) / 10);
/** A duration for the explorer: `750 ms`, `15 s`, `1.5 min`, `2 h`. */
export function formatSeconds(seconds: number): string {
  if (seconds < 1) return `${trim(seconds * 1000)} ms`;
  if (seconds < 60) return `${trim(seconds)} s`;
  if (seconds < 3600) return `${trim(seconds / 60)} min`;
  return `${trim(seconds / 3600)} h`;
}
/** What the explorer shows beside a pause: the duration of a fixed one, `~` and the average of a random or gaussian one. A
 *  bound that is not known without running the test gives `random` or `variable` instead of a guess. */
export function delayDetail(delay: Delay, variables: Readonly<Record<string, string>>): string {
  const seconds = delay.bounds.map(bound => {
    const text = bound && ("text" in bound ? bound.text : variables[bound.variable]);
    return text === undefined || text === null ? null : durationSeconds(text);
  });
  if (seconds.some(s => s === null)) return delay.shape === "fixed" ? "variable" : "random";
  if (delay.shape === "fixed") return formatSeconds(seconds[0]!);
  return `~${formatSeconds((seconds[0]! + seconds[1]!) / 2)}`;
}
/** Read duration values and env defaults without executing user code. An unknown
 *  override still masks the inherited value. */
function staticVariables(object: ts.Expression | undefined): Record<string,string> {
  const result: Record<string,string> = Object.create(null);
  if (object && ts.isObjectLiteralExpression(object)) for (const p of object.properties) {
    if (!ts.isPropertyAssignment(p) || ts.isComputedPropertyName(p.name)) continue;
    const expr = p.initializer;
    const v = ts.isCallExpression(expr) && name(expr.expression) === "env" ? expr.arguments[1] : expr;
    result[name(p.name)] = v && (ts.isStringLiteralLike(v) || ts.isNumericLiteral(v)) ? v.text : "";
  }
  return {...result};
}
export function projectVariables(text: string, file = "flow.ts", profile?: string): Record<string, string> {
  const root = parse(text, file);
  for (const node of root.statements) {
    const expr = ts.isExportAssignment(node) ? node.expression : ts.isVariableStatement(node) ? node.declarationList.declarations[0]?.initializer : undefined;
    if (!expr || !ts.isCallExpression(expr) || name(expr.expression) !== "defineProject") continue;
    const profiles = value(expr.arguments[0], "profiles");
    if (!profiles || !ts.isObjectLiteralExpression(profiles)) continue;
    const items = profiles.properties.filter(ts.isPropertyAssignment);
    const chosen = profile ? items.find(item => name(item.name) === profile) : items.find(defaultMark) ?? (items.length === 1 ? items[0] : undefined);
    return staticVariables(chosen && value(chosen.initializer, "variables"));
  }
  return {};
}
/** Sets the detail of every pause in the outline from the variables of the project. */
export function resolveSleeps(nodes: OutlineNode[], variables: Readonly<Record<string, string>>, forProfile?: (name: string) => Record<string,string>): void {
  for (const node of nodes) {
    const delay = (node as TypeScriptNode).delay;
    if (delay) node.detail = delayDetail(delay, variables);
    const flow = node as TypeScriptNode;
    const inherited = flow.sleepProfile ? forProfile?.(flow.sleepProfile) ?? {} : variables;
    resolveSleeps(node.children, flow.sleepVariables ? {...inherited, ...flow.sleepVariables} : inherited, forProfile);
  }
}
// An inert block gives a commented statement a real, movable syntax span even when
// it is the last statement in its parent. The line prefix protects nested comments.
// An empty callback preserves parallel result indices without issuing a request.
const branchOff = "() => { // bt:off-branch";
function disabledCode(block:string, branch=false):string | null {
  const lines=block.split("\n");
  if(lines[0].replace(/\r$/, "") !== (branch ? branchOff : "{ // bt:off") || !/^\s*\}$/.test(lines.at(-1)!))return null;
  const body=lines.slice(1,-1);
  if(!body.length || body.some(line=>!/^\s*\/\/ /.test(line)))return null;
  return body.map(line=>line.replace(/^[ \t]*\/\/ /,"")).join("\n");
}
function disableCode(original: string, indent: string, branch: boolean) {
  return (branch ? branchOff : "{ // bt:off")+"\n"+original.split("\n").map(line=>indent+"// "+line).join("\n")+"\n"+indent+"}";
}
export function toggleTypeScriptStep(current:string,expected:string,node:OutlineNode){
  if(current!==expected)throw new Error(STALE);
  if (node.kind === "flow") {
    const root = parse(current, "flow.ts"), at = (node as TypeScriptNode).source.start;
    const statement = root.statements.find(s => s.getStart(root) === at);
    const call = statement && callOf(ts.isExportAssignment(statement) ? statement.expression : statement);
    const opts = call?.arguments[0];
    if (!call || name(call.expression) !== "flow" || !opts || !ts.isObjectLiteralExpression(opts)
      || opts.properties.some(p => ts.isSpreadAssignment(p) || (p.name && ts.isComputedPropertyName(p.name)))) {
      throw new Error("Edit computed flow options in the code.");
    }
    const field = property(opts, "disabled"), flag = value(opts, "disabled");
    if (field && (!flag || ![ts.SyntaxKind.TrueKeyword, ts.SyntaxKind.FalseKeyword].includes(flag.kind))) {
      throw new Error("Edit the computed disabled setting in the code.");
    }
    const pos = opts.getStart(root) + 1;
    const marker = "disabled: true, ";
    let text: string;
    if (!flag) text = current.slice(0,pos) + marker + current.slice(pos);
    else if (current.startsWith(marker,pos)) text = current.slice(0,pos) + current.slice(pos+marker.length);
    else text = current.slice(0,flag.getStart(root)) + (flag.kind === ts.SyntaxKind.TrueKeyword ? "false" : "true") + current.slice(flag.end);
    if (invalid(text)) throw new Error(STALE);
    return {text, at};
  }
  assertStep(node,"disabled");
  if(node.disabled==="child")throw new Error("Enable the enclosing step first.");
  const root=parse(current,"flow.ts"), slot=slotOf(root,node), item=slot.list[slot.index];
  if(!slot.array && !ts.isStatement(item))throw new Error("An expression in this position cannot be commented out as a statement.");
  const start=item.getStart(root), original=current.slice(start,item.end), restored=disabledCode(original,slot.array);
  if(restored===null) for(const binding of declared(item)) {
    if(slot.list.slice(slot.index+1).some(later=>used(later).has(binding)))throw new Error(`A later step uses \`${binding}\` declared here.`);
  }
  const indent=lineIndent(current,start);
  const code=restored ?? disableCode(original, indent, slot.array);
  const text=current.slice(0,start)+code+current.slice(item.end);
  if(invalid(text))throw new Error("Toggling this statement would produce invalid TypeScript.");
  return {text,at:start};
}
export function typescriptOutline(text: string, file = "flow.ts"): Checked {
  const root = parse(text, file), revision = sourceRevision(text);
  const make = (node: ts.Node, kind: string, label: string, children: OutlineNode[] = [], detail = ""): TypeScriptNode => {
    const start = node.getStart(root), end = node.end;
    return { kind, label, detail, path: [], line: root.getLineAndCharacterOfPosition(start).line + 1,
      source: { start, end, revision }, children,
      ...(tsContainer({ kind, path: [] }) && !controllerBody(node, kind) ? { canDropInside: false } : {}) };
  };
  /** A string as written, without its quotes; other expressions as their source. */
  const literal = (node: ts.Node | undefined): string => !node ? "" : ts.isStringLiteralLike(node) ? node.text : ts.isTemplateExpression(node) ? node.getText(root).slice(1, -1) : node.getText(root);
  const body = (node: ts.Node | undefined): OutlineNode[] => !node ? [] : ts.isBlock(node) ? node.statements.map(statement) : [statement(node)];
  function statement(node: ts.Node): TypeScriptNode {
    const branch = ts.isArrowFunction(node) && ts.isBlock(node.body) && !node.body.statements.length;
    if(branch || (ts.isBlock(node) && !node.statements.length)){
      const original=disabledCode(node.getText(root),branch);
      if(original!==null){
        const prefix='export default flow({}, async vu => {\n';
        const code = branch ? "await vu.parallel([" + original + "]);" : original;
        const steps=typescriptOutline(prefix+code+'\n});').outline[0]?.children;
        const hidden=branch ? steps?.[0]?.children : steps;
        if(hidden?.length===1){
          const copy=(n:OutlineNode,child:boolean):TypeScriptNode=>({
            ...make(node,n.kind,n.label,n.children.map(c=>copy(c,true)),n.detail),
            ...(n.hasAssertions && {hasAssertions:true}), ...(n.hasExtractors && {hasExtractors:true}),
            rec:(n as TypeScriptNode).rec,
            disabled:child?"child":"step",
          });
          return copy(hidden[0],false);
        }
      }
    }
    // `vu.auth.add({ url, … })`: credentials the user registers, shown by the URL they cover.
    const registered = callOf(node);
    if (registered && ts.isPropertyAccessExpression(registered.expression)) {
      const member = registered.expression, registry = member.expression;
      if (ts.isPropertyAccessExpression(registry) && registry.name.text === "allowedBrowserErrors"
          && ["add", "remove"].includes(member.name.text)) {
        const rule = registered.arguments[0], add = member.name.text === "add";
        return make(node, add ? "allowBrowserError" : "removeBrowserAllowance",
          (add ? "Allow browser errors" : "Remove browser allowance") + " · " + (literal(value(rule, "url")) || literal(rule)));
      }
    }
    if (registered && registered.expression.getText(root) === "vu.auth.add") {
      const rule = registered.arguments[0];
      return make(node, "auth", `Credentials ${literal(value(rule, "url")) || "…"}`, [], literal(value(rule, "mechanism")) || "basic");
    }
    const native = nativeCall(node, root), call = native?.call ?? callOf(node);
    const step = native && nativeStep(node, native.call, native.method);
    if (step) return native.wrapper ? { ...step, wrapper: native.wrapper } : step;
    if (call && ts.isIdentifier(call.expression)) return make(node, "call", call.expression.text, [], call.expression.text);
    if (ts.isBlock(node)) return make(node, "group", "Scope", body(node));
    if (ts.isTryStatement(node)) return make(node, "group", "Try", [make(node.tryBlock, "group", "Body", body(node.tryBlock)), ...(node.catchClause ? [make(node.catchClause, "group", "Catch", body(node.catchClause.block))] : []), ...(node.finallyBlock ? [make(node.finallyBlock, "group", "Finally", body(node.finallyBlock))] : [])]);
    if (ts.isSwitchStatement(node)) return make(node, "group", `Switch ${node.expression.getText(root)}`, node.caseBlock.clauses.map(clause => make(clause, "group", ts.isCaseClause(clause) ? `Case ${clause.expression.getText(root)}` : "Default", clause.statements.map(statement))));
    if (ts.isIfStatement(node)) return make(node, "if", `If ${node.expression.getText(root)}`, [make(node.thenStatement, "group", "Then", body(node.thenStatement)), ...(node.elseStatement ? [make(node.elseStatement, "group", "Else", body(node.elseStatement))] : [])]);
    if (ts.isForStatement(node) || ts.isForOfStatement(node) || ts.isWhileStatement(node) || ts.isDoStatement(node) || ts.isForInStatement(node)) return make(node, "repeat", ts.isWhileStatement(node) ? "While" : "For", body(node.statement));
    return make(node, "code", node.getText(root).split("\n")[0].slice(0, 90) || "Code");
  }
  /** The step a `vu.method(…)` call is, when the explorer knows the method. */
  function nativeStep(node: ts.Node, call: ts.CallExpression, method: string): TypeScriptNode | undefined {
    if (method === "request" || HTTP_METHODS.includes(method)) {
      const at = method === "request" ? 1 : 0, options = requestOptions(call.arguments[at + 1]), target = call.arguments[at];
      const verb = (method === "request" ? literal(call.arguments[0]) || "request" : method).toUpperCase();
      const result = make(node, "request", name(value(options, "name")) || `${verb} ${literal(target)}`, [], verb);
      if (hasResponseRule(options, "check")) result.hasAssertions = true;
      if (hasResponseRule(options, "extract")) result.hasExtractors = true;
      const sampleName = value(options, "name") ?? target;
      result.sampleName = sampleName && ts.isStringLiteralLike(sampleName) ? sampleName.text : null;
      result.rec = name(value(options, "id")) || undefined; // the field keeps its old name `rec`
      const after = property(options, "after");
      if (after) result.children.push(make(after, "code", "After response", [], "after"));
      return result;
    }
    if (isStreamKind(method) || method === "udpSend" || method === "udpReceive") {
      const opts = call.arguments[0];
      const label = isStreamKind(method) ? streamLabels[method] : method === "udpSend" ? "UDP Send" : "UDP Receive";
      const result = make(node, method, name(value(opts, "name")) || label);
      if (isStreamKind(method)) {
        const sampleName = value(opts, "name");
        result.sampleName = sampleName ? ts.isStringLiteralLike(sampleName) ? sampleName.text : null : label.replace("WebSocket ", "WS ");
      }
      if (method === "wsConnect" || method === "sseConnect") result.rec = name(value(opts, "id")) || undefined;
      const kind = matchKindFor(method);
      const handlers = value(opts, "on");
      if (kind && handlers && ts.isArrayLiteralExpression(handlers)) {
        result.children = handlers.elements.map(handler => ts.isObjectLiteralExpression(handler)
          ? make(handler, kind, name(value(handler, "name")) || matchLabels[kind], body(callback(value(handler, "handle"))))
          : make(handler, "code", `Computed ${matchLabels[kind]}`));
      }
      return result;
    }
    if (method === "sample") return make(node, "custom", name(call.arguments[0]) || "Custom sampler");
    if (method === "transaction") {
      const label = call.arguments[0];
      return { ...make(node, "transaction", name(label) || "Transaction", body(callback(call.arguments[1]))),
        sampleName: label && ts.isStringLiteralLike(label) ? label.text : null };
    }
    if (method === "parallel") {
      const branches = call.arguments[0];
      return make(node, "parallel", "Parallel", branches && ts.isArrayLiteralExpression(branches)
        ? branches.elements.map((branch, i) => {
            // A request written in the array is a branch and a step at once.
            if (isRequestCall(branch) || (ts.isArrowFunction(branch) && branch.getText(root).startsWith(branchOff))) return statement(branch);
            // A branch of one step is shown as that step; the branch moves with it.
            const steps = body(callback(branch)) as TypeScriptNode[];
            if (steps.length !== 1) return make(branch, "group", `Branch ${i + 1}`, steps);
            steps[0].unit = { start: branch.getStart(root), end: branch.end };
            return steps[0];
          })
        : branches ? [make(branches, "code", "Computed branches")] : []);
    }
    if (method === "sleep") {
      const result = make(node, "think", "Sleep"); result.delay = delayOf(call.arguments[0], root); return result;
    }
    if (method === "retry" || method === "background") return make(node, method, method, body(callback(call.arguments[1])));
    return undefined;
  }
  const outline: OutlineNode[] = [];
  // A node is identified by its place in the tree, not in the text: an edit elsewhere in
  // the file leaves the selection and the open folders as they are.
  const place = (node: OutlineNode, path: string[]) => { node.path = path; node.children.forEach((child, i) => place(child, [...path, String(i)])); };
  for (const [index, node] of root.statements.entries()) {
    const first = outline.length;
    let expr: ts.Expression | undefined;
    if (ts.isExportAssignment(node)) expr = node.expression;
    if (ts.isVariableStatement(node)) expr = node.declarationList.declarations[0]?.initializer;
    if (expr && ts.isCallExpression(expr) && name(expr.expression) === "flow") {
      const exported = ts.isExportAssignment(node) ? "default" : ts.isVariableStatement(node) ? node.declarationList.declarations[0]?.name.getText(root) ?? "default" : "default";
      const sleepProfile = name(value(expr.arguments[0], "profile"));
      const sleepVariables = staticVariables(value(value(expr.arguments[0], "overrides"), "variables"));
      const off = value(expr.arguments[0], "disabled")?.kind === ts.SyntaxKind.TrueKeyword;
      outline.push({ ...(off ? {disabled:"step" as const} : {}), ...(sleepProfile ? {sleepProfile} : {}), ...(Object.keys(sleepVariables).length ? {sleepVariables} : {}), ...make(node, "flow", name(value(expr.arguments[0], "name")) || "Flow", body(callback(expr.arguments[1])), exported), section: "flows" });
    } else if (expr && ts.isCallExpression(expr) && name(expr.expression) === "defineProject") {
      for (const [key, kind] of [["profiles", "profile"], ["tests", "test"]]) {
        const collection = value(expr.arguments[0], key);
        if (collection && ts.isObjectLiteralExpression(collection)) for (const item of collection.properties) {
          const folder = ts.isPropertyAssignment(item) ? value(item.initializer, "folder") : undefined;
          outline.push({ ...(folder && ts.isStringLiteralLike(folder) ? { folder: folder.text } : {}), ...make(item, kind, item.name ? name(item.name) : "Code", [], kind === "profile" && defaultMark(item) ? "default" : kind === "profile" && (!item.name || ts.isComputedPropertyName(item.name)) ? "computed" : ""), section: key });
        }
      }
    } else if (headerSet(node)) {
      // A constant of only texts is a set of headers that requests spread: `{ ...common }`.
      outline.push({ ...make(node, "headerProfile", headerSet(node)!), section: "shared" });
    } else if (ts.isFunctionDeclaration(node) && node.body) {
      outline.push({ ...make(node, "fragment", node.name?.text ?? "Function", body(node.body)), section: "shared" });
    } else if (!ts.isImportDeclaration(node)) outline.push({ ...statement(node), section: "files" });
    outline.slice(first).forEach((added, i) => place(added, ["@ts", String(index), ...(outline.length - first > 1 ? [`#${i}`] : [])]));
  }
  const diagnostics = ((root as ts.SourceFile & { parseDiagnostics?: readonly ts.Diagnostic[] }).parseDiagnostics ?? []).map(d => {
    const pos = root.getLineAndCharacterOfPosition(d.start ?? 0);
    return { severity: "error" as const, code: `TS${d.code}`, message: ts.flattenDiagnosticMessageText(d.messageText, "\n"), file, line: pos.line + 1, column: pos.character + 1, path: "" };
  });
  resolveSleeps(outline, projectVariables(text, file), id => projectVariables(text,file,id));
  return { name: file.split(/[\\/]/).at(-1) ?? null, diagnostics, outline, tests: outline.filter(n => n.kind === "test").map(n => [n.label, true]) };
}
/** Where a node of the outline is in the text the outline was made from. */
export function spanOf(node: OutlineNode): { start: number; end: number } {
  const span = (node as TypeScriptNode).source;
  if (!span) throw new Error("Select a TypeScript item.");
  return span;
}
export function selected(text: string, node: OutlineNode): { root: ts.SourceFile; syntax: ts.Node } {
  const root = parse(text, "flow.ts"), { start, end } = spanOf(node);
  return {root,syntax:nodeAt(root,start,end)};
}
export function editTypeScriptProperty(current: string, expected: string, node: OutlineNode, key: string, expression: string): string {
  if (current !== expected) throw new Error("The file changed since this form opened. Reload before editing.");
  if (!/^[A-Za-z_$][\w$]*$/.test(key)) throw new Error("Invalid property name.");
  const parsedValue = parse(`const value = (${expression});`, "value.ts") as ts.SourceFile & { parseDiagnostics?: readonly ts.Diagnostic[] };
  if (parsedValue.parseDiagnostics?.length) throw new Error("Enter a valid TypeScript expression.");
  const { root, syntax } = selected(current, node), call = vuCall(syntax, root);
  if (!call || !ts.isPropertyAccessExpression(call.expression)) throw new Error("This node is edited as code.");
  const index = call.expression.name.text === "request" ? 2 : 1, options = requestOptions(call.arguments[index]);
  if (!options || !ts.isObjectLiteralExpression(options) || options.properties.some(ts.isSpreadAssignment)) throw new Error("Computed or missing options must be edited as code.");
  const p = property(options, key);
  if (p && !ts.isPropertyAssignment(p)) throw new Error("Methods and computed properties must be edited as code.");
  if (p && ts.isPropertyAssignment(p)) return current.slice(0, p.initializer.getStart(root)) + expression + current.slice(p.initializer.end);
  const at = options.end - 1, prefix = options.properties.length && !options.properties.hasTrailingComma ? "," : "";
  return current.slice(0, at) + `${prefix}\n    ${key}: ${expression}\n` + current.slice(at);
}
export function replaceTypeScriptNode(current: string, expected: string, node: OutlineNode, replacement: string): string {
  if (current !== expected) throw new Error("The file changed since this form opened. Reload before editing.");
  const { root, syntax } = selected(current, node);
  const result = current.slice(0, syntax.getStart(root)) + replacement + current.slice(syntax.end);
  if (invalid(result)) throw new Error("The edit would produce invalid TypeScript.");
  return result;
}

const STALE = "The file changed since this form opened. Reload before editing.";
const UNBRACED = "A branch of an `if` without braces cannot take steps. Add braces in the code first.";
type Slot = { parent: ts.Node; list: ts.NodeArray<ts.Node>; index: number; array: boolean };
function nodeAt(root: ts.SourceFile, start: number, end: number): ts.Node {
  let found: ts.Node | undefined;
  const visit = (n: ts.Node) => { if (start < n.pos || end > n.end) return; if (!found && n !== root && n.getStart(root) === start && n.end === end) found = n; if (!found) ts.forEachChild(n, visit); };
  visit(root);
  if (!found) throw new Error("The TypeScript outline changed. Select the item again.");
  return found;
}
/** The statement or array element that an outline node moves as. */
function slotOf(root: ts.SourceFile, node: OutlineNode): Slot {
  const unit = (node as TypeScriptNode).unit ?? spanOf(node);
  let syntax = nodeAt(root, unit.start, unit.end);
  for (;;) {
    const parent = syntax.parent;
    if (parent && (ts.isBlock(parent) || ts.isSourceFile(parent) || ts.isCaseOrDefaultClause(parent))) return { parent, list: parent.statements, index: parent.statements.indexOf(syntax as ts.Statement), array: false };
    if (parent && ts.isArrayLiteralExpression(parent)) return { parent, list: parent.elements, index: parent.elements.indexOf(syntax as ts.Expression), array: true };
    if (parent && ts.isIfStatement(parent) && (parent.thenStatement === syntax || parent.elseStatement === syntax)) throw new Error(UNBRACED);
    // Only wrappers that are the same step: `await (call)`, `call;`.
    if (!parent || !(ts.isAwaitExpression(parent) || ts.isParenthesizedExpression(parent) || ts.isExpressionStatement(parent))) throw new Error("This item is part of other code and cannot be moved here. Edit the code instead.");
    syntax = parent;
  }
}
/** The list a container's steps are in: the callback of a transaction, the branches of a parallel. */
function bodyOf(root: ts.SourceFile, node: OutlineNode): Slot {
  const syntax = nodeAt(root, spanOf(node).start, spanOf(node).end);
  const slot = controllerBody(syntax, node.kind);
  if (slot) return slot;
  if (ts.isIfStatement(syntax)) throw new Error(UNBRACED);
  throw new Error("Steps cannot be moved into this item. Drop before or after a step instead.");
}
/** The virtual user visible from a step's insertion point, including inside nested controllers. */
export function virtualUserAt(text: string, target: OutlineNode, placement: "before" | "after" | "inside"): string {
  const root = parse(text, "flow.ts");
  const slot = placement === "inside" ? bodyOf(root, target) : slotOf(root, target);
  for (let node: ts.Node | undefined = slot.parent; node; node = node.parent) {
    const callback = ts.isArrowFunction(node) || ts.isFunctionExpression(node) ? node : undefined;
    const call = callback && ts.isCallExpression(node.parent) && node.parent.arguments[1] === node ? node.parent : undefined;
    const flowCallback = callback && call && (name(call.expression) === "flow" || (ts.isPropertyAccessExpression(call.expression)
      && call.expression.name.text === "background" && callback.parameters.length)) ? callback : undefined;
    const owner = flowCallback ?? (ts.isFunctionDeclaration(node) && ts.isSourceFile(node.parent) ? node : undefined);
    if (owner) {
      const parameter = owner.parameters[0]?.name;
      if (parameter && ts.isIdentifier(parameter)) return parameter.getText(root);
      break;
    }
  }
  throw new Error("Give the flow or function a named virtual-user parameter before adding a function call.");
}
function controllerBody(syntax: ts.Node, kind: string): Slot | null {
  const block = (found: ts.Node | undefined): Slot | null => found && ts.isBlock(found) ? { parent: found, list: found.statements, index: found.statements.length, array: false } : null;
  const fn = (found: ts.Node | undefined): Slot | null => found && (ts.isArrowFunction(found) || ts.isFunctionExpression(found) || ts.isFunctionDeclaration(found)) ? block(found.body) : null;
  // The `if` takes steps in its then-block; an `else if` (the Else group) has no block of its own.
  if (isMatchKind(kind)) return block(callback(value(syntax, "handle")));
  if (ts.isIfStatement(syntax)) return kind === "group" ? null : block(syntax.thenStatement);
  const call = callOf(ts.isExportAssignment(syntax) ? syntax.expression : syntax);
  let slot = block(syntax) ?? fn(syntax);
  if (!slot && call) {
    const first = call.arguments[0];
    if (ts.isPropertyAccessExpression(call.expression) && call.expression.name.text === "parallel" && first && ts.isArrayLiteralExpression(first)) slot = { parent: first, list: first.elements, index: first.elements.length, array: true };
    else for (const argument of [...call.arguments].reverse()) if ((slot = fn(argument))) break;
  }
  if (!slot && ts.isTryStatement(syntax)) slot = block(syntax.tryBlock);
  if (!slot && ts.isCatchClause(syntax)) slot = block(syntax.block);
  if (!slot && ts.isCaseOrDefaultClause(syntax)) slot = { parent: syntax, list: syntax.statements, index: syntax.statements.length, array: false };
  if (!slot && (ts.isForStatement(syntax) || ts.isForOfStatement(syntax) || ts.isForInStatement(syntax) || ts.isWhileStatement(syntax) || ts.isDoStatement(syntax))) slot = block(syntax.statement);
  return slot;
}
function bound(n: ts.BindingName, names: string[]) { if (ts.isIdentifier(n)) names.push(n.text); else for (const e of n.elements) if (!ts.isOmittedExpression(e)) bound(e.name, names); }
function declared(node: ts.Node): string[] {
  const names: string[] = [];
  if (ts.isVariableStatement(node)) for (const d of node.declarationList.declarations) bound(d.name, names);
  if ((ts.isFunctionDeclaration(node) || ts.isClassDeclaration(node)) && node.name) names.push(node.name.text);
  return names;
}
function used(node: ts.Node): Set<string> {
  const names = new Set<string>();
  const visit = (n: ts.Node) => {
    if (ts.isIdentifier(n) && !(ts.isPropertyAccessExpression(n.parent) && n.parent.name === n) && !(ts.isPropertyAssignment(n.parent) && n.parent.name === n)) names.add(n.text);
    ts.forEachChild(n, visit);
  };
  visit(node);
  return names;
}
const multilineTemplate = (node: ts.Node): boolean => (ts.isTemplateLiteral(node) && node.getText().includes("\n")) || !!ts.forEachChild(node, (n) => multilineTemplate(n) || undefined);
/** A step with its comments: from after the previous step up to its end and a comment on that line. */
function chunk(text: string, item: ts.Node): { start: number; end: number } {
  const trailing = ts.isStatement(item) ? ts.getTrailingCommentRanges(text, item.end) : undefined;
  return { start: item.getFullStart(), end: trailing?.length ? trailing[trailing.length - 1].end : item.end };
}
const indentOf = (code: string): string => /^[ \t]*/.exec(code.replace(/^(\s*\n)*/, "").split("\n").find((line) => line.trim() && !/^\s*(\/\/|\/\*|\*)/.test(line)) ?? "")![0];
function reindent(code: string, to: string, syntax: ts.Node): string {
  const from = indentOf(code);
  if (from === to || multilineTemplate(syntax)) return code;
  return code.split("\n").map((line) => line.startsWith(from) ? to + line.slice(from.length) : line).join("\n");
}
/** A step as it is written in the other kind of list: `await call;` in a body; as a branch,
 *  a request as it is (`vu.get(…)`), another call as `() => call`, anything else in
 *  `async () => { … }`. */
function convert(root: ts.SourceFile, text: string, item: ts.Node, toArray: boolean): string {
  const span = chunk(text, item), lead = text.slice(span.start, item.getStart(root)), code = text.slice(item.getStart(root), span.end);
  if (toArray) {
    const awaited = ts.isExpressionStatement(item) && ts.isAwaitExpression(item.expression) ? item.expression.expression : undefined;
    if (awaited && isRequestCall(awaited)) return `${lead}${awaited.getText(root)}`;
    return awaited ? `${lead}() => ${awaited.getText(root)}` : `${lead}async () => {\n${indentOf(lead + code)}    ${code}\n${indentOf(lead + code)}}`;
  }
  if (isRequestCall(item)) return `${lead}await ${item.getText(root)};`;
  if ((ts.isArrowFunction(item) || ts.isFunctionExpression(item)) && !item.parameters.length) {
    if (!ts.isBlock(item.body)) return `${lead}await ${item.body.getText(root)};`;
    const inner = text.slice(item.body.statements.pos, item.body.statements.end);
    return reindent(inner.replace(/^\n?/, "\n"), indentOf(lead + code), item.body);
  }
  throw new Error("This branch is computed and cannot become a step. Edit the code instead.");
}
/** Moves a step among the steps and branches the explorer shows: before or after another one,
 *  or to the end of a container. Refuses a move that would put a variable's use before its
 *  declaration; never touches code outside the two lists. */
export function moveTypeScriptStatement(current: string, expected: string, source: OutlineNode, target: OutlineNode, placement: "before" | "after" | "inside"): string {
  return moveTypeScriptStep(current, expected, source, target, placement).text;
}
/** The first node of a kind at or after a place in the text: the step a move put there. */
export function nodeFrom(outline: OutlineNode[], file: string, at: number, kind: string): OutlineNode | null {
  let best: TypeScriptNode | null = null;
  const visit = (nodes: OutlineNode[]) => { for (const node of nodes) { const n = node as TypeScriptNode; if ((n.file ?? "") === file && n.path[0] === "@ts" && !n.path.includes("@caller") && n.kind === kind && n.source?.start >= at && (!best || n.source.start < best.source.start)) best = n; visit(n.children); } };
  visit(outline);
  return best;
}
/** As moveTypeScriptStatement, with where the step is in the new text. */
export function moveTypeScriptStep(current: string, expected: string, source: OutlineNode, target: OutlineNode, placement: "before" | "after" | "inside"): { text: string; at: number } {
  if (current !== expected) throw new Error(STALE);
  if(source.disabled==="child" || target.disabled==="child" || (target.disabled && placement==="inside"))throw new Error("Enable the enclosing step first.");
  if (isMatchKind(source.kind) ? target.kind !== source.kind || placement === "inside" : isMatchKind(target.kind) && placement !== "inside")
    throw new Error("Move a match handler next to another handler of the same protocol.");
  const root = parse(current, "flow.ts"), from = slotOf(root, source);
  const to = placement === "inside" ? bodyOf(root, target) : slotOf(root, target);
  if (source.disabled && from.array !== to.array) throw new Error("Enable this step before moving it into or out of a parallel block.");
  const item = from.list[from.index], same = from.list === to.list;
  const insertAt = placement === "inside" ? to.list.length : to.index + (placement === "after" ? 1 : 0);
  if (same && (insertAt === from.index || insertAt === from.index + 1)) return { text: current, at: spanOf(source).start };
  for (let up: ts.Node | undefined = to.parent; up; up = up.parent) if (up === item) throw new Error("A step cannot be moved into itself.");
  // Variables: a declaration stays above its uses.
  const names = declared(item);
  if (same) {
    const crossed = insertAt > from.index ? from.list.slice(from.index + 1, insertAt) : from.list.slice(insertAt, from.index);
    if (insertAt > from.index) { const hit = names.find((n) => crossed.some((c) => used(c).has(n))); if (hit) throw new Error(`This step declares \`${hit}\`, which a step it would move below uses.`); }
    else { const needs = used(item), hit = crossed.flatMap(declared).find((n) => needs.has(n)); if (hit) throw new Error(`This step uses \`${hit}\`, which is declared by a step it would move above.`); }
  }
  const neighbour = to.list[Math.min(insertAt, to.list.length - 1)];
  const containerIndent = indentOf(current.slice(current.lastIndexOf("\n", to.parent.getStart(root)) + 1));
  const targetIndent = neighbour ? indentOf(current.slice(chunk(current, neighbour).start, neighbour.end)) : containerIndent + "    ";
  const moving = own(current, item);
  let moved = from.array === to.array ? current.slice(moving.start, moving.end) : convert(root, current, item, to.array);
  if (!same) moved = reindent(moved, targetIndent, item);
  if (!/^\s*\n/.test(moved)) moved = `\n${targetIndent}${moved.trimStart()}`;
  // Put the copy in, then take the original out: both are edits at one point, so lists
  // that contain each other need no special case.
  let at: number, inserted: string;
  if (insertAt < to.list.length) { at = chunk(current, to.list[insertAt]).start; inserted = moved + (to.array ? "," : ""); }
  else if (!to.list.length) { at = to.list.pos; inserted = `${moved}\n${containerIndent}`; }
  else {
    const last = chunk(current, to.list[to.list.length - 1]).end;
    if (to.array && to.list.hasTrailingComma) { at = current.indexOf(",", last) + 1; inserted = moved + ","; }
    else { at = last; inserted = (to.array ? "," : "") + moved; }
  }
  let { start, end } = own(current, item);
  if (from.array) {
    start = item.getFullStart();
    if (from.index < from.list.length - 1) end = from.list[from.index + 1].getFullStart();
    else if (from.list.hasTrailingComma) end = current.indexOf(",", item.end) + 1;
    else if (from.index > 0) start = from.list[from.index - 1].end;
  }
  const result = applyEdits(current, [{start, end, text: ""}, {start: at, end: at, text: inserted}]);
  if (invalid(result)) throw new Error("The move would produce invalid TypeScript.");
  const movedAt = start < at ? at - (end - start) : at;
  if (!same) checkMoveScope(current, { start, end }, result, { start: movedAt, end: movedAt + inserted.length });
  return { text: result, at: movedAt };
}

/** A step with the comments written for it, but not the comment at the end of the previous
 *  step's line: from after that comment to the end of the step and a comment on its line. */
function own(text: string, item: ts.Node): { start: number; end: number } {
  const before = ts.getTrailingCommentRanges(text, item.getFullStart());
  return { start: before?.length ? before[before.length - 1].end : item.getFullStart(), end: chunk(text, item).end };
}
const lineIndent = (text: string, at: number): string => /^[ \t]*/.exec(text.slice(text.lastIndexOf("\n", at - 1) + 1))![0];
/** The range of property `index` of an object, with its comma and a comment on its line. */
function propertyRange(text: string, object: ts.ObjectLiteralExpression, index: number): { start: number; end: number } {
  const props = object.properties, property = props[index], last = index === props.length - 1;
  const comma = text.indexOf(",", property.end), hasComma = comma >= 0 && comma < (last ? object.end : props[index + 1].getStart());
  let end = hasComma ? comma + 1 : property.end;
  const trailing = ts.getTrailingCommentRanges(text, end);
  if (trailing?.length) end = trailing[trailing.length - 1].end;
  return { start: last && !hasComma && index > 0 ? props[index - 1].end : property.getFullStart(), end };
}
/** The text of a step as a copy of it: with fresh literal ids when reserved ids are supplied, otherwise without ids. A recording
 *  belongs to the request it was made from. */
export function withoutRecordings(root: ts.SourceFile, text: string, item: ts.Node, edits: {start:number; end:number; text:string}[] = [], reserved?: Set<string>): string {
  const base = item.getStart(root), cuts: { start: number; end: number; text?: string }[] = [...edits];
  const visit = (n: ts.Node) => {
    if (ts.isCallExpression(n) && ts.isPropertyAccessExpression(n.expression) && n.expression.expression.getText(root) === "vu") {
      const method = n.expression.name.text;
      const options = method === "request" || HTTP_METHODS.includes(method) ? requestOptions(n.arguments[method === "request" ? 2 : 1])
        : method === "wsConnect" || method === "sseConnect" ? n.arguments[0] : undefined;
      if (options && ts.isObjectLiteralExpression(options)) {
        options.properties.forEach((property, index) => {
          if (!property.name || name(property.name) !== "id") return;
          if (reserved && ts.isPropertyAssignment(property) && ts.isStringLiteralLike(property.initializer)) {
            const literal = property.initializer, base = literal.text.replace(/-copy(?:-\d+)?$/, "") + "-copy";
            let id = base;
            for (let i = 2; reserved.has(id); i++) id = base + "-" + i;
            reserved.add(id);
            cuts.push({start: literal.getStart(root), end: literal.end, text: JSON.stringify(id)});
          } else cuts.push(propertyRange(text, options, index));
        });
      }
    }
    ts.forEachChild(n, visit);
  };
  visit(item);
  let code = text.slice(base, item.end);
  for (const cut of cuts.sort((a, b) => b.start - a.start)) code = code.slice(0, cut.start - base) + (cut.text ?? "") + code.slice(cut.end - base);
  return code;
}
/** Each `id` property written as a literal on a request call (`vu.get(…, { id })`),
 *  in file order. */
function requestIdProperties(root: ts.SourceFile): { id: string; object: ts.ObjectLiteralExpression; index: number }[] {
  const out: { id: string; object: ts.ObjectLiteralExpression; index: number }[] = [];
  const visit = (n: ts.Node) => {
    if (ts.isCallExpression(n) && ts.isPropertyAccessExpression(n.expression) && n.expression.expression.getText(root) === "vu" && (n.expression.name.text === "request" || HTTP_METHODS.includes(n.expression.name.text))) {
      const argument = requestOptions(n.arguments[n.expression.name.text === "request" ? 2 : 1]);
      if (argument && ts.isObjectLiteralExpression(argument)) {
        argument.properties.forEach((p, index) => { if (p.name && name(p.name) === "id" && ts.isPropertyAssignment(p) && name(p.initializer)) out.push({ id: name(p.initializer), object: argument, index }); });
      }
    }
    ts.forEachChild(n, visit);
  };
  visit(root);
  return out;
}
/** The request ids (`id`) written in a TypeScript file, in order. */
export function requestIds(text: string): string[] {
  return requestIdProperties(parse(text, "flow.ts")).map((found) => found.id);
}
/** Takes the request id `id` off the requests of a TypeScript file that carry it; with `keepFirst`
 *  the first of them keeps it. The text is returned as it was when nothing changes. */
export function dropRequestId(text: string, id: string, keepFirst: boolean): string {
  const found = requestIdProperties(parse(text, "flow.ts")).filter((f) => f.id === id).slice(keepFirst ? 1 : 0);
  let next = text;
  for (const cut of found.map((f) => propertyRange(text, f.object, f.index)).sort((a, b) => b.start - a.start)) next = next.slice(0, cut.start) + next.slice(cut.end);
  if (next !== text && typescriptOutline(next).diagnostics.some((d) => d.severity === "error")) throw new Error("Taking the id off would produce invalid TypeScript; edit it in the code.");
  return next;
}
const NOT_STEPS = ["flow", "fragment", "profile", "test", "file", "headerProfile"];
function assertStep(node: OutlineNode, what: string) {
  if(node.disabled==="child")throw new Error("Enable the enclosing step first.");
  if (node.path[0] !== "@ts" || node.path.length < 3 || NOT_STEPS.includes(node.kind)) throw new Error(`Only steps of a flow can be ${what}.`);
}
/** Takes a step out, with the comments written for it. Refuses when a later step uses a
 *  variable the step declares. `at` is where the step that took its place starts (the one
 *  before it when it was last, else the container). */
export function removeTypeScriptStep(current: string, expected: string, node: OutlineNode): { text: string; at: number } {
  if (current !== expected) throw new Error(STALE);
  assertStep(node, "removed");
  const root = parse(current, "flow.ts"), from = slotOf(root, node), item = from.list[from.index];
  for (const variable of declared(item)) if (from.list.slice(from.index + 1).some((later) => used(later).has(variable))) throw new Error(`This step declares \`${variable}\`, which a later step uses. Remove those steps first, or edit the code.`);
  let { start, end } = own(current, item);
  if (from.array) {
    const list = from.list, index = from.index;
    start = item.getFullStart();
    if (index < list.length - 1) end = list[index + 1].getFullStart();
    else if (list.hasTrailingComma) end = current.indexOf(",", item.end) + 1;
    else if (index > 0) { start = list[index - 1].end; end = item.end; }
    else end = item.end;
  }
  const text = current.slice(0, start) + current.slice(end);
  if (invalid(text)) throw new Error("The removal would produce invalid TypeScript.");
  const next = from.list[from.index + 1], before = from.list[from.index - 1];
  let at: number;
  if (next) at = next.getStart(root) - (end - start);
  else if (before) at = before.getStart(root);
  else { let up: ts.Node = from.parent; while (up.parent && (ts.isBlock(up) || !ts.isStatement(up))) up = up.parent; at = up.getStart(root); }
  return { text, at };
}
/** Puts a copy of a step right after it. Refuses a step that declares a variable (the copy
 *  would declare it again). */
export function duplicateTypeScriptStep(current: string, expected: string, node: OutlineNode, projectIds: string[] = []): { text: string; at: number } {
  if (current !== expected) throw new Error(STALE);
  assertStep(node, "duplicated");
  const root = parse(current, "flow.ts"), from = slotOf(root, node), item = from.list[from.index];
  const variable = declared(item)[0];
  if (variable) throw new Error(`This step declares \`${variable}\`: a copy would declare it twice. Copy it in the code.`);
  const reserved = node.kind === "request" ? new Set([...projectIds, ...requestIdProperties(root).map(r => r.id)]) : undefined;
  const indent = lineIndent(current, item.getStart(root));
  const hidden = reserved && disabledCode(item.getText(root), from.array);
  let code: string;
  if (hidden) {
    // IDs in disabled source are inside comments, outside the active syntax tree.
    const inner = parse(hidden, "flow.ts");
    const id = (node as TypeScriptNode).rec;
    if (id) reserved.add(id);
    code = disableCode(withoutRecordings(inner, hidden, inner, [], reserved), indent, from.array);
  } else code = withoutRecordings(root, current, item, [], reserved);
  let at = item.end, lead = `\n${indent}`, tail = "";
  if (from.array) {
    const comma = current.indexOf(",", item.end), nextStart = from.list[from.index + 1]?.getStart(root) ?? Infinity;
    if (comma >= 0 && comma < Math.min(nextStart, from.parent.end) && /^\s*$/.test(current.slice(item.end, comma))) { at = comma + 1; tail = ","; }
    else lead = `,\n${indent}`;
  }
  const trailing = ts.getTrailingCommentRanges(current, at);
  if (trailing?.length) at = trailing[trailing.length - 1].end;
  const text = current.slice(0, at) + lead + code + tail + current.slice(at);
  if (invalid(text)) throw new Error("The copy would produce invalid TypeScript.");
  return { text, at: at + lead.length };
}
/** The steps that can be added, as they are written in a list of statements. */
export const NEW_STEPS = ["allowBrowserError", "removeBrowserAllowance", "request", "udpSend", "udpReceive", "sseConnect", "sseReceive", "sseClose", "wsConnect", "wsSend", "wsReceive", "wsClose", "custom", "think", "transaction", "parallel", "repeat", "while", "forEach", "if", "retry", "background", "try", "chance", "stop", "log", "set", "code"] as const;
export type NewStep = (typeof NEW_STEPS)[number];
const NEW_STEP_CODE: Record<NewStep, string> = {
  allowBrowserError: `vu.allowedBrowserErrors.add({ url: "https://example.com/" });`,
  removeBrowserAllowance: `vu.allowedBrowserErrors.remove({ url: "https://example.com/" });`,
  request: `vu.get("/", { name: "New request" })`,
  sseConnect: `vu.sseConnect({ socketId: "feed", url: "http://localhost:9000/events" })`,
  sseReceive: `vu.sseReceive({ socketId: "feed" })`,
  sseClose: `vu.sseClose({ socketId: "feed" })`,
  wsConnect: `vu.wsConnect({ socketId: "session", url: "ws://localhost:9000/" })`,
  wsSend: `vu.wsSend({ socketId: "session", payload: "hello" })`,
  wsReceive: `vu.wsReceive({ socketId: "session" })`,
  wsClose: `vu.wsClose({ socketId: "session" })`,
  udpSend: `vu.udpSend({ host: "127.0.0.1", port: 9000, socketId: "session", payload: "hello", waitForResponse: false })`,
  udpReceive: `vu.udpReceive({ socketId: "session", timeout: "60s" })`,
  custom: `vu.sample("Custom sampler", 0);`,
  try: `try {\n\t\n} catch (error) {\n\tlogs.warn(String(error));\n}`,
  chance: `if (Math.random() < 0.5) {\n\t\n}`,
  stop: `vu.stop("iteration");`,
  repeat: `for (let i = 0; i < 3; i++) {\n\t\n}`,
  while: `while (vu.vars.continueLoop === "true") {\n\t\n\tvu.vars.continueLoop = "false";\n}`,
  forEach: `for (const item of ["first", "second"]) {\n\t\n\tlogs.info(item);\n}`,
  if: `if (vu.vars.enabled === "true") {\n\t\n}`,
  retry: `vu.retry({ times: 2, wait: "100ms" }, async () => {\n\t\n})`,
  background: `vu.background({ key: "poll", onIterationEnd: "stop" }, async (vu) => {\n\t\n})`,
  log: `logs.info("Iteration started");`,
  code: `void message;`,
  set: `vu.vars.example = "value";`,
  think: `vu.sleep("1s")`,
  transaction: `vu.transaction("New transaction", async () => {\n\t\n})`,
  parallel: `vu.parallel([\n\tvu.get("/", { name: "New branch" }),\n\t\n])`,
};
/** Adds a request, pause, transaction or parallel step before or after a step, or at the end
 *  of a container. In a parallel the step is a branch: a request as it is, `vu.get(…)`, and
 *  another step as a callback, `() => vu.sleep(…)`. `at` is where it
 *  starts in the new text; the node of `kind` there is the new step. */
export function addTypeScriptStep(current: string, expected: string, target: OutlineNode, kind: string, placement: "before" | "after" | "inside", requestCalls?: string[]): { text: string; at: number; cursor: number; kind: string } {
  if (current !== expected) throw new Error(STALE);
  if(target.disabled)throw new Error("Enable the step first.");
  if (isMatchKind(kind) && placement === "inside") return addMatch(current, target, kind);
  if (!(NEW_STEPS as readonly string[]).includes(kind)) throw new Error(`A ${kind} cannot be added to TypeScript. Write it in the code.`);
  if (target.path[0] !== "@ts") throw new Error("Select a TypeScript item.");
  const root = parse(current, "flow.ts");
  let to: Slot;
  try { to = placement === "inside" ? bodyOf(root, target) : slotOf(root, target); }
  catch (error) { if (error instanceof Error && error.message === UNBRACED) throw error; throw new Error(placement === "inside" ? "Steps cannot be added inside this item. Add before or after a step instead." : "A step cannot be added here: this item is part of other code. Edit the code instead."); }
  const insertAt = placement === "inside" ? to.list.length : to.index + (placement === "after" ? 1 : 0);
  const allowance = kind === "allowBrowserError" || kind === "removeBrowserAllowance";
  const templateCode = NEW_STEP_CODE[kind as NewStep];
  const code = allowance ? virtualUserAt(current, target, placement) + templateCode.slice(2) : templateCode;
  const statement = allowance || ["custom", "repeat", "while", "forEach", "if", "try", "chance", "stop", "log", "set", "code"].includes(kind);
  const container = lineIndent(current, to.parent.getStart(root)), neighbour = to.list[Math.min(insertAt, to.list.length - 1)];
  const sameLine = neighbour && current.slice(to.parent.getStart(root), neighbour.getStart(root)).indexOf("\n") < 0;
  const indent = neighbour && !sameLine ? lineIndent(current, neighbour.getStart(root)) : container + "    ";
  const wrapped = statement && to.array;
  const template = requestCalls ? requestCalls.map(call => to.array ? call : `await ${call};`).join(to.array ? ",\n" : "\n") : statement ? (wrapped ? `async () => {\n\t${code.replaceAll("\n", "\n\t")}\n}` : code)
    : !to.array ? `await ${code};` : (isStreamKind(kind) || ["request", "udpSend", "udpReceive"].includes(kind)) ? code : `() => ${code}`;
  const unit = indent.includes("\t") ? "\t" : " ".repeat(indentWidth(current));
  // An indented blank line marks the first place to type inside a new block.
  const lines = template.split("\n");
  const bodyLine = lines.findIndex(line => /^\t+$/.test(line));
  const formatted = lines.map((line, i) => i ? indent + line.replace(/^\t+/, tabs => unit.repeat(tabs.length)) : line);
  const snippet = formatted.join("\n");
  let at: number, inserted: string;
  if (insertAt < to.list.length) { at = own(current, to.list[insertAt]).start; inserted = `\n${indent}${snippet}${to.array ? "," : ""}`; }
  else if (!to.list.length) { at = to.list.pos; inserted = `\n${indent}${snippet}\n${container}`; }
  else {
    const last = to.list[to.list.length - 1];
    if (to.array && to.list.hasTrailingComma) { at = current.indexOf(",", last.end) + 1; inserted = `\n${indent}${snippet},`; }
    else { at = own(current, last).end; inserted = `${to.array ? "," : ""}\n${indent}${snippet}`; }
  }
  const text = current.slice(0, at) + inserted + current.slice(at);
  if (invalid(text)) throw new Error("The new step would produce invalid TypeScript.");
  const start = at + inserted.indexOf(snippet);
  const cursor = start + (bodyLine < 0 ? snippet.length : formatted.slice(0, bodyLine + 1).join("\n").length);
  return { text, at: start, cursor, kind: ({ while: "repeat", forEach: "repeat", set: "code", log: "code", try: "group", chance: "if", stop: "code" } as Record<string,string>)[kind] ?? kind };
}
function addMatch(text: string, target: OutlineNode, kind: MatchKind) {
  const { root, syntax } = selected(text, target);
  const call = vuCall(syntax, root);
  const options = call?.arguments[0];
  if (matchKindFor(target.kind) !== kind || !options || !ts.isObjectLiteralExpression(options))
    throw new Error(`Select a matching sampler with an options object to add a ${matchLabels[kind]}.`);
  if (kind === "udpMatch") {
    const id = value(options, "socketId");
    if ((!property(options, "socketId") && !options.properties.some(ts.isSpreadAssignment))
        || (id && ts.isStringLiteralLike(id) && !id.text.trim()))
      throw new Error("Set a socket ID on UDP Send before adding a UDP Match.");
  }
  const entry = [...options.properties].reverse().find(option =>
    ts.isSpreadAssignment(option) || (option.name && (ts.isComputedPropertyName(option.name) || name(option.name) === "on")));
  const handlers = entry && ts.isPropertyAssignment(entry) ? entry.initializer : undefined;
  if (entry && (!handlers || !ts.isArrayLiteralExpression(handlers) || !entry.name || name(entry.name) !== "on"))
    throw new Error("Edit the computed match handlers in TypeScript.");
  const array = handlers && ts.isArrayLiteralExpression(handlers) ? handlers : undefined;
  const unit = " ".repeat(indentWidth(text));
  const close = lineIndent(text, options.getStart(root));
  const listIndent = close + unit;
  const indent = listIndent + unit;
  const pattern = kind === "sseMatch" ? '{ eventName: "message" }' : '{ exact: "message" }';
  const handler = `{ match: ${pattern}, handle: async (vu, message) => {
${indent}${unit}
${indent}} }`;
  const end = (array ?? options).end - 1;
  const entries = array?.elements ?? options.properties;
  const separator = entries.length && !entries.hasTrailingComma ? "," : "";
  const tail = array ? `
${indent}${handler},
${listIndent}` : `
${listIndent}on: [
${indent}${handler},
${listIndent}],
${close}`;
  // Place a needed comma before any trailing inline comment.
  const last = entries.at(-1);
  const withComma = separator && last ? text.slice(0, last.end) + separator + text.slice(last.end) : text;
  const insertAt = end + separator.length;
  const next = withComma.slice(0, insertAt) + tail + withComma.slice(insertAt);
  if (invalid(next)) throw new Error(`The ${matchLabels[kind]} would produce invalid TypeScript.`);
  const at = insertAt + tail.indexOf(handler);
  const cursor = at + handler.indexOf("\n") + 1 + indent.length + unit.length;
  return { text: next, at, cursor, kind };
}
/** The profile property of `defineProject({ profiles: { name: { … } } })` that a node is. */
function profileAt(current: string, node: OutlineNode): { root: ts.SourceFile; item: ts.PropertyAssignment; profiles: ts.ObjectLiteralExpression } {
  const { root, syntax } = selected(current, node);
  if (node.kind !== "profile" || !ts.isPropertyAssignment(syntax) || !ts.isObjectLiteralExpression(syntax.parent)) throw new Error("Select a profile of defineProject.");
  if (!ts.isObjectLiteralExpression(syntax.initializer)) throw new Error("This profile is not written as an object. Edit the code instead.");
  return { root, item: syntax, profiles: syntax.parent };
}
const afterLineComment = (text: string, at: number): number => ts.getTrailingCommentRanges(text, at)?.at(-1)?.end ?? at;
function applyEdits(text: string, edits: { start: number; end: number; text: string }[]): string {
  // Edits at one place end up in the text in the order they were given in.
  return edits.map((edit, i) => ({ edit, i })).sort((a, b) => b.edit.start - a.edit.start || b.i - a.i).reduce((out, { edit }) => out.slice(0, edit.start) + edit.text + out.slice(edit.end), text);
}
/** Marks one profile `default: true`, as the first property, and takes the mark off the others. */
export function setDefaultTypeScriptProfile(current: string, expected: string, node: OutlineNode): string {
  if (current !== expected) throw new Error(STALE);
  const { root, item, profiles } = profileAt(current, node);
  const edits: { start: number; end: number; text: string }[] = [];
  for (const p of profiles.properties) {
    const mark = defaultOf(p), object = ts.isPropertyAssignment(p) && ts.isObjectLiteralExpression(p.initializer) ? p.initializer : undefined;
    if (!object) continue;
    if (p !== item) {
      if (mark && defaultMark(p)) { const range = propertyRange(current, object, object.properties.indexOf(mark)); edits.push({ start: range.start, end: range.end, text: "" }); }
    } else if (mark) {
      if (!defaultMark(p)) edits.push({ start: mark.initializer.getStart(root), end: mark.initializer.end, text: "true" });
    } else if (!object.properties.length) {
      edits.push(/^\{\s*\}$/.test(object.getText(root)) ? { start: object.getStart(root), end: object.end, text: "{ default: true }" } : { start: object.getStart(root) + 1, end: object.getStart(root) + 1, text: " default: true," });
    } else {
      const first = object.properties[0], multiline = current.slice(object.getStart(root), first.getStart(root)).includes("\n");
      const at = multiline ? afterLineComment(current, first.getFullStart()) : first.getStart(root);
      edits.push({ start: at, end: at, text: multiline ? `\n${lineIndent(current, first.getStart(root))}default: true,` : "default: true, " });
    }
  }
  if (!edits.length) return current;
  const text = applyEdits(current, edits);
  if (invalid(text)) throw new Error("The edit would produce invalid TypeScript.");
  return text;
}
/** Puts a copy of a profile after it as `name-copy` (`name-copy-2`, … when taken). The copy is
 *  never the default profile. `at` is where the copy starts in the new text. */
export function duplicateTypeScriptProfile(current: string, expected: string, node: OutlineNode): { text: string; at: number } {
  if (current !== expected) throw new Error(STALE);
  const { root, item, profiles } = profileAt(current, node), key = name(item.name);
  if (!key) throw new Error("The name of this profile is computed. Copy it in the code.");
  const taken = new Set(profiles.properties.map((p) => p.name && name(p.name)));
  let copy = `${key}-copy`, number = 1;
  while (taken.has(copy)) copy = `${key}-copy-${++number}`;
  const object = item.initializer as ts.ObjectLiteralExpression, mark = defaultOf(item), base = object.getStart(root);
  const range = mark ? propertyRange(current, object, object.properties.indexOf(mark)) : null;
  const rest = range ? current.slice(base, range.start) + current.slice(range.end, object.end) : object.getText(root), value = /^\{\s*\}$/.test(rest) ? "{}" : rest;
  const written = `${/^[A-Za-z_$][\w$]*$/.test(copy) ? copy : JSON.stringify(copy)}: ${value}`;
  const index = profiles.properties.indexOf(item), last = index === profiles.properties.length - 1, comma = current.indexOf(",", item.end);
  const hasComma = comma >= 0 && comma < (last ? profiles.end : profiles.properties[index + 1].getStart(root));
  const sep = profiles.getText(root).includes("\n") ? `\n${lineIndent(current, item.getStart(root))}` : " ";
  const end = propertyRange(current, profiles, index).end;
  const edits = hasComma ? [{ start: end, end, text: `${sep}${written},` }] : [{ start: item.end, end: item.end, text: "," }, { start: end, end, text: `${sep}${written}` }];
  const text = applyEdits(current, edits);
  if (invalid(text)) throw new Error("The copy would produce invalid TypeScript.");
  return { text, at: end + (hasComma ? 0 : 1) + sep.length };
}

/** The names the recorder keeps for itself when it names a function. */
export const RESERVED = ["break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete", "do", "else", "enum", "export", "extends", "false", "finally", "for", "function", "if", "import", "in", "instanceof", "new", "null", "return", "super", "switch", "this", "throw", "true", "try", "typeof", "var", "void", "while", "with", "let", "static", "yield", "await", "async", "flow", "defineProject", "vu", "state", "variable", "State"];
/** `Check out` → `checkOut`, as the recorder names a shared transaction's function. */
export function camelCase(label: string): string {
  let out = "", upper = false;
  for (const c of label) {
    if (!/[A-Za-z0-9_$]/.test(c)) { upper = true; continue; }
    if (!out && /\d/.test(c)) out = "_";
    out += !out ? c.toLowerCase() : upper ? c.toUpperCase() : c;
    upper = false;
  }
  return out || "transaction";
}
/** Moves `await vu.transaction("Login", async () => { … });` of a flow into a function of its
 *  own, written as the recorder writes a shared transaction: `async function login(vu: VU)`
 *  right before the flow's statement, and `await login(vu);` in the transaction's place.
 *  Refuses a transaction that uses a variable the flow declares outside it. `at` is where the
 *  call starts in the new text. */
export function extractTypeScriptTransaction(current: string, expected: string, node: OutlineNode, destination?: string): { text: string; at: number; name:string } {
  if (current !== expected) throw new Error(STALE);
  if (node.kind !== "transaction" || node.path[0] !== "@ts") throw new Error("Only a transaction of a flow can be extracted.");
  const root = parse(current, "flow.ts"), from = slotOf(root, node), item = from.list[from.index];
  if (from.array) throw new Error("A transaction in a parallel branch cannot be extracted. Edit the code instead.");
  const call = ts.isExpressionStatement(item) && ts.isAwaitExpression(item.expression) ? callOf(item) : undefined, body = call?.arguments[1];
  if (!call || !ts.isPropertyAccessExpression(call.expression) || call.expression.name.text !== "transaction" || !ts.isIdentifier(call.expression.expression) || call.arguments.length > 3 || !(body && (ts.isArrowFunction(body) || ts.isFunctionExpression(body)))) throw new Error("Only `await vu.transaction(\"…\", async () => { … });` can be extracted.");
  let flowFn: ts.ArrowFunction | ts.FunctionExpression | undefined;
  for (let up: ts.Node | undefined = item.parent; up && !flowFn; up = up.parent) {
    if ((ts.isArrowFunction(up) || ts.isFunctionExpression(up)) && ts.isCallExpression(up.parent) && ts.isIdentifier(up.parent.expression) && up.parent.expression.text === "flow" && up.parent.arguments[1] === up) flowFn = up;
  }
  if (!flowFn) throw new Error("Only a transaction inside a flow can be extracted.");
  const param = flowFn.parameters[0]?.name, receiver = call.expression.expression.text;
  if (!param || !ts.isIdentifier(param) || param.text !== receiver) throw new Error(`The transaction is not called on the flow's parameter${param && ts.isIdentifier(param) ? ` \`${param.text}\`` : ""}. Edit the code instead.`);
  // Names the flow declares outside the transaction: the function would not see them.
  const outside: string[] = [];
  const collect = (n: ts.Node) => {
    if (n === item) return;
    if (ts.isVariableDeclaration(n) || ts.isParameter(n)) bound(n.name, outside);
    else if ((ts.isFunctionDeclaration(n) || ts.isClassDeclaration(n)) && n.name) outside.push(n.name.text);
    ts.forEachChild(n, collect);
  };
  collect(flowFn.body);
  const uses = used(item), hit = outside.find((n) => uses.has(n));
  if (hit) throw new Error(`The transaction uses \`${hit}\`, which the flow declares outside it. Pass it in by editing the code.`);
  // The function's name: unique among the file's names and those of the flow.
  const taken = new Set([...RESERVED, ...outside]);
  const destinationStatements = destination ? parse(destination, "functions.ts").statements : [];
  for (const s of [...root.statements, ...destinationStatements]) {
    declared(s).forEach((n) => taken.add(n));
    if ((ts.isInterfaceDeclaration(s) || ts.isTypeAliasDeclaration(s) || ts.isEnumDeclaration(s)) && s.name) taken.add(s.name.text);
    const clause = ts.isImportDeclaration(s) ? s.importClause : undefined, bindings = clause?.namedBindings;
    if (clause?.name) taken.add(clause.name.text);
    if (bindings && ts.isNamespaceImport(bindings)) taken.add(bindings.name.text);
    if (bindings && ts.isNamedImports(bindings)) bindings.elements.forEach((e) => taken.add(e.name.text));
  }
  const label = ts.isStringLiteralLike(call.arguments[0]) ? call.arguments[0].text : "", base = camelCase(label);
  let fn = base, number = 1;
  while (taken.has(fn)) fn = `${base}${++number}`;
  // `VU` comes from the `breaktest` import, as the recorder writes it.
  const imports = root.statements.filter(ts.isImportDeclaration).filter((s) => ts.isStringLiteral(s.moduleSpecifier) && s.moduleSpecifier.text === "breaktest");
  const named = imports.flatMap((s) => s.importClause?.namedBindings && ts.isNamedImports(s.importClause.namedBindings) ? [{ declaration: s, imports: s.importClause.namedBindings }] : []);
  const existing = named.flatMap((n) => n.imports.elements).find((e) => (e.propertyName ?? e.name).text === "VU");
  const typeName = existing?.name.text ?? "VU";
  if (!existing && taken.has("VU")) throw new Error("`VU` is already a name in this file, so it cannot be imported for the new function.");
  const edits: { start: number; end: number; text: string }[] = [];
  const start = item.getStart(root), top = (() => { let up: ts.Node = item; while (up.parent !== root) up = up.parent; return up; })();
  const lead = lineIndent(current, start), code = reindent(lead + current.slice(start, item.end), "    ", item);
  if (!existing) {
    const target = named.find((n) => n.imports.elements.length);
    if (target) {
      const elements = target.imports.elements, tail = elements[elements.length - 1], word = target.declaration.importClause!.isTypeOnly ? "VU" : "type VU";
      if (elements.hasTrailingComma) {
        const place = current.indexOf(",", tail.end) + 1, multiline = current.slice(target.imports.getStart(root), tail.getStart(root)).includes("\n");
        edits.push({ start: place, end: place, text: multiline ? `\n${lineIndent(current, tail.getStart(root))}${word},` : ` ${word},` });
      } else edits.push({ start: tail.end, end: tail.end, text: `, ${word}` });
    } else {
      const lastImport = root.statements.filter(ts.isImportDeclaration).at(-1), place = lastImport ? afterLineComment(current, lastImport.end) : 0;
      edits.push({ start: place, end: place, text: lastImport ? '\nimport type { VU } from "breaktest";' : 'import type { VU } from "breaktest";\n' });
    }
  }
  const at = afterLineComment(current, top.getFullStart()), first = at > 0;
  edits.push({ start: at, end: at, text: `${first ? "\n\n" : ""}async function ${fn}(${receiver}: ${typeName}) {\n${code}\n}${first ? "" : "\n\n"}` });
  const shift = edits.reduce((sum, edit) => edit.start <= start ? sum + edit.text.length : sum, 0);
  edits.push({ start, end: item.end, text: `await ${fn}(${receiver});` });
  const text = applyEdits(current, edits);
  if (invalid(text)) throw new Error("The extraction would produce invalid TypeScript.");
  return { text, at: start + shift, name:fn };
}

/** The node that starts first at or after a place in the text, in any kind: the step that
 *  took the place of a removed one. */
export function nodeNear(outline: OutlineNode[], file: string, at: number): OutlineNode | null {
  let best: TypeScriptNode | null = null;
  const visit = (nodes: OutlineNode[]) => { for (const node of nodes) { const n = node as TypeScriptNode; if ((n.file ?? "") === file && n.path[0] === "@ts" && !n.path.includes("@caller") && n.kind !== "file" && n.source?.start >= at && (!best || n.source.start < best.source.start)) best = n; visit(n.children); } };
  visit(outline);
  return best;
}

/** Runtime sourcePath: @ts, module, UTF-8 start/end offsets, source SHA-256. */
export async function locateTypeScriptCall(text: string, sourcePath: string[]): Promise<OutlineNode | null> {
  if (sourcePath[0] !== "@ts" || sourcePath.length < 5) return null;
  const digest = Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text))), byte => byte.toString(16).padStart(2,"0")).join("");
  if (digest !== sourcePath[4]) return null;
  const bytes = new TextEncoder().encode(text), startByte=Number(sourcePath[2]), endByte=Number(sourcePath[3]);
  if (!Number.isInteger(startByte) || !Number.isInteger(endByte) || startByte<0 || endByte>bytes.length || endByte<startByte) return null;
  const decoder=new TextDecoder(), start=decoder.decode(bytes.slice(0,startByte)).length, end=decoder.decode(bytes.slice(0,endByte)).length;
  const candidates:TypeScriptNode[]=[];
  function visit(nodes:OutlineNode[]){for(const node of nodes){const n=node as TypeScriptNode;if(n.source.start<=start&&n.source.end>=end)candidates.push(n);visit(n.children);}}
  visit(typescriptOutline(text,sourcePath[1]).outline);
  return candidates.sort((a,b)=>(a.source.end-a.source.start)-(b.source.end-b.source.start))[0]??null;
}

/** What is wrong with the `url` of a browser error rule, or "". The engine checks patterns with
 *  the parser of `browser.block` (bt-plan's url_pattern.rs) when the rule is added; this catches
 *  what is plainly wrong as it is typed. */
export function browserAllowanceUrlProblem(input: string): string {
  const text = input.trim();
  if (!text) return "Enter a URL or a URL pattern such as api.example.com/v1/**.";
  const url = !text.includes("*") && URL.canParse(text) ? new URL(text) : null;
  if (url && ["http:", "https:"].includes(url.protocol)) return url.hash ? "Leave out the fragment (#…): requests are matched without it." : "";
  if (url && text.includes("://")) return `${url.protocol} is not HTTP. Enter an HTTP URL or a URL pattern.`;
  if (/[\s#{}"<>`\\]/.test(text)) return "A URL pattern cannot contain spaces, #, {, }, quotes, < > or \\.";
  if (text.includes("***")) return "Use * within a path segment or ** across segments, not ***.";
  return "";
}

/** Register a browser rule immediately before a statement, preserving its leading comments. */
export function insertBrowserAllowance(text: string, target: OutlineNode, url: string, status?: number): string {
  const {root, syntax} = selected(text, target);
  const slot = slotOf(root, target);
  if (slot.array || target.disabled) throw new Error("Choose an enabled statement inside the flow or branch.");
  const call = callOf(syntax);
  const receiver = call && ts.isPropertyAccessExpression(call.expression) && call.expression.name.text === "transaction"
    && ts.isIdentifier(call.expression.expression) ? call.expression.expression.text : virtualUserAt(text, target, "before");
  const rule = status === undefined ? `url: ${JSON.stringify(url)}` : `url: ${JSON.stringify(url)}, status: ${status}`;
  const statement = `${receiver}.allowedBrowserErrors.add({ ${rule} });`;
  const previous = slot.list[slot.index - 1];
  if (previous?.getText(root) === statement) return text;
  const item = slot.list[slot.index];
  const at = own(text, item).start;
  const indent = lineIndent(text, item.getStart(root));
  const newline = text.includes("\r\n") ? "\r\n" : "\n";
  const suffix = text.slice(at);
  return text.slice(0, at) + newline + indent + statement + (/^[ \t]*[\r\n]/.test(suffix) ? "" : newline + indent) + suffix;
}

export function addTypeScriptResponseRule(text:string, expected:string, node:OutlineNode, addition:import('./response-actions.ts').RequestAddition):{text:string;message:string;name?:string} {
  if(text!==expected)throw new Error('The file changed since this form opened. Reload before editing.');
  const {root,syntax}=selected(text,node),call=vuCall(syntax,root);
  if(!call||!ts.isPropertyAccessExpression(call.expression))throw new Error('Select a structured request.');
  const options=requestOptions(call.arguments[call.expression.name.text==='request'?2:1]);
  const key=addition.kind==='assert'?'check':'extract',current=value(options,key);
  if(options && !ts.isObjectLiteralExpression(options))throw new Error("Computed options must be edited as code.");
  if(options && options.properties.some(p=>p.name && ts.isComputedPropertyName(p.name)))throw new Error("Computed option names must be edited as code.");
  const quote=call.arguments[call.expression.name.text==="request"?1:0]?.getText(root).startsWith("'") ? "'" : '"';
  const string=(s:string)=>quote==="'"?"'"+JSON.stringify(s).slice(1,-1).replace(/'/g,"\\'")+"'":JSON.stringify(s);
  const field=(s:string)=>/^[A-Za-z_$][\w$]*$/.test(s)?s:string(s);
  function literal(v:unknown):string {
    if(typeof v==="string")return string(v);
    if(Array.isArray(v))return "["+v.map(literal).join(", ")+"]";
    if(v && typeof v==="object")return "{ "+Object.entries(v).map(([k,x])=>field(k)+": "+literal(x)).join(", ")+" }";
    return JSON.stringify(v);
  }
  function append(object:ts.ObjectLiteralExpression|ts.ArrayLiteralExpression,entry:string){
    const items=ts.isObjectLiteralExpression(object)?object.properties:object.elements;
    const last=items.at(-1),start=object.getStart(root);
    const at=last?.end??start+1;
    const sep=object.getText(root).includes("\n")?"\n"+lineIndent(text,last?.getStart(root)??start):" ";
    return text.slice(start,at)+(last?",":"")+sep+entry+text.slice(at,object.end);
  }
  const p=options && property(options,key);
  if(p && (!ts.isPropertyAssignment(p)||options!.properties.slice(options!.properties.indexOf(p)+1).some(ts.isSpreadAssignment)))throw new Error("This option may be overridden by code.");
  let expression=literal(addition.value);
  let extractorName: string | undefined;
  if(addition.kind==="assert"){
    if(current && ts.isArrayLiteralExpression(current))expression=append(current,expression);
    else if(current && ts.isObjectLiteralExpression(current))expression="["+current.getText(root)+", "+expression+"]";
    else if(current)throw new Error("Computed checks must be edited as code.");
  }else{
    if(current && !ts.isObjectLiteralExpression(current))throw new Error("Computed extractors must be edited as code.");
    let chosen=addition.name;
    if(current){let i=2;while(property(current,chosen))chosen=addition.name+i++;}
    extractorName=chosen;
    const entry=field(chosen)+": "+expression;
    expression=current?append(current,entry):"{ "+entry+" }";
  }
  let next:string;
  if(current)next=text.slice(0,current.getStart(root))+expression+text.slice(current.end);
  else if(options)next=text.slice(0,options.getStart(root))+append(options,key+": "+expression)+text.slice(options.end);
  else{
    const at=call.arguments.at(-1)?.end;
    if(!at)throw new Error("The request needs a URL.");
    next=text.slice(0,at)+", { "+key+": "+expression+" }"+text.slice(at);
  }
  if(invalid(next))throw new Error("This edit would produce invalid TypeScript.");
  return {text:next,message:"Added "+addition.label,name:extractorName};
}

type ControlField={name:string; value:string; from:number; to:number; type:"code"|"number"|"string"|"boolean"; choices?:string[]; add?:string; suffix?:string; optional?:boolean};
export function controlFields(text:string,node:OutlineNode):ControlField[]{
  if (!node.disabled && (node.kind === "allowBrowserError" || node.kind === "removeBrowserAllowance")) {
    const {root, syntax} = selected(text, node);
    const arg = callOf(syntax)?.arguments[0];
    if (arg && ts.isIdentifier(arg)) return [{ name:"Rule reference", type:"code", value:arg.text, from:arg.getStart(root), to:arg.end }];
    if (!arg || !ts.isObjectLiteralExpression(arg) || arg.properties.some(p => !ts.isPropertyAssignment(p)
      || !["url","method","status","networkError"].includes(name(p.name))
      || !(ts.isStringLiteralLike(p.initializer) || ts.isNumericLiteral(p.initializer)))) return [];
    const fields: ControlField[] = [];
    for (const key of ["url","method","status","networkError"]) {
      if ((key === "status" && value(arg, "networkError")) || (key === "networkError" && value(arg, "status"))) continue;
      const val = value(arg, key), last = arg.properties.at(-1), at = last?.end ?? arg.getStart(root) + 1;
      fields.push({ name:key, type:key === "status" ? "number" : "string", optional:key !== "url",
        value:val && (ts.isStringLiteralLike(val) || ts.isNumericLiteral(val)) ? val.text : "",
        from:val?.getStart(root) ?? at, to:val?.end ?? at, add:val ? undefined : (last ? ", " : "") + key + ": " });
    }
    return fields;
  }
  if(node.disabled || !["transaction","custom","retry","background","if","repeat"].includes(node.kind))return [];
  const {root,syntax}=selected(text,node);
  if (ts.isForStatement(syntax)) {
    const loop = countedLoop(syntax, root);
    if (!loop) return [];
    const fields:ControlField[] = [
      {name:"Repetition",type:"string",value:loop.count ? "Counted" : "Unlimited",choices:["Counted","Unlimited"],from:loop.conditionStart,to:loop.conditionEnd},
    ];
    if (loop.count) fields.push({name:"Loop count",type:"number",value:String(Number(loop.count.getText(root).replaceAll("_",""))),from:loop.count.getStart(root),to:loop.count.end});
    fields.push({name:"Index variable",type:"string",value:loop.variable.text,from:loop.variable.getStart(root),to:loop.variable.end});
    return fields;
  }
  if (ts.isIfStatement(syntax) || ts.isWhileStatement(syntax)) {
    const tokens=syntax.getChildren(root),from=tokens.find(n=>n.kind===ts.SyntaxKind.OpenParenToken)!.end,to=tokens.find(n=>n.kind===ts.SyntaxKind.CloseParenToken)!.getStart(root);
    const value=text.slice(from,to);
    return value.includes("\n")?[]:[{name:ts.isIfStatement(syntax)||ts.isWhileStatement(syntax)?"Condition":"Loop header",value,from,to,type:"code"}];
  }
  const call=vuCall(syntax,root), arg=call?.arguments[0];
  if(!arg)return [];
  if (node.kind === "custom" && call) {
    const [, duration, third, fourth] = call.arguments;
    const hasFlag = third && ["true","false","undefined"].includes(third.getText(root));
    const details = hasFlag ? fourth : third;
    const options = details && ts.isObjectLiteralExpression(details) ? details : undefined;
    const legacyTime = !hasFlag && third && ts.isNumericLiteral(third) ? third : undefined;
    if (call.arguments.length > 4 || (!hasFlag && fourth) || !ts.isStringLiteralLike(arg)
        || !duration || !ts.isNumericLiteral(duration) || (details && !options && !legacyTime)) return [];
    if (options?.properties.some(p => !ts.isPropertyAssignment(p) || ts.isComputedPropertyName(p.name))
        || (options && property(options, "successful"))) return [];

    const flagStart = third?.getStart(root) ?? duration.end;
    const fields: ControlField[] = [
      { name: "Name", type: "string", value: arg.text, from: arg.getStart(root), to: arg.end },
      { name: "Response time (ms)", type: "number", value: duration.text, from: duration.getStart(root), to: duration.end },
      { name: "Successful", type: "boolean", optional:true, choices:["","true","false"],
        value: hasFlag && third.getText(root) !== "undefined" ? third.getText(root) : "",
        from: flagStart, to: hasFlag || legacyTime ? third!.end : flagStart,
        add: third ? undefined : ", ",
        suffix: legacyTime ? ", { timestamp: " + legacyTime.getText(root) + " }" : !hasFlag && options ? ", " : undefined },
    ];
    for (const [key, label, type] of [
      ["timestamp","Timestamp (Unix ms)","number"], ["status","Status code","number"],
      ["error","Error message","string"], ["latencyMs","Latency (ms)","number"],
      ["connectMs","Connect time (ms)","number"], ["sentBytes","Sent bytes","number"],
      ["receivedBytes","Received bytes","number"],
    ] as const) {
      const val = options ? value(options,key) : key === "timestamp" ? legacyTime : undefined;
      const raw = val?.getText(root);
      if (val && raw !== "undefined" && !(type === "number" ? ts.isNumericLiteral(val) : ts.isStringLiteralLike(val))) return [];
      const last = options?.properties.at(-1);
      const at = options ? last?.end ?? options.getStart(root)+1 : legacyTime?.getStart(root) ?? third?.end ?? duration.end;
      const field: ControlField = {name:label, type, optional:true, value: !val || raw === "undefined" ? ""
        : ts.isStringLiteralLike(val) ? val.text : raw!, from:val?.getStart(root) ?? at, to:val?.end ?? at};
      if (!val && options) field.add = (last ? ", " : " ") + key + ": ";
      else if (!val) {
        field.to = legacyTime?.end ?? at;
        field.add = (legacyTime ? "{ timestamp: " + legacyTime.getText(root) + ", " : ", { ") + key + ": ";
        field.suffix = " }";
      }
      fields.push(field);
    }
    return fields;
  }
  if(node.kind==="transaction")return ts.isStringLiteralLike(arg)?[{name:"Name",value:arg.text,from:arg.getStart(root),to:arg.end,type:"string"}]:[];
  const fields:ControlField[]=[];
  const options=arg;
  if (!ts.isObjectLiteralExpression(options) || options.properties.some(p=>!ts.isPropertyAssignment(p)||ts.isComputedPropertyName(p.name))) return [];
  for(const key of node.kind==="retry"?["times","wait","backoff","report"]:["key","ifRunning","onError","onIterationEnd","onTestEnd"]){
    const val=value(options,key),type=["times","backoff"].includes(key)?"number":"string";
    if(val && !(type==="number"?ts.isNumericLiteral(val):ts.isStringLiteralLike(val)))return [];
    const last=options.properties.at(-1),at=last?.end??options.getStart(root)+1;
    const choices=key==="ifRunning"?["skip","restart","wait"]:key==="onIterationEnd"?["stop","cancel","wait","keep"]:key==="onTestEnd"?["stop","cancel"]:key==="onError"?["continue","stop","endIteration","endIterationNow"]:key==="report"?["all","last"]:undefined;
    fields.push({name:key,choices,type,value:val?(val as ts.StringLiteral|ts.NumericLiteral).text:"",from:val?.getStart(root)??at,to:val?.end??at,add:val?undefined:(last?", ":" ")+key+": "});
  }
  return fields;
}
export function editControlField(text:string,node:OutlineNode,name:string,input:string){
  const f=controlFields(text,node).find(f=>f.name===name);
  if(!f||/[\r\n]/.test(input))throw new Error("Select a one-line control field.");
  if(f.choices&&!f.choices.includes(input))throw new Error("Choose "+f.choices.join(", ")+".");
  if (node.kind === "repeat" && ["Repetition","Index variable","Loop count"].includes(name)) {
    const {root,syntax} = selected(text,node);
    if (!ts.isForStatement(syntax)) throw new Error("Select a counted loop.");
    const loop = countedLoop(syntax,root)!;
    if (input === f.value) return text;
    if (name === "Index variable") return renameLoopVariable(text,syntax,loop.variable,input);
    let replacement = input;
    if (name === "Repetition") replacement = input === "Unlimited" ? "" : " " + loop.variable.text + " < 1";
    else if (!/^\d+$/.test(input) || !Number.isSafeInteger(Number(input))) throw new Error("Enter a nonnegative whole loop count.");
    else replacement = String(Number(input));
    return text.slice(0,f.from) + replacement + text.slice(f.to);
  }
  if (node.kind === "allowBrowserError" || node.kind === "removeBrowserAllowance") {
    if (!input.trim() && f.optional) {
      if (f.add !== undefined) return text;
      const arg = callOf(selected(text,node).syntax)?.arguments[0];
      if (!arg || !ts.isObjectLiteralExpression(arg)) throw new Error("Choose a literal rule.");
      const index = arg.properties.indexOf(property(arg, name)!);
      const range = propertyRange(text, arg, index);
      return text.slice(0,range.start) + text.slice(range.end);
    }
    if (name === "url") {
      const problem = browserAllowanceUrlProblem(input);
      if (problem) throw new Error(problem);
    }
    if (name === "status" && !/^[45][0-9]{2}$/.test(input)) throw new Error("Enter a status from 400 to 599.");
    if (name === "networkError" && !/^net::ERR_[A-Z0-9_]+$/.test(input)) throw new Error("Enter a Chromium network error such as net::ERR_CONNECTION_RESET.");
  }
  if (node.kind === "custom") {
    if (name === "Name" && !input.trim()) throw new Error("Enter a metric name.");
    if (f.optional && !input.trim()) return !f.value ? text : text.slice(0,f.from) + "undefined" + text.slice(f.to);
    if (f.type === "number") {
      const timestamp = name === "Timestamp (Unix ms)";
      if (name === "Status code" && (!Number.isInteger(Number(input)) || Number(input)<100 || Number(input)>599)) throw new Error("Enter a status between 100 and 599.");
      if (name.endsWith(" bytes") && !Number.isInteger(Number(input))) throw new Error("Enter whole bytes.");
      const n = Number(input);
      if (!input.trim() || !Number.isFinite(n) || n < 0 ||
          (timestamp ? !Number.isInteger(n) || n > 8640000000000000 : n > 2147483647)) throw new Error("Enter a valid " + name.toLowerCase() + ".");
      input = String(n);
    }
  }
  if (node.kind !== "custom" && f.type === "number") {
    const n = Number(input);
    if (!input.trim() || !Number.isFinite(n)) throw new Error("Enter a number.");
    if (name === "times" && (!Number.isSafeInteger(n) || n < 0)) throw new Error("Enter a nonnegative whole number of retries.");
    if (name === "backoff" && n < 1) throw new Error("Enter a backoff multiplier of at least 1.");
    input = String(n);
  }
  const quote=text[f.from]==="'"?"'":'"';
  const code=f.type==="string"?quote==="'"?"'"+JSON.stringify(input).slice(1,-1).replace(/'/g,"\\'")+"'":JSON.stringify(input):input;
  const next=text.slice(0,f.from)+(f.add??"")+code+(f.suffix??"")+text.slice(f.to);
  if(invalid(next))throw new Error("Invalid TypeScript in "+name+".");
  if(f.type==="code"){
    const updated=typescriptOutline(next).outline;
    function find(nodes:OutlineNode[]):OutlineNode|undefined{
      for(const candidate of nodes){
        if(candidate.path.join("/")===node.path.join("/"))return candidate;
        const child=find(candidate.children);
        if(child)return child;
      }
    }
    const row=find(updated);
    if(!row||!controlFields(next,row).some(field=>field.name===name && field.value===input))throw new Error("Enter only the condition or loop header.");
  }
  return next;
}

function rewriteConfig(text: string) {
  const root = parse(text, "breaktest.config.ts");
  const expr = root.statements.find(ts.isExportAssignment)?.expression;
  const project = expr && ts.isCallExpression(expr) && name(expr.expression) === "defineProject" && expr.arguments[0];
  if (!project || !ts.isObjectLiteralExpression(project)) throw new Error("Add samplerNameRewrites to defineProject in the code editor.");
  const key = "samplerNameRewrites";
  const prop = property(project, key);
  const array = value(project, key);
  if (prop && (!array || !ts.isArrayLiteralExpression(array)) || project.properties.some(p => p.name && ts.isComputedPropertyName(p.name))) {
    throw new Error("Edit the computed samplerNameRewrites configuration in the code editor.");
  }
  if (project.properties.some(ts.isSpreadAssignment)) throw new Error("Edit samplerNameRewrites in the code editor when the configuration uses spreads.");
  return { root, project, key, prop, array };
}

/** Source ranges keep literal edits local, including comments and other rules. */
export function samplerRewriteRows(text: string) {
  const {root, array} = rewriteConfig(text);
  if (!array || !ts.isArrayLiteralExpression(array)) return [];
  return array.elements.map(element => {
    const pattern = value(element, "pattern"), replacement = value(element, "replacement");
    if (!ts.isObjectLiteralExpression(element) || element.properties.length !== 2 ||
        !pattern || !replacement || !ts.isStringLiteralLike(pattern) || !ts.isStringLiteralLike(replacement)) return null;
    const scanner = ts.createScanner(ts.ScriptTarget.Latest, true, ts.LanguageVariant.Standard, text, undefined, element.end);
    const end = scanner.scan() === ts.SyntaxKind.CommaToken ? scanner.getTextPos() : element.end;
    return { pattern: pattern.text, replacement: replacement.text, start: element.getStart(root), end,
      fields: { pattern: [pattern.getStart(root), pattern.end], replacement: [replacement.getStart(root), replacement.end] } };
  });
}

export function changeSamplerRewrite(text: string, index: number, rule: { pattern: string; replacement: string } | null) {
  const row = samplerRewriteRows(text)[index];
  if (!row) throw new Error("Edit this computed sampler rewrite in the code editor.");
  if (!rule) return text.slice(0, row.start) + text.slice(row.end);
  for (const key of (["pattern", "replacement"] as const).slice().sort((a,b) => row.fields[b][0] - row.fields[a][0])) {
    if (row[key] === rule[key]) continue;
    const [start, end] = row.fields[key];
    text = text.slice(0,start) + JSON.stringify(rule[key]) + text.slice(end);
  }
  return text;
}

/** Append in declaration order. Leave computed configuration to the code editor. */
export function insertSamplerRewrite(text: string, pattern: string, replacement: string): string {
  const {root, project, key, prop, array} = rewriteConfig(text);
  const rule = `{ pattern: ${JSON.stringify(pattern)}, replacement: ${JSON.stringify(replacement)} }`;
  const hasArray = array && ts.isArrayLiteralExpression(array);
  if (hasArray && array.elements.some(e => {
    const match = value(e, "pattern"), sub = value(e, "replacement");
    return match && ts.isStringLiteralLike(match) && match.text === pattern && sub && ts.isStringLiteralLike(sub) && sub.text === replacement;
  })) return text;

  const container = hasArray ? array : project;
  const items = hasArray ? array.elements : project.properties;
  const last = items.at(-1);
  const close = container.end - 1;
  const newline = text.includes("\r\n") ? "\r\n" : "\n";
  const lineStart = text.lastIndexOf("\n", close - 1) + 1;
  const multiline = /^[ \t]*$/.test(text.slice(lineStart, close));
  const insertAt = multiline ? lineStart : close;
  const indent = last ? lineIndent(text, last.getStart(root)) : lineIndent(text, close) + "  ";
  const propertyIndent = prop ? lineIndent(text, prop.getStart(root)) : indent;
  const unit = propertyIndent.includes("\t") ? "\t" : " ".repeat(indentWidth(text));
  const ruleIndent = propertyIndent + unit;
  const entry = hasArray ? rule : `${key}: [${newline}${ruleIndent}${rule},${newline}${propertyIndent}]`;
  const insertion = hasArray
    ? (multiline ? "" : newline) + ruleIndent + entry + "," + newline + (multiline ? "" : propertyIndent)
    : multiline ? indent + entry + "," + newline : " " + entry + (items.hasTrailingComma ? "," : "") + " ";
  let before = text.slice(0, insertAt);
  if (last && !items.hasTrailingComma) before = text.slice(0, last.end) + "," + text.slice(last.end, insertAt);
  // Split existing inline entries, working backwards so the source offsets stay valid.
  if (hasArray) {
    for (const element of [...array.elements].reverse()) {
      const start = element.getStart(root);
      const line = text.lastIndexOf("\n", start - 1) + 1;
      if (!text.slice(line, start).trim()) continue;
      before = before.slice(0, start).replace(/[ \t]+$/, "") + newline + ruleIndent + before.slice(start);
    }
  }
  const next = before + insertion + text.slice(insertAt);
  if (invalid(next)) throw new Error("The project configuration could not be edited.");
  return next;
}
