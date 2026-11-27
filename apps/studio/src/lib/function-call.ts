// Adding a call of one of the project's functions to a flow: the call itself, with a place for
// each value the function asks for, and the import that makes the function known where it is
// called.

import ts from "typescript";
import { addTypeScriptStep, parseSource, virtualUserAt } from "./typescript-plan.ts";
import type { OutlineNode } from "./backend.ts";

const parse = (text: string) => parseSource(text, "module.ts");

function declaration(root: ts.SourceFile, name: string): ts.FunctionDeclaration | undefined {
  return root.statements.find((statement): statement is ts.FunctionDeclaration => ts.isFunctionDeclaration(statement) && statement.name?.text === name);
}

/** A value to start from for a parameter of this type: something that reads as "fill me in". */
function placeholder(type: string): string {
  const plain = type.replace(/\s+/g, "");
  if (plain === "string") return '""';
  if (plain === "number") return "0";
  if (plain === "boolean") return "false";
  if (plain.endsWith("[]") || /^(Readonly)?Array</.test(plain)) return "[]";
  return "undefined";
}

/** The call of the function `name` of `source` as a flow writes it: `name(vu)`, and after the
 *  virtual user a placeholder for each value the function needs, named in a comment
 *  (`login(vu, /* user *\/ "", /* password *\/ "")`). What has a default or is optional is left
 *  out, with everything after it. */
export function functionCall(source: string, name: string, virtualUser = "vu"): string {
  const found = declaration(parse(source), name);
  if (!found) throw new Error(`${name} is not a function of its file any more. Refresh the outline.`);
  const values: string[] = [];
  for (const parameter of found.parameters.slice(1)) {
    if (parameter.initializer || parameter.questionToken || parameter.dotDotDotToken) break;
    const label = ts.isIdentifier(parameter.name) ? parameter.name.text : "value";
    values.push(`/* ${label} */ ${placeholder(parameter.type?.getText() ?? "")}`);
  }
  return `${name}(${[virtualUser, ...values].join(", ")})`;
}

/** `to` as a module specifier from the file `from`: both paths in the project, `/` between
 *  their parts. */
export function moduleSpecifier(from: string, to: string): string {
  const here = from.split("/").slice(0, -1), there = to.replace(/\.ts$/, "").split("/");
  let shared = 0;
  while (shared < here.length && shared < there.length - 1 && here[shared] === there[shared]) shared++;
  const up = here.length - shared;
  return (up ? "../".repeat(up) : "./") + there.slice(shared).join("/");
}

/** Makes `name` of the module `spec` known in `text`: added to the import of that module when
 *  there is one, and otherwise as an import of its own after the last. Returns the new text
 *  and where how much was inserted. */
function withImport(text: string, name: string, spec: string, isDefault: boolean): { text: string; at: number; length: number } {
  const root = parse(text);
  const imports = root.statements.filter(ts.isImportDeclaration);
  const bound = (clause: ts.ImportClause | undefined) => [
    ...(clause?.name ? [clause.name.text] : []),
    ...(clause?.namedBindings && ts.isNamedImports(clause.namedBindings) ? clause.namedBindings.elements.map(element => element.name.text) : []),
    ...(clause?.namedBindings && ts.isNamespaceImport(clause.namedBindings) ? [clause.namedBindings.name.text] : []),
  ];
  const matches = imports.filter(node => ts.isStringLiteral(node.moduleSpecifier) && node.moduleSpecifier.text === spec && !node.importClause?.isTypeOnly);
  const exported = isDefault ? "default" : name;
  for (const node of matches) {
    const clause = node.importClause;
    const bindings = clause?.namedBindings;
    if ((isDefault && clause?.name?.text === name) || (bindings && ts.isNamedImports(bindings)
      && bindings.elements.some(element => !element.isTypeOnly && element.name.text === name
        && (element.propertyName?.text ?? name) === exported))) return { text, at: 0, length: 0 };
  }
  const same = matches.find(node => node.importClause?.namedBindings && ts.isNamedImports(node.importClause.namedBindings));
  const named = same?.importClause?.namedBindings && ts.isNamedImports(same.importClause.namedBindings) ? same.importClause.namedBindings : undefined;
  // The name stands for something else here already: the call would be of that.
  const taken = imports.some(node => bound(node.importClause).includes(name))
    || root.statements.some(statement => (ts.isFunctionDeclaration(statement) || ts.isClassDeclaration(statement)) && statement.name?.text === name)
    || root.statements.some(statement => ts.isVariableStatement(statement) && statement.declarationList.declarations.some(d => ts.isIdentifier(d.name) && d.name.text === name));
  if (taken) throw new Error(`${name} already names something else in this file. Rename one of them, or import the function under another name in the code.`);
  let at: number, inserted: string;
  if (named && !isDefault) {
    const last = named.elements.at(-1);
    at = last ? last.end : named.getStart(root) + 1;
    inserted = last ? `, ${name}` : ` ${name} `;
  } else {
    const quote = imports.length && ts.isStringLiteral(imports[0].moduleSpecifier) && imports[0].moduleSpecifier.getText(root).startsWith("'") ? "'" : '"';
    const binding = isDefault ? name : `{ ${name} }`;
    const line = `import ${binding} from ${quote}${spec}${quote};`;
    const newline = text.includes("\r\n") ? "\r\n" : "\n";
    const after = imports.at(-1);
    at = after ? after.end : 0;
    inserted = after ? newline + line : line + newline;
  }
  return { text: text.slice(0, at) + inserted + text.slice(at), at, length: inserted.length };
}

/** Adds a call of the function `fn` (its name, its file in the project and that file's text)
 *  to the flow file `into`, at `placement` of `target`, and imports it there when it is of
 *  another file. `at` is where the call starts in the new text. */
export function addFunctionCall(
  current: string, expected: string, target: OutlineNode, placement: "before" | "after" | "inside",
  fn: { name: string; file: string; source: string }, into: string,
): { text: string; at: number; cursor: number; kind: string } {
  if (current !== expected) throw new Error("The file changed since the outline was opened. Refresh the outline.");
  const elsewhere = fn.file !== into;
  const found = declaration(parse(fn.source), fn.name);
  if (elsewhere) {
    if (!fn.file) throw new Error(`${fn.name} is in the project configuration, which flows cannot import. Move it to the functions file first.`);
    if (found && !found.modifiers?.some(modifier => modifier.kind === ts.SyntaxKind.ExportKeyword))
      throw new Error(`${fn.name} is not exported from ${fn.file}. Write \`export\` before it first.`);
  }
  const step = addTypeScriptStep(current, expected, target, "request", placement, [functionCall(fn.source, fn.name, virtualUserAt(current, target, placement))]);
  if (!elsewhere) return { ...step, kind: "call" };
  const isDefault = found?.modifiers?.some(modifier => modifier.kind === ts.SyntaxKind.DefaultKeyword) ?? false;
  const imported = withImport(step.text, fn.name, moduleSpecifier(into, fn.file), isDefault);
  const shift = (position: number) => position + (imported.at <= position ? imported.length : 0);
  return { text: imported.text, at: shift(step.at), cursor: shift(step.cursor), kind: "call" };
}
