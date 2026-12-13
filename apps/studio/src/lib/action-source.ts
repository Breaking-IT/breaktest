import ts from "typescript";
import type { Sample } from "./backend.ts";
import { isTypeScript, parseSource } from "./typescript-plan.ts";

/** Only engine-provided positions in a known project module can open a file. */
export function actionLocation(sample: Pick<Sample, "kind" | "sourcePath">, main: string, files: ReadonlyMap<string, unknown>) {
  const [tag, module, position, method] = sample.sourcePath ?? [];
  if (sample.kind !== "custom" || tag !== "@action" || !module || !method || !isTypeScript(module)) return null;
  const file = module === main ? "" : module;
  const line = Number(position);
  if ((file && !files.has(file)) || !Number.isSafeInteger(line) || line < 1) return null;
  return { file, line, method };
}

/** A stack line can point at the receiver or the final method of a multiline chain.
 * Keep the await and semicolon, without including surrounding callbacks or comments. */
export function actionCall(text: string, line: number, method: string): string | null {
  const root = parseSource(text, "flow.ts");
  const lineOf = (pos: number) => root.getLineAndCharacterOfPosition(pos).line + 1;
  const name = method.split(".").at(-1);
  const calls: ts.Node[] = [];
  function visit(node: ts.Node) {
    if (lineOf(node.getStart(root)) > line || lineOf(node.end) < line) return;
    if (ts.isCallExpression(node) && ts.isPropertyAccessExpression(node.expression)) {
      const member = node.expression;
      // Web-first matchers can follow .not, an aliased expect, or a configured expect.
      const matches = name === "expect" ? /^to[A-Z]/.test(member.name.text) : member.name.text === name;
      if (matches) {
        let call: ts.Node = node;
        if (ts.isAwaitExpression(call.parent)) call = call.parent;
        if (ts.isExpressionStatement(call.parent)) call = call.parent;
        calls.push(call);
      }
    }
    ts.forEachChild(node, visit);
  }
  visit(root);
  return calls.length ? calls.map(call => call.getText(root)).join("\n") : null;
}
