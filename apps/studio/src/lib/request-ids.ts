import ts from "typescript";
export type HiddenId = { from: number; to: number; requestFrom: number; requestTo: number };

/** Only whole, uncommented property lines can disappear. Keep compact objects fully editable. */
export function requestIds(file: ts.SourceFile): HiddenId[] {
  const ids: HiddenId[] = [];
  const starts = file.getLineStarts();
  function visit(n: ts.Node) {
    if (ts.isCallExpression(n) && ts.isPropertyAccessExpression(n.expression)) {
      const { expression: receiver, name } = n.expression;
      const options = n.arguments[name.text === "request" ? 2 : 1];
      if (
        ts.isIdentifier(receiver) &&
        ["vu", "bg"].includes(receiver.text) &&
        ["get", "post", "put", "patch", "delete", "request"].includes(name.text) &&
        options &&
        ts.isObjectLiteralExpression(options)
      ) {
        for (const p of options.properties) {
          if (
            !ts.isPropertyAssignment(p) ||
            !(ts.isIdentifier(p.name) || ts.isStringLiteral(p.name)) ||
            !["id", "rec"].includes(p.name.text) ||
            !ts.isStringLiteral(p.initializer)
          )
            continue;
          const start = p.getStart(file),
            line = file.getLineAndCharacterOfPosition(start).line;
          const from = starts[line],
            to = starts[line + 1];
          if (
            to &&
            p.end < to &&
            !file.text.slice(from, start).trim() &&
            ["", ","].includes(file.text.slice(p.end, to).trim())
          ) {
            ids.push({ from, to, requestFrom: n.getStart(file), requestTo: n.end });
          }
        }
      }
    }
    ts.forEachChild(n, visit);
  }
  visit(file);
  return ids.sort((a, b) => a.from - b.from);
}
