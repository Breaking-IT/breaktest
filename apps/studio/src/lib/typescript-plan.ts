/** Structural TypeScript editing. Never evaluates the file or rewrites unsupported code. */
import ts from "typescript";
import type { Checked, OutlineNode } from "./backend.ts";

export type SourceSpan = { start: number; end: number; revision: string };
export type TypeScriptNode = OutlineNode & { source: SourceSpan; rec?: string };
export const isTypeScript = (file: string) => /\.[cm]?[jt]s$/.test(file);
export function sourceRevision(text: string): string {
  let a = 2166136261;
  for (let i = 0; i < text.length; i++) a = Math.imul(a ^ text.charCodeAt(i), 16777619);
  return `${text.length}:${(a >>> 0).toString(16)}`;
}
function parse(text: string, file: string) { return ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS); }
function name(node: ts.PropertyName | ts.Expression | undefined): string {
  return node && (ts.isIdentifier(node) || ts.isStringLiteralLike(node) || ts.isNumericLiteral(node)) ? node.text : "";
}
function property(object: ts.Node | undefined, key: string): ts.ObjectLiteralElementLike | undefined {
  return object && ts.isObjectLiteralExpression(object) ? object.properties.find(p => p.name && name(p.name) === key) : undefined;
}
function value(object: ts.Node | undefined, key: string): ts.Expression | undefined {
  const p = property(object, key); return p && ts.isPropertyAssignment(p) ? p.initializer : undefined;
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
function callback(node: ts.Node | undefined): ts.ConciseBody | undefined {
  return node && (ts.isArrowFunction(node) || ts.isFunctionExpression(node)) ? node.body : undefined;
}
export function typescriptOutline(text: string, file = "flow.ts"): Checked {
  const root = parse(text, file), revision = sourceRevision(text);
  const make = (node: ts.Node, kind: string, label: string, children: OutlineNode[] = [], detail = ""): TypeScriptNode => {
    const start = node.getStart(root), end = node.end;
    return { kind, label, detail, path: ["@ts", String(start), String(end)], line: root.getLineAndCharacterOfPosition(start).line + 1,
      source: { start, end, revision }, children };
  };
  const body = (node: ts.Node | undefined): OutlineNode[] => !node ? [] : ts.isBlock(node) ? node.statements.map(statement) : [statement(node)];
  function statement(node: ts.Node): TypeScriptNode {
    const call = callOf(node);
    if (call && ts.isPropertyAccessExpression(call.expression) && call.expression.expression.getText(root) === "vu") {
      const method = call.expression.name.text;
      if (["get", "post", "put", "patch", "delete", "head", "options", "request"].includes(method)) {
        const options = call.arguments[method === "request" ? 2 : 1];
        const result = make(node, "request", name(value(options, "name")) || `${method.toUpperCase()} ${call.arguments[method === "request" ? 1 : 0]?.getText(root) ?? ""}`, [], method);
        result.rec = name(value(options, "rec")) || undefined;
        const after = property(options, "after");
        if (after) result.children.push(make(after, "code", "After response", [], "after"));
        return result;
      }
      if (method === "transaction") return make(node, "transaction", name(call.arguments[0]) || "Transaction", body(callback(call.arguments[1])));
      if (method === "parallel") {
        const branches = call.arguments[0];
        return make(node, "parallel", "Parallel", branches && ts.isArrayLiteralExpression(branches)
          ? branches.elements.map((branch, i) => make(branch, "group", `Branch ${i + 1}`, body(callback(branch))))
          : branches ? [make(branches, "code", "Computed branches")] : []);
      }
      if (method === "sleep") return make(node, "think", `Sleep ${call.arguments[0]?.getText(root) ?? ""}`);
      if (method === "retry" || method === "background") return make(node, method, method, body(callback(call.arguments[1])));
    }
    if (call && ts.isIdentifier(call.expression)) return make(node, "call", call.expression.text, [], call.expression.text);
    if (ts.isBlock(node)) return make(node, "group", "Scope", body(node));
    if (ts.isTryStatement(node)) return make(node, "group", "Try", [make(node.tryBlock, "group", "Body", body(node.tryBlock)), ...(node.catchClause ? [make(node.catchClause, "group", "Catch", body(node.catchClause.block))] : []), ...(node.finallyBlock ? [make(node.finallyBlock, "group", "Finally", body(node.finallyBlock))] : [])]);
    if (ts.isSwitchStatement(node)) return make(node, "group", `Switch ${node.expression.getText(root)}`, node.caseBlock.clauses.map(clause => make(clause, "group", ts.isCaseClause(clause) ? `Case ${clause.expression.getText(root)}` : "Default", clause.statements.map(statement))));
    if (ts.isIfStatement(node)) return make(node, "if", `If ${node.expression.getText(root)}`, [make(node.thenStatement, "group", "Then", body(node.thenStatement)), ...(node.elseStatement ? [make(node.elseStatement, "group", "Else", body(node.elseStatement))] : [])]);
    if (ts.isForStatement(node) || ts.isForOfStatement(node) || ts.isWhileStatement(node) || ts.isDoStatement(node) || ts.isForInStatement(node)) return make(node, "repeat", ts.isWhileStatement(node) ? "While" : "For", body(node.statement));
    return make(node, "code", node.getText(root).split("\n")[0].slice(0, 90) || "Code");
  }
  const outline: OutlineNode[] = [];
  for (const node of root.statements) {
    let expr: ts.Expression | undefined;
    if (ts.isExportAssignment(node)) expr = node.expression;
    if (ts.isVariableStatement(node)) expr = node.declarationList.declarations[0]?.initializer;
    if (expr && ts.isCallExpression(expr) && name(expr.expression) === "flow") {
      const exported = ts.isExportAssignment(node) ? "default" : ts.isVariableStatement(node) ? node.declarationList.declarations[0]?.name.getText(root) ?? "default" : "default";
      outline.push({ ...make(node, "flow", name(value(expr.arguments[0], "name")) || "Flow", body(callback(expr.arguments[1])), exported), section: "flows" });
    } else if (expr && ts.isCallExpression(expr) && name(expr.expression) === "defineProject") {
      for (const [key, kind] of [["profiles", "profile"], ["tests", "test"]]) {
        const collection = value(expr.arguments[0], key);
        if (collection && ts.isObjectLiteralExpression(collection)) for (const item of collection.properties) {
          outline.push({ ...make(item, kind, item.name ? name(item.name) : "Code"), section: key });
        }
      }
    } else if (ts.isFunctionDeclaration(node) && node.body) {
      outline.push({ ...make(node, "fragment", node.name?.text ?? "Function", body(node.body)), section: "shared" });
    } else if (!ts.isImportDeclaration(node)) outline.push({ ...statement(node), section: "files" });
  }
  const diagnostics = ((root as ts.SourceFile & { parseDiagnostics?: readonly ts.Diagnostic[] }).parseDiagnostics ?? []).map(d => {
    const pos = root.getLineAndCharacterOfPosition(d.start ?? 0);
    return { severity: "error" as const, code: `TS${d.code}`, message: ts.flattenDiagnosticMessageText(d.messageText, "\n"), file, line: pos.line + 1, column: pos.character + 1, path: "" };
  });
  return { name: file.split(/[\\/]/).at(-1) ?? null, diagnostics, outline, tests: outline.filter(n => n.kind === "test").map(n => [n.label, true]) };
}
function selected(text: string, node: OutlineNode): { root: ts.SourceFile; syntax: ts.Node } {
  const root = parse(text, "flow.ts"), start = Number(node.path[1]), end = Number(node.path[2]);
  let found: ts.Node | undefined;
  const visit = (n: ts.Node) => { if (n.getStart(root) === start && n.end === end && !found) found = n; ts.forEachChild(n, visit); };
  visit(root);
  if (!found) throw new Error("The TypeScript outline changed. Select the item again.");
  return { root, syntax: found };
}
export function editTypeScriptProperty(current: string, expected: string, node: OutlineNode, key: string, expression: string): string {
  if (current !== expected) throw new Error("The file changed since this form opened. Reload before editing.");
  if (!/^[A-Za-z_$][\w$]*$/.test(key)) throw new Error("Invalid property name.");
  const parsedValue = parse(`const value = (${expression});`, "value.ts") as ts.SourceFile & { parseDiagnostics?: readonly ts.Diagnostic[] };
  if (parsedValue.parseDiagnostics?.length) throw new Error("Enter a valid TypeScript expression.");
  const { root, syntax } = selected(current, node), call = callOf(syntax);
  if (!call || !ts.isPropertyAccessExpression(call.expression)) throw new Error("This node is edited as code.");
  const index = call.expression.name.text === "request" ? 2 : 1, options = call.arguments[index];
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
  if (typescriptOutline(result).diagnostics.length) throw new Error("The edit would produce invalid TypeScript.");
  return result;
}
export function moveTypeScriptStatement(current: string, expected: string, source: OutlineNode, target: OutlineNode, placement: "before" | "after"): string {
  if (current !== expected) throw new Error("The file changed since this form opened. Reload before editing.");
  const { root, syntax: a } = selected(current, source), { syntax: b } = selected(current, target);
  // Only expression statements can be reordered without moving lexical declarations/scopes.
  if (!ts.isExpressionStatement(a) || !ts.isExpressionStatement(b) || a.parent.pos !== b.parent.pos || a.parent.end !== b.parent.end) throw new Error("Only sibling request statements can be moved; edit other code explicitly.");
  if (a.pos === b.pos) return current;
  const from = a.getFullStart(), end = a.end, chunk = current.slice(from, end), insertion = placement === "before" ? b.getFullStart() : b.end;
  const without = current.slice(0, from) + current.slice(end), at = insertion > end ? insertion - (end - from) : insertion;
  const result = without.slice(0, at) + chunk + without.slice(at);
  if (typescriptOutline(result).diagnostics.length) throw new Error("The move would produce invalid TypeScript.");
  return result;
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

export function addTypeScriptResponseRule(text:string, expected:string, node:OutlineNode, addition:import('./response-actions.ts').RequestAddition):{text:string;message:string} {
  if(text!==expected)throw new Error('The file changed since this form opened. Reload before editing.');
  const {root,syntax}=selected(text,node),call=callOf(syntax);
  if(!call||!ts.isPropertyAccessExpression(call.expression))throw new Error('Select a structured request.');
  const options=call.arguments[call.expression.name.text==='request'?2:1];
  const key=addition.kind==='assert'?'check':'extract',current=value(options,key);
  let expression:string;
  if(addition.kind==='assert'){
    if(current&&!ts.isArrayLiteralExpression(current)&&!ts.isObjectLiteralExpression(current))throw new Error('Computed checks must be edited as code.');
    expression=current ? ts.isArrayLiteralExpression(current) ? `${current.getText(root).slice(0,-1)}${current.elements.length&&!current.elements.hasTrailingComma?',':''} ${JSON.stringify(addition.value)}]` : `[${current.getText(root)}, ${JSON.stringify(addition.value)}]` : JSON.stringify([addition.value]);
  }else{
    if(current&&(!ts.isObjectLiteralExpression(current)||current.properties.some(ts.isSpreadAssignment)))throw new Error('Computed extractors must be edited as code.');
    let chosen=addition.name;
    if(current&&ts.isObjectLiteralExpression(current)){let n=2;while(property(current,chosen))chosen=`${addition.name}${n++}`;}
    expression=current&&ts.isObjectLiteralExpression(current)?`${current.getText(root).slice(0,-1)}${current.properties.length&&!current.properties.hasTrailingComma?',':''} ${JSON.stringify(chosen)}: ${JSON.stringify(addition.value)} }`:JSON.stringify({[chosen]:addition.value});
  }
  return {text:editTypeScriptProperty(text,expected,node,key,expression),message:`Added ${addition.label}`};
}
