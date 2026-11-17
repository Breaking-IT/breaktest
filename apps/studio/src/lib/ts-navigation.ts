import ts from "typescript";

/** Descend the compiler's token tree, binary searching wide statement and property lists. */
export function tokenAt(file: ts.SourceFile, pos: number): ts.Node {
  let node: ts.Node = file;
  for (;;) {
    const children = node.getChildren(file);
    let lo = 0,
      hi = children.length;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      if (children[mid].end <= pos) lo = mid + 1;
      else hi = mid;
    }
    if (!children[lo] || children[lo].pos > pos) return node;
    node = children[lo];
  }
}

export function variableAt(node: ts.Node) {
  const access = node.parent;
  if (
    !(ts.isIdentifier(node) && ts.isPropertyAccessExpression(access) && access.name === node) &&
    !(ts.isStringLiteral(node) && ts.isElementAccessExpression(access) && access.argumentExpression === node)
  )
    return;
  const vars = access.expression;
  if (
    ts.isPropertyAccessExpression(vars) &&
    vars.name.text === "vars" &&
    ts.isIdentifier(vars.expression) &&
    /^(vu|bg)$/.test(vars.expression.text)
  )
    return node.text;
}

function headerObject(checker: ts.TypeChecker, node: ts.Identifier) {
  let symbol = ts.isShorthandPropertyAssignment(node.parent) ? checker.getShorthandAssignmentValueSymbol(node.parent) : checker.getSymbolAtLocation(node);
  if (symbol && symbol.flags & ts.SymbolFlags.Alias) symbol = checker.getAliasedSymbol(symbol);
  const decl = symbol?.valueDeclaration;
  if (!decl || !ts.isVariableDeclaration(decl) || !(decl.parent.flags & ts.NodeFlags.Const)) return;
  let e = decl.initializer;
  while (e && (ts.isAsExpression(e) || ts.isParenthesizedExpression(e) || ts.isSatisfiesExpression(e)))
    e = e.expression;
  return e && ts.isObjectLiteralExpression(e) ? e : undefined;
}

export function headersAt(program: ts.Program, node: ts.Node, used: () => Set<ts.ObjectLiteralExpression>) {
  if (!ts.isIdentifier(node)) return;
  const checker = program.getTypeChecker(),
    object = headerObject(checker, node);
  if (!object || !used().has(object)) return;
  const values = new Map<string, string>();
  const visiting = new Set<ts.Node>();
  function resolve(obj: ts.ObjectLiteralExpression, owner?: string) {
    if (visiting.has(obj)) return;
    visiting.add(obj);
    for (const field of obj.properties) {
      if (ts.isSpreadAssignment(field) && ts.isIdentifier(field.expression)) {
        const parent = headerObject(checker, field.expression);
        if (parent) resolve(parent, field.expression.text);
      } else if (ts.isPropertyAssignment(field) || ts.isShorthandPropertyAssignment(field)) {
        const key = ts.isStringLiteral(field.name) ? field.name.text : field.name.getText();
        const value = ts.isPropertyAssignment(field) ? field.initializer : field.name;
        values.set(
          key,
          (ts.isStringLiteralLike(value) ? value.text : value.getText()) + (owner ? ` (from ${owner})` : ""),
        );
      }
    }
    visiting.delete(obj);
  }
  resolve(object);
  return [...values].map(([k, v]) => `${k}: ${v}`).join("\n");
}

export function headerObjects(program: ts.Program, files: string[]) {
  const used = new Set<ts.ObjectLiteralExpression>(),
    checker = program.getTypeChecker();
  function collect(e: ts.Expression) {
    const obj = ts.isIdentifier(e) ? headerObject(checker, e) : ts.isObjectLiteralExpression(e) ? e : undefined;
    if (!obj || used.has(obj)) return;
    used.add(obj);
    for (const p of obj.properties) if (ts.isSpreadAssignment(p)) collect(p.expression);
  }
  function visit(node: ts.Node) {
    if (
      ts.isPropertyAssignment(node) &&
      (ts.isIdentifier(node.name) || ts.isStringLiteral(node.name)) &&
      node.name.text === "headers"
    )
      collect(node.initializer);
    else if (ts.isShorthandPropertyAssignment(node) && node.name.text === "headers") collect(node.name);
    ts.forEachChild(node, visit);
  }
  for (const name of files) {
    const f = program.getSourceFile(name);
    if (f) visit(f);
  }
  return used;
}
