import ts from "typescript";

type Range = { start: number; end: number };

/** A drop may change nesting, but existing variable references must keep their bindings.
 * Number identifiers inside the moved code and in the rest of the file separately so the
 * numbers still correspond after reindentation and conversion to or from a parallel branch. */
function bindings(text: string, moved: Range) {
  const file = "/flow.ts";
  const script = ts.ScriptSnapshot.fromString(text);
  const service = ts.createLanguageService({
    getCompilationSettings: () => ({ noLib: true, noResolve: true, target: ts.ScriptTarget.ESNext }),
    getCurrentDirectory: () => "/", getDefaultLibFileName: () => "", getScriptFileNames: () => [file],
    getScriptVersion: () => "1", getScriptSnapshot: f => f === file ? script : undefined,
    fileExists: f => f === file, readFile: f => f === file ? text : undefined,
  });
  try {
    const program = service.getProgram()!, root = program.getSourceFile(file)!, checker = program.getTypeChecker();
    const ids: ts.Identifier[] = [], movedIds: ts.Identifier[] = [];
    function visit(n: ts.Node) {
      if (ts.isIdentifier(n)) (n.getStart(root) >= moved.start && n.end <= moved.end ? movedIds : ids).push(n);
      ts.forEachChild(n, visit);
    }
    visit(root);
    const ordered = [...ids, ...movedIds];
    const numbers = new Map(ordered.map((id, i) => [id as ts.Node, i]));
    const references = ordered.map(id => {
      const symbol = ts.isShorthandPropertyAssignment(id.parent)
        ? checker.getShorthandAssignmentValueSymbol(id.parent) : checker.getSymbolAtLocation(id);
      const decl = symbol?.valueDeclaration ?? symbol?.declarations?.[0];
      const binding = decl && (ts.isVariableDeclaration(decl) || ts.isBindingElement(decl) || ts.isParameter(decl)
        || ts.isFunctionDeclaration(decl) || ts.isClassDeclaration(decl) || ts.isImportSpecifier(decl)
        || ts.isImportClause(decl) || ts.isNamespaceImport(decl)) ? decl.name : undefined;
      return { name: id.text, binding: binding && numbers.get(binding) };
    });
    // Moving an intact binding can still introduce a duplicate declaration, a use before
    // initialization, or an invalid break/continue. Ignore pre-existing project diagnostics.
    const errors = program.getSemanticDiagnostics(root)
      .filter(d => [2300, 2448, 2451, 1104, 1105, 1107, 1115, 1116, 1308].includes(d.code))
      .map(d => ts.flattenDiagnosticMessageText(d.messageText, "\n"));
    return { references, errors };
  } finally { service.dispose(); }
}

export function checkMoveScope(before: string, removed: Range, after: string, inserted: Range) {
  const old = bindings(before, removed), next = bindings(after, inserted);
  for (const error of next.errors) {
    const existing = old.errors.indexOf(error);
    if (existing < 0) throw new Error(error);
    old.errors.splice(existing, 1);
  }
  if (old.references.length !== next.references.length) throw new Error("This move would change the bindings in the step.");
  for (const [i, ref] of old.references.entries()) {
    if (ref.binding !== next.references[i].binding || ref.name !== next.references[i].name)
      throw new Error(`This move would change which variable \`${ref.name}\` refers to.`);
  }
}
