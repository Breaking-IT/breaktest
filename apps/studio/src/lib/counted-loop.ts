import ts from "typescript";

/** Recognize the counted loop emitted by Studio, including its unbounded form. */
export function countedLoop(loop: ts.ForStatement, root: ts.SourceFile) {
  const {initializer, condition, incrementor} = loop;
  if (!initializer || !ts.isVariableDeclarationList(initializer) || !(initializer.flags & ts.NodeFlags.Let)
      || initializer.declarations.length !== 1 || !incrementor) return;
  const decl = initializer.declarations[0];
  if (!ts.isIdentifier(decl.name) || !decl.initializer || decl.initializer.getText(root) !== "0") return;
  if (!(ts.isPostfixUnaryExpression(incrementor) || ts.isPrefixUnaryExpression(incrementor))
      || incrementor.operator !== ts.SyntaxKind.PlusPlusToken || !ts.isIdentifier(incrementor.operand)
      || incrementor.operand.text !== decl.name.text) return;
  if (condition && !(ts.isBinaryExpression(condition) && condition.operatorToken.kind === ts.SyntaxKind.LessThanToken
      && ts.isIdentifier(condition.left) && condition.left.text === decl.name.text && ts.isNumericLiteral(condition.right)
      && Number.isSafeInteger(Number(condition.right.text)))) return;
  const semicolon = loop.getChildren(root).find(c => c.kind === ts.SyntaxKind.SemicolonToken)!;
  return {variable:decl.name, count:condition && ts.isBinaryExpression(condition) ? condition.right : undefined,
    conditionStart:condition?.getStart(root) ?? semicolon.end, conditionEnd:condition?.end ?? semicolon.end};
}

/** Rename only references to the loop binding. TypeScript also preserves shorthand property keys. */
export function renameLoopVariable(text:string, loop:ts.ForStatement, variable:ts.Identifier, name:string) {
  if (name === variable.text) return text;
  const scanner = ts.createScanner(ts.ScriptTarget.Latest, false, ts.LanguageVariant.Standard, name);
  if (scanner.scan() !== ts.SyntaxKind.Identifier || scanner.getTokenText() !== name || ["eval","arguments"].includes(name))
    throw new Error("Enter a valid loop variable name.");
  const usesName = (node:ts.Node):boolean => (ts.isIdentifier(node) && node.text === name
    && !(ts.isPropertyAccessExpression(node.parent) && node.parent.name === node))
    || !!ts.forEachChild(node, child => usesName(child) || undefined);
  if (usesName(loop)) throw new Error("That variable name is already used in this loop.");
  const file = "/flow.ts", snapshot = ts.ScriptSnapshot.fromString(text);
  const service = ts.createLanguageService({
    getCompilationSettings: () => ({noLib:true, noResolve:true}), getCurrentDirectory: () => "/",
    getScriptFileNames: () => [file], getScriptVersion: () => "1", getDefaultLibFileName: () => "",
    getScriptSnapshot: path => path === file ? snapshot : undefined,
    fileExists: path => path === file, readFile: path => path === file ? text : undefined,
  });
  try {
    const locations = service.findRenameLocations(file, variable.getStart(), false, false, {providePrefixAndSuffixTextForRename:true});
    if (!locations?.length) throw new Error("Edit this variable in the code editor.");
    for (const loc of [...locations].sort((a,b) => b.textSpan.start - a.textSpan.start)) {
      const {start,length} = loc.textSpan;
      text = text.slice(0,start) + (loc.prefixText ?? "") + name + (loc.suffixText ?? "") + text.slice(start+length);
    }
    return text;
  } finally { service.dispose(); }
}
