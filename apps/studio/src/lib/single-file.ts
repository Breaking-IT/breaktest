// File › Export Single File…: flows of the open project written as one `.ts` plan that runs on
// its own (`bt run shop.ts`), to hand to someone without the project folder. The file holds the
// chosen flows with the code of every module they use, one profile and the chosen tests.
//
// The modules are merged the way a person would: their imports of each other go, the
// declarations a chosen flow (or the profile, or a chosen test) uses come along in the order
// the modules are evaluated, and a name two modules both declare is renamed in one of them.
// What nothing chosen uses stays behind. Nothing is evaluated: the TypeScript compiler
// resolves every name.
//
// Data files are not part of the file: `dataFiles` lists the ones the result reads, relative
// to the folder the file is saved in, as they were relative to the project folder.
import ts from "typescript";
import { RESERVED, camelCase } from "./typescript-plan.ts";

/** A flow of the project. `id` is `file#export` (`flows/shop.ts#default`, `#main` for a flow
 *  of the configuration itself); `profile` is the profile the flow names for itself, if any. */
export type FlowChoice = { id: string; file: string; exportName: string; name: string; profile: string | null };
export type ProfileChoice = { name: string; isDefault: boolean };
/** A test as it would be exported with a choice of flows: `without` names the flows it runs
 *  that are not chosen (their entries are left out); `blocked` says why it cannot go along. */
export type TestOffer = { name: string; profile: string | null; without: string[]; blocked?: string };
export type Selection = {
  /** Ids of the flows to export. */
  flows: readonly string[];
  /** The one profile of the file, which becomes its default; null for none. */
  profile: string | null;
  /** Names of the tests to export. */
  tests: readonly string[];
};
export type SingleFile = {
  text: string;
  /** Files the result reads (CSV and other data, uploads, assets), as the code names them. */
  dataFiles: string[];
  /** What to tell about the result, one sentence each. */
  notes: string[];
};
export type SingleFileProject = {
  name: string | null;
  flows: FlowChoice[];
  profiles: ProfileChoice[];
  /** The profile a new export proposes: the project's default. */
  defaultProfile: string | null;
  /** The tests that run at least one of `flows` (ids), as they would be exported. */
  testsFor(flows: readonly string[]): TestOffer[];
  /** The file for a selection. Throws with a sentence to show when it cannot be written. */
  build(selection: Selection): SingleFile;
};

/** The file name an export proposes: the flow's name when one flow is chosen, else the project's. */
export function suggestedFileName(project: Pick<SingleFileProject, "name" | "flows">, flows: readonly string[]): string {
  const chosen = project.flows.filter((flow) => flows.includes(flow.id));
  const label = (chosen.length === 1 ? chosen[0].name : project.name) || "flows";
  return `${label.toLowerCase().replace(/[^a-z0-9_]+/g, "-").replace(/^-+|-+$/g, "") || "flows"}.ts`;
}

const ROOT = "/project/";
type Edit = { start: number; end: number; text: string };
type Range = { start: number; end: number };
/** A name declared at the top of a module: a constant, function, class, type, or the value of
 *  `export default`. `name` is null for a default export that has none of its own. */
type Entry = { decl: ts.Node; file: ts.SourceFile; units: ts.Statement[]; name: string | null; flow?: FlowChoice };
type Use =
  | { kind: "top"; entry: Entry }
  | { kind: "external"; module: string; imported: string; local: string; typeOnly: boolean }
  | { kind: "module"; file: ts.SourceFile };
/** A test of the configuration, read once. */
type Test = { name: string; property: ts.ObjectLiteralElementLike; object: ts.ObjectLiteralExpression | null; profile: string | null };

const keyOf = (name: ts.PropertyName | undefined): string | null =>
  !name ? null : ts.isIdentifier(name) || ts.isStringLiteralLike(name) || ts.isNumericLiteral(name) ? name.text : null;
const member = (object: ts.ObjectLiteralExpression, key: string) =>
  object.properties.find((p): p is ts.PropertyAssignment => ts.isPropertyAssignment(p) && keyOf(p.name) === key);
const inside = (node: ts.Node, ranges: readonly Range[]) => ranges.some((r) => node.getStart() >= r.start && node.end <= r.end);
const list = (names: string[]) => names.length < 2 ? names.join("") : `${names.slice(0, -1).join(", ")} and ${names.at(-1)}`;
const capital = (text: string) => text.charAt(0).toUpperCase() + text.slice(1);

/** The statement at the top of a file that declares `decl`; null for a declaration inside code. */
function topStatement(decl: ts.Node): ts.Statement | null {
  let node = decl;
  if (ts.isBindingElement(node) || ts.isVariableDeclaration(node)) {
    while (ts.isBindingElement(node) || ts.isObjectBindingPattern(node) || ts.isArrayBindingPattern(node)) node = node.parent;
    if (!ts.isVariableDeclaration(node) || !ts.isVariableDeclarationList(node.parent)) return null;
    const statement = node.parent.parent;
    return ts.isVariableStatement(statement) && ts.isSourceFile(statement.parent) ? statement : null;
  }
  const declares = ts.isFunctionDeclaration(node) || ts.isClassDeclaration(node) || ts.isInterfaceDeclaration(node) || ts.isTypeAliasDeclaration(node)
    || ts.isEnumDeclaration(node) || ts.isModuleDeclaration(node) || ts.isExportAssignment(node);
  return declares && ts.isSourceFile(node.parent) ? (node as ts.Statement) : null;
}

/** Whether an identifier that names nothing known reads a variable (a global), and is not the
 *  name of a property, a member or a declaration. */
function readsVariable(id: ts.Identifier): boolean {
  const p = id.parent;
  if (ts.isPropertyAccessExpression(p)) return p.expression === id;
  if (ts.isQualifiedName(p)) return p.left === id;
  if (ts.isPropertyAssignment(p) || ts.isBindingElement(p) || ts.isVariableDeclaration(p) || ts.isParameter(p) || ts.isPropertyDeclaration(p) || ts.isEnumMember(p)) return p.initializer === id;
  if (ts.isFunctionLike(p) || ts.isClassLike(p) || ts.isInterfaceDeclaration(p) || ts.isTypeAliasDeclaration(p) || ts.isEnumDeclaration(p) || ts.isModuleDeclaration(p)
    || ts.isTypeParameterDeclaration(p) || ts.isPropertySignature(p) || ts.isNamedTupleMember(p)) return (p as { name?: ts.Node }).name !== id;
  if (ts.isImportSpecifier(p) || ts.isImportClause(p) || ts.isNamespaceImport(p) || ts.isExportSpecifier(p) || ts.isLabeledStatement(p) || ts.isBreakOrContinueStatement(p)
    || ts.isMetaProperty(p) || ts.isTypePredicateNode(p) || ts.isJsxAttribute(p)) return false;
  return true;
}

/** The flow a statement declares: `export default flow(…)` or `const name = flow(…)`. */
function flowCall(statement: ts.Statement): { call: ts.CallExpression; exportName: string } | null {
  let expression: ts.Expression | undefined, exportName = "default";
  if (ts.isExportAssignment(statement)) expression = statement.expression;
  else if (ts.isVariableStatement(statement)) {
    const first = statement.declarationList.declarations[0];
    expression = first?.initializer;
    exportName = first && ts.isIdentifier(first.name) ? first.name.text : "default";
  }
  return expression && ts.isCallExpression(expression) && ts.isIdentifier(expression.expression) && expression.expression.text === "flow" ? { call: expression, exportName } : null;
}

/** The segment of item `index` of a list: its leading white space and comments, and its comma. */
function segment(items: ts.NodeArray<ts.Node>, index: number): Range {
  return { start: index === 0 ? items.pos : items[index].pos, end: index < items.length - 1 ? items[index + 1].pos : items.hasTrailingComma ? items.end : items[index].end };
}
/** The edits that take the items `removed` out of a list written between `open` and `close`. */
function withoutItems(items: ts.NodeArray<ts.Node>, removed: (index: number) => boolean, close: number): Range[] {
  const kept = items.map((_, i) => i).filter((i) => !removed(i));
  if (kept.length === items.length) return [];
  if (!kept.length) return [{ start: items.pos, end: close }];
  const out: Range[] = [];
  for (let i = 0; i < items.length; i++) if (removed(i)) {
    const range = segment(items, i);
    const last = out.at(-1);
    if (last && last.end === range.start) last.end = range.end; else out.push(range);
  }
  // The item that is now last keeps no comma the list did not end with.
  const lastKept = kept.at(-1)!, tail = out.at(-1)!;
  if (lastKept < items.length - 1 && !items.hasTrailingComma && tail.start === items[lastKept + 1].pos) tail.start -= 1;
  // The item that is now first, on the line of the bracket, stands where the first one stood.
  const head = out[0], first = items[kept[0]], source = first.getSourceFile().text;
  const spaces = (from: number, to: number) => /^[ \t]*$/.test(source.slice(from, to));
  if (kept[0] > 0 && head.start === items.pos && spaces(items.pos, items[0].getStart()) && spaces(first.pos, first.getStart())) {
    head.start = items[0].getStart();
    head.end = first.getStart();
  }
  return out;
}

/** Reads a project for export. `sources` are its TypeScript files by path relative to the
 *  project folder, the configuration under `""`; `configName` is the configuration's file name.
 *  Throws with a sentence to show when the configuration cannot be exported from. */
export function singleFileProject(sources: Readonly<Record<string, string>>, configName: string): SingleFileProject {
  const texts = new Map<string, string>();
  for (const [key, text] of Object.entries(sources)) texts.set(ROOT + (key || configName).replace(/^\.?\/+/, ""), text);
  const configPath = ROOT + configName;
  if (!texts.has(configPath)) throw new Error("The project has no configuration to export from.");
  const candidates = (from: string, specifier: string): string[] => {
    const out: string[] = [];
    for (const part of `${from.slice(0, from.lastIndexOf("/") + 1)}${specifier}`.split("/")) { if (part === "..") out.pop(); else if (part !== ".") out.push(part); }
    const base = out.join("/");
    return /\.[cm]?[jt]s$/.test(base) ? [base] : [`${base}.ts`, `${base}.js`, `${base}/index.ts`, `${base}/index.js`];
  };
  const resolved = (from: string, specifier: string) => specifier.startsWith(".") ? candidates(from, specifier).find((file) => texts.has(file)) : undefined;
  const parsed = new Map<string, ts.SourceFile>();
  const host: ts.CompilerHost = {
    getSourceFile: (name, version) => {
      const text = texts.get(name);
      if (text === undefined) return undefined;
      let file = parsed.get(name);
      if (!file) parsed.set(name, file = ts.createSourceFile(name, text, version, true));
      return file;
    },
    getDefaultLibFileName: () => `${ROOT}lib.d.ts`,
    writeFile: () => {},
    getCurrentDirectory: () => ROOT.slice(0, -1),
    getCanonicalFileName: (name) => name,
    useCaseSensitiveFileNames: () => true,
    getNewLine: () => "\n",
    fileExists: (name) => texts.has(name),
    readFile: (name) => texts.get(name),
    resolveModuleNameLiterals: (literals, from) => literals.map((literal) => {
      const file = resolved(from, literal.text);
      return { resolvedModule: file ? { resolvedFileName: file, extension: file.endsWith(".js") ? ts.Extension.Js : ts.Extension.Ts, isExternalLibraryImport: false } : undefined };
    }),
  };
  const program = ts.createProgram({
    rootNames: [configPath],
    options: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext, moduleResolution: ts.ModuleResolutionKind.Bundler, noLib: true, noEmit: true, allowJs: true, checkJs: false, skipLibCheck: true, allowImportingTsExtensions: true, types: [] },
    host,
  });
  const checker = program.getTypeChecker();
  const config = program.getSourceFile(configPath)!;
  const relative = (file: ts.SourceFile) => file === config ? "" : file.fileName.slice(ROOT.length);
  const shown = (file: ts.SourceFile) => relative(file) || configName;
  const where = (node: ts.Node) => { const file = node.getSourceFile(); return `${shown(file)}:${file.getLineAndCharacterOfPosition(node.getStart()).line + 1}`; };
  const imports = (file: ts.SourceFile) => file.statements.filter((s): s is ts.ImportDeclaration => ts.isImportDeclaration(s) && ts.isStringLiteral(s.moduleSpecifier));
  const imported = (declaration: ts.ImportDeclaration): ts.SourceFile | undefined => {
    const target = resolved(declaration.getSourceFile().fileName, (declaration.moduleSpecifier as ts.StringLiteral).text);
    return target ? program.getSourceFile(target) : undefined;
  };

  // The modules in the order they are evaluated: a module after the ones it imports.
  const order: ts.SourceFile[] = [];
  {
    const state = new Map<ts.SourceFile, "open" | "done">();
    const visit = (file: ts.SourceFile) => {
      if (state.get(file) === "done") return;
      if (state.get(file) === "open") throw new Error(`${shown(file)} is imported in a circle, which the engine does not run.`);
      state.set(file, "open");
      for (const declaration of imports(file)) {
        const specifier = (declaration.moduleSpecifier as ts.StringLiteral).text;
        if (!specifier.startsWith(".")) continue;
        const target = imported(declaration);
        if (!target) throw new Error(`${where(declaration)}: cannot find \`${specifier}\`.`);
        visit(target);
      }
      state.set(file, "done");
      order.push(file);
    };
    visit(config);
  }

  // The configuration: `export default defineProject({ … })`, or a constant that is exported.
  const isDefine = (e: ts.Expression | undefined): e is ts.CallExpression => !!e && ts.isCallExpression(e) && ts.isIdentifier(e.expression) && e.expression.text === "defineProject";
  let defined: { statement: ts.Statement; call: ts.CallExpression } | undefined;
  for (const statement of config.statements) {
    const expression = ts.isExportAssignment(statement) ? statement.expression : ts.isVariableStatement(statement) ? statement.declarationList.declarations[0]?.initializer : undefined;
    if (isDefine(expression)) { defined = { statement, call: expression }; break; }
  }
  if (!defined) throw new Error(`${configName} has no \`defineProject({ … })\` to export from.`);
  const options = defined.call.arguments[0];
  if (!options || !ts.isObjectLiteralExpression(options)) throw new Error(`The project in ${configName} is computed: write \`defineProject({ … })\` with its profiles and tests to export from it.`);
  const collection = (key: string): ts.ObjectLiteralExpression | null => {
    const property = options.properties.find((p) => keyOf(p.name) === key);
    if (!property) return null;
    if (!ts.isPropertyAssignment(property) || !ts.isObjectLiteralExpression(property.initializer)) throw new Error(`The ${key} of ${configName} are computed: write them as \`${key}: { … }\` to export from it.`);
    return property.initializer;
  };
  const profilesObject = collection("profiles"), testsObject = collection("tests");
  const nameProperty = member(options, "name");
  const projectName = nameProperty && ts.isStringLiteralLike(nameProperty.initializer) ? nameProperty.initializer.text : null;
  const literalText = (object: ts.ObjectLiteralExpression | null, key: string) => {
    const property = object && member(object, key);
    return property && ts.isStringLiteralLike(property.initializer) ? property.initializer.text : null;
  };

  const profiles: ProfileChoice[] = [];
  for (const property of profilesObject?.properties ?? []) {
    const name = keyOf(property.name);
    if (name === null || ts.isSpreadAssignment(property)) continue;
    const mark = ts.isPropertyAssignment(property) && ts.isObjectLiteralExpression(property.initializer) ? member(property.initializer, "default") : undefined;
    profiles.push({ name, isDefault: mark?.initializer.kind === ts.SyntaxKind.TrueKeyword });
  }
  const tests: Test[] = [];
  for (const property of testsObject?.properties ?? []) {
    const name = keyOf(property.name);
    if (name === null || ts.isSpreadAssignment(property)) continue;
    const object = ts.isPropertyAssignment(property) && ts.isObjectLiteralExpression(property.initializer) ? property.initializer : null;
    tests.push({ name, property, object, profile: literalText(object, "profile") });
  }

  // What a name at the top of a module is, by its first declaration.
  const entries = new Map<ts.Node, Entry>();
  const entryOf = (symbol: ts.Symbol): Entry | null => {
    const declarations = (symbol.declarations ?? []).filter((d) => topStatement(d));
    if (!declarations.length) return null;
    const decl = declarations[0];
    let entry = entries.get(decl);
    if (!entry) {
      const named = ts.isExportAssignment(decl) ? undefined : (decl as ts.NamedDeclaration).name;
      entry = { decl, file: decl.getSourceFile(), units: [...new Set(declarations.map((d) => topStatement(d)!))], name: named && ts.isIdentifier(named) ? named.text : null };
      entries.set(decl, entry);
    }
    return entry;
  };
  /** The import declaration an imported name is of. */
  const importOf = (declaration: ts.Node): ts.ImportDeclaration | null => {
    for (let node: ts.Node | undefined = declaration; node; node = node.parent) if (ts.isImportDeclaration(node)) return node;
    return null;
  };
  /** What an identifier names: a name at the top of a module of the project, a name the host
   *  module `breaktest` gives, a whole module (`import * as`), or nothing that moves (a local,
   *  a property, a global). */
  const use = (id: ts.Identifier): Use | null => {
    const parent = id.parent;
    let symbol = ts.isShorthandPropertyAssignment(parent) && parent.name === id ? checker.getShorthandAssignmentValueSymbol(parent) : checker.getSymbolAtLocation(id);
    if (!symbol) return null;
    if (symbol.flags & ts.SymbolFlags.Alias) {
      const declaration = symbol.declarations?.[0], from = declaration && importOf(declaration);
      if (from && declaration) {
        const specifier = (from.moduleSpecifier as ts.StringLiteral).text;
        if (!specifier.startsWith(".")) {
          const typeOnly = /^import\s+type\b/.test(from.getText()) || (ts.isImportSpecifier(declaration) && declaration.isTypeOnly);
          const name = ts.isImportSpecifier(declaration) ? (declaration.propertyName ?? declaration.name).text : ts.isNamespaceImport(declaration) ? "*" : "default";
          return { kind: "external", module: specifier, imported: name, local: symbol.name, typeOnly };
        }
        if (ts.isNamespaceImport(declaration)) { const file = imported(from); return file ? { kind: "module", file } : null; }
      }
      const real = checker.getAliasedSymbol(symbol);
      if (!real.declarations?.length) throw new Error(`${where(id)}: cannot find what \`${id.text}\` is imported from.`);
      const module = real.declarations.find(ts.isSourceFile);
      if (module) return { kind: "module", file: module };
      symbol = real;
    }
    const entry = entryOf(symbol);
    return entry ? { kind: "top", entry } : null;
  };

  // The flows of the project: those of the configuration and of the modules it imports.
  const flows: FlowChoice[] = [], flowEntries = new Map<string, Entry>();
  const flowFiles = [...new Set([...imports(config).map(imported).filter((f): f is ts.SourceFile => !!f), config])];
  for (const file of order) if (flowFiles.includes(file)) for (const statement of file.statements) {
    const found = flowCall(statement);
    if (!found) continue;
    const declaration = ts.isVariableStatement(statement) ? statement.declarationList.declarations[0] : statement;
    const symbol = ts.isVariableDeclaration(declaration) ? checker.getSymbolAtLocation(declaration.name) : (declaration as { symbol?: ts.Symbol }).symbol;
    const entry = symbol && entryOf(symbol);
    if (!entry) continue;
    const first = found.call.arguments[0], settings = first && ts.isObjectLiteralExpression(first) ? first : null;
    const choice = { id: `${relative(file)}#${found.exportName}`, file: relative(file), exportName: found.exportName, name: literalText(settings, "name") || "Flow", profile: literalText(settings, "profile") };
    entry.flow = choice;
    flows.push(choice);
    flowEntries.set(choice.id, entry);
  }

  /** Every identifier of a node, outside the ranges left out. */
  const identifiers = (node: ts.Node, skip: readonly Range[], visit: (id: ts.Identifier) => void) => {
    const walk = (at: ts.Node) => {
      if (skip.length && inside(at, skip)) return;
      if (ts.isIdentifier(at)) visit(at);
      ts.forEachChild(at, walk);
    };
    walk(node);
  };
  /** The flows a piece of the configuration names. */
  const flowsIn = (node: ts.Node, skip: readonly Range[] = []): FlowChoice[] => {
    const out = new Set<FlowChoice>();
    identifiers(node, skip, (id) => { const found = use(id); if (found?.kind === "top" && found.entry.flow) out.add(found.entry.flow); });
    return [...out];
  };

  /** A test with a choice of flows: what is left out of it (the workloads, setup and teardown
   *  flows that are not chosen, and the members in `drop`), and whether it then runs a chosen flow. */
  const cut = (test: Test, chosen: ReadonlySet<string>, drop: ts.Node[] = []) => {
    const removed: Range[] = [], without = new Set<FlowChoice>(), gone = new Set<ts.Node>(drop);
    let runs = 0;
    for (const key of ["flows", "setup", "teardown"]) {
      const property = test.object && member(test.object, key);
      if (!property) continue;
      if (!ts.isArrayLiteralExpression(property.initializer)) { if (key === "flows" && flowsIn(property.initializer).some((f) => chosen.has(f.id))) runs++; continue; }
      const items = property.initializer.elements;
      const leftOut = items.map((item) => flowsIn(item).filter((f) => !chosen.has(f.id)));
      leftOut.forEach((flows) => flows.forEach((f) => without.add(f)));
      // A setup or teardown list with nothing left is not written at all.
      if (key !== "flows" && items.length && leftOut.every((flows) => flows.length)) gone.add(property);
      else removed.push(...withoutItems(items, (i) => leftOut[i].length > 0, property.initializer.end - 1));
      if (key === "flows") runs += leftOut.filter((flows, i) => !flows.length && flowsIn(items[i]).length).length;
    }
    if (test.object && gone.size) removed.push(...withoutItems(test.object.properties, (i) => gone.has(test.object!.properties[i]), test.object.end - 1));
    const rest = flowsIn(test.property, removed).filter((f) => !chosen.has(f.id));
    return { removed, runs, without: [...without].map((f) => f.name), blocked: rest.length ? `uses ${list(rest.map((f) => f.name))} in code that cannot be left out` : undefined };
  };
  const testsFor = (ids: readonly string[]): TestOffer[] => {
    const chosen = new Set(ids);
    return tests.flatMap((test) => {
      const { runs, without, blocked } = cut(test, chosen);
      return runs ? [{ name: test.name, profile: test.profile, without, ...(blocked ? { blocked } : {}) }] : [];
    });
  };

  function build(selection: Selection): SingleFile {
    const chosen = new Set(selection.flows.filter((id) => flowEntries.has(id)));
    if (!chosen.size) throw new Error("Choose at least one flow.");
    const profile = selection.profile !== null && profiles.some((p) => p.name === selection.profile) ? selection.profile : null;
    const notes: string[] = [];
    /** Edits by file, and what is left out of the configuration. */
    const edits = new Map<ts.SourceFile, Edit[]>(), skip: Range[] = [];
    const edit = (file: ts.SourceFile, start: number, end: number, text: string) => { let all = edits.get(file); if (!all) edits.set(file, all = []); all.push({ start, end, text }); };
    const remove = (ranges: Range[]) => { for (const range of ranges) { skip.push(range); edit(config, range.start, range.end, ""); } };
    const text = config.text;

    // The profiles: the chosen one alone, as the default.
    if (profilesObject) {
      const items = profilesObject.properties;
      remove(withoutItems(items, (i) => !ts.isSpreadAssignment(items[i]) && keyOf(items[i].name) !== profile, profilesObject.end - 1));
      const kept = profile === null ? undefined : items.find((p) => !ts.isSpreadAssignment(p) && keyOf(p.name) === profile);
      if (kept && ts.isPropertyAssignment(kept)) {
        const value = kept.initializer;
        if (!ts.isObjectLiteralExpression(value)) { edit(config, value.getStart(), value.getStart(), "{ ..."); edit(config, value.end, value.end, ", default: true }"); }
        else {
          const mark = value.properties.find((p) => keyOf(p.name) === "default");
          if (mark && ts.isPropertyAssignment(mark)) { if (mark.initializer.kind !== ts.SyntaxKind.TrueKeyword) edit(config, mark.initializer.getStart(), mark.initializer.end, "true"); }
          else if (!value.properties.length) edit(config, value.getStart() + 1, value.end - 1, " default: true ");
          else {
            const lead = text.slice(value.properties.pos, value.properties[0].getStart());
            edit(config, value.properties.pos, value.properties.pos, lead.includes("\n") ? `${lead.slice(0, lead.lastIndexOf("\n") + 1)}${lead.slice(lead.lastIndexOf("\n") + 1).match(/^[ \t]*/)![0]}default: true,` : " default: true,");
          }
        }
      }
    }
    /** The `profile: "name"` of a test or flow that names a profile the file does not have. */
    const otherProfile = (object: ts.ObjectLiteralExpression | null | undefined): ts.PropertyAssignment | null => {
      const property = object && member(object, "profile");
      return property && ts.isStringLiteralLike(property.initializer) && property.initializer.text !== profile ? property : null;
    };
    const runsWith = profile === null ? "it runs without a profile" : `it runs with ${profile}`;

    // The tests: the chosen ones, without the entries of flows that are not chosen.
    if (testsObject) {
      const items = testsObject.properties, keep = new Set<ts.Node>();
      for (const test of tests) {
        if (!selection.tests.includes(test.name)) continue;
        const named = otherProfile(test.object);
        const { removed, runs, without, blocked } = cut(test, chosen, named ? [named] : []);
        if (!runs || blocked) continue;
        keep.add(test.property);
        remove(removed);
        if (without.length) notes.push(`Test ${test.name} is exported without ${list(without)}.`);
        if (named) notes.push(`Test ${test.name} named the profile ${(named.initializer as ts.StringLiteralLike).text}; in the file ${runsWith}.`);
      }
      remove(withoutItems(items, (i) => !ts.isSpreadAssignment(items[i]) && !keep.has(items[i]), testsObject.end - 1));
    }

    // What the file keeps: the chosen flows, the configuration, and everything they name.
    const kept = new Set<ts.Statement>(), live = new Set<ts.SourceFile>();
    const sites = new Map<Entry, ts.Node[]>();
    const externals = new Map<string, Map<string, { imported: string; typeOnly: boolean }>>();
    const globals = new Set<string>();
    const declaration = (statement: ts.Statement) => ts.isVariableStatement(statement) || ts.isFunctionDeclaration(statement) || ts.isClassDeclaration(statement) || ts.isInterfaceDeclaration(statement)
      || ts.isTypeAliasDeclaration(statement) || ts.isEnumDeclaration(statement) || ts.isModuleDeclaration(statement) || ts.isExportAssignment(statement);
    const passes = (statement: ts.Statement) => ts.isImportDeclaration(statement) || ts.isExportDeclaration(statement) || ts.isImportEqualsDeclaration(statement) || ts.isEmptyStatement(statement);
    const site = (entry: Entry, node: ts.Node) => { let all = sites.get(entry); if (!all) sites.set(entry, all = []); all.push(node); };
    const keepEntry = (entry: Entry) => { for (const unit of entry.units) keep(unit); };
    function enliven(file: ts.SourceFile) {
      if (live.has(file)) return;
      live.add(file);
      // Code a module runs as it loads goes with any part of the module.
      for (const statement of file.statements) if (!declaration(statement) && !passes(statement)) keep(statement);
      for (const from of imports(file)) if (!from.importClause) { const target = imported(from); if (target) enliven(target); }
    }
    function keep(statement: ts.Statement) {
      if (kept.has(statement)) return;
      kept.add(statement);
      const file = statement.getSourceFile();
      enliven(file);
      const walk = (node: ts.Node) => {
        if (file === config && inside(node, skip)) return;
        // `shared.headers` of `import * as shared`: the name itself, of the module it is in.
        if ((ts.isPropertyAccessExpression(node) && ts.isIdentifier(node.expression)) || (ts.isQualifiedName(node) && ts.isIdentifier(node.left))) {
          const left = ts.isPropertyAccessExpression(node) ? node.expression as ts.Identifier : node.left as ts.Identifier;
          const right = ts.isPropertyAccessExpression(node) ? node.name : node.right;
          if (use(left)?.kind === "module") {
            const found = ts.isIdentifier(right) ? use(right) : null;
            if (found?.kind !== "top") throw new Error(`${where(node)}: \`${node.getText()}\` cannot be written in one file; import the name itself.`);
            site(found.entry, node);
            keepEntry(found.entry);
            return;
          }
        }
        if (ts.isIdentifier(node)) {
          const found = use(node);
          if (found?.kind === "module") throw new Error(`${where(node)}: the whole module \`${node.text}\` is used as a value, which cannot be written in one file; import the names it needs.`);
          if (found?.kind === "top") { site(found.entry, node); keepEntry(found.entry); }
          else if (found?.kind === "external") {
            let names = externals.get(found.module);
            if (!names) externals.set(found.module, names = new Map());
            const known = names.get(found.local);
            if (known && known.imported !== found.imported) throw new Error(`${where(node)}: \`${found.local}\` is imported from ${found.module} as two different names in the project.`);
            names.set(found.local, { imported: found.imported, typeOnly: (known?.typeOnly ?? true) && found.typeOnly });
          } else if (!checker.getSymbolAtLocation(node) && readsVariable(node)) globals.add(node.text);
        }
        ts.forEachChild(node, walk);
      };
      walk(statement);
    }
    enliven(config);
    keep(defined!.statement);
    // `export default project;` after `const project = defineProject({ … })`.
    for (const statement of config.statements) if (ts.isExportAssignment(statement)) keep(statement);
    const chosenEntries = [...chosen].map((id) => flowEntries.get(id)!);
    chosenEntries.forEach(keepEntry);

    // A flow that named a profile the file does not have runs with the file's own.
    for (const entry of chosenEntries) {
      const call = flowCall(entry.units[0])?.call, settings = call?.arguments[0];
      if (!settings || !ts.isObjectLiteralExpression(settings)) continue;
      const property = otherProfile(settings);
      if (!property) continue;
      for (const range of withoutItems(settings.properties, (i) => settings.properties[i] === property, settings.end - 1)) edit(entry.file, range.start, range.end, "");
      notes.push(`Flow ${entry.flow!.name} named the profile ${(property.initializer as ts.StringLiteralLike).text}; in the file ${runsWith}.`);
    }

    // Names: every name the file declares is its own, and reads the same from where it is used.
    const taken = new Set<string>(globals);
    for (const [module, bindings] of externals) for (const local of bindings.keys()) {
      if ([...externals].some(([other, theirs]) => other !== module && theirs.has(local))) throw new Error(`\`${local}\` is imported from two different modules in the project, which cannot be written in one file.`);
      taken.add(local);
    }
    const names = new Map<Entry, string>();
    const stem = (file: ts.SourceFile) => file === config ? "project" : camelCase(shown(file).replace(/\/index\.[cm]?[jt]s$/, "").split("/").at(-1)!.replace(/\.[cm]?[jt]s$/, ""));
    /** What importers call a default export that has no name of its own. */
    const defaultName = (entry: Entry): string => {
      for (const file of [config, ...order]) for (const from of imports(file)) {
        if (from.importClause?.name && imported(from) === entry.file) return from.importClause.name.text;
      }
      return stem(entry.file);
    };
    /** Whether `name`, written where the entry is used, would read as something declared there. */
    const captured = (entry: Entry, name: string) => (sites.get(entry) ?? []).some((node) => {
      if (ts.isIdentifier(node) && node.text === name) return false;
      return checker.getSymbolsInScope(node, ts.SymbolFlags.Value | ts.SymbolFlags.Type | ts.SymbolFlags.Namespace)
        .some((symbol) => symbol.name === name && !!symbol.declarations?.length && symbol.declarations.every((d) => !topStatement(d) && !importOf(d)));
    });
    const position = (entry: Entry) => order.indexOf(entry.file) * 1e9 + entry.units[0].pos;
    const others = [...entries.values()].filter((e) => !chosenEntries.includes(e) && e.units.some((unit) => kept.has(unit))).sort((x, y) => position(x) - position(y));
    const keptEntries = [...chosenEntries, ...others];
    for (const entry of keptEntries) {
      let wanted = entry.name ?? defaultName(entry);
      if (RESERVED.includes(wanted) || !/^[A-Za-z_$][\w$]*$/.test(wanted)) wanted = `${camelCase(wanted)}${entry.flow ? "Flow" : "Value"}`;
      const tries = [wanted, `${stem(entry.file)}${capital(wanted)}`];
      let name = tries.find((candidate) => !taken.has(candidate) && !captured(entry, candidate));
      for (let n = 2; !name; n++) { const candidate = `${wanted}${n}`; if (!taken.has(candidate) && !captured(entry, candidate)) name = candidate; }
      taken.add(name);
      names.set(entry, name);
      if (entry.name !== null && name !== entry.name) notes.push(`\`${entry.name}\` of ${shown(entry.file)} is \`${name}\` in the file: another module has the same name.`);
    }
    for (const [entry, nodes] of sites) {
      const name = names.get(entry)!;
      for (const node of nodes) {
        if (node.getText() === name) continue;
        const parent = node.parent, shorthand = ts.isShorthandPropertyAssignment(parent) || (ts.isBindingElement(parent) && parent.name === node && !parent.propertyName && ts.isObjectBindingPattern(parent.parent));
        edit(node.getSourceFile(), node.getStart(), node.end, shorthand ? `${node.getText()}: ${name}` : name);
      }
    }

    // The statements, as the file writes them.
    const dataFiles: string[] = [];
    const data = (path: string) => { if (path && !dataFiles.includes(path)) dataFiles.push(path); };
    const scan = (node: ts.Node) => {
      if (node.getSourceFile() === config && inside(node, skip)) return;
      if (ts.isCallExpression(node)) {
        const callee = node.expression, first = node.arguments[0];
        const reads = ts.isIdentifier(callee) ? callee.text === "csv" : ts.isPropertyAccessExpression(callee) && /^(read|lines)$/.test(callee.name.text) && /(^|\.)files$/.test(callee.expression.getText());
        if (reads && first && ts.isStringLiteralLike(first)) data(first.text);
      } else if (ts.isPropertyAssignment(node)) {
        const key = keyOf(node.name), value = node.initializer;
        if ((key === "file" || key === "records") && ts.isStringLiteralLike(value)) data(value.text);
        if ((key === "files" || key === "assets") && ts.isArrayLiteralExpression(value)) for (const item of value.elements) if (ts.isStringLiteralLike(item)) data(item.text);
      }
      ts.forEachChild(node, scan);
    };
    const parts: string[] = [];
    let previous: { file: ts.SourceFile; end: number } | null = null;
    for (const file of order) for (const statement of file.statements) {
      if (!kept.has(statement)) continue;
      const source = file.text, entry = [...entries.values()].find((e) => e.units.includes(statement));
      // `export default name;` of a module is the name itself.
      if (file !== config && ts.isExportAssignment(statement) && !entry) continue;
      scan(statement);
      const all = [...(edits.get(file) ?? [])];
      const flow = !!entry?.flow && chosen.has(entry.flow.id);
      const head = statement.getStart();
      if (ts.isExportAssignment(statement) && file !== config) {
        all.push({ start: head, end: statement.expression.getStart(), text: `${flow ? "export " : ""}const ${names.get(entry!)} = ` });
        if (source[statement.end - 1] !== ";") all.push({ start: statement.end, end: statement.end, text: ";" });
      } else if (ts.canHaveModifiers(statement) && !(file === config && statement === defined!.statement && ts.isExportAssignment(statement))) {
        const modifiers = ts.getModifiers(statement) ?? [];
        for (const modifier of modifiers) if (modifier.kind === ts.SyntaxKind.ExportKeyword || modifier.kind === ts.SyntaxKind.DefaultKeyword) {
          if (flow && modifier.kind === ts.SyntaxKind.ExportKeyword) continue;
          all.push({ start: modifier.getStart(), end: modifier.end + (source.slice(modifier.end).match(/^\s*/)?.[0].length ?? 0), text: "" });
        }
        if (flow && !modifiers.some((m) => m.kind === ts.SyntaxKind.ExportKeyword)) all.push({ start: head, end: head, text: "export " });
        // `export default function () { … }`: the name the file knows it by.
        if (entry && (ts.isFunctionDeclaration(statement) || ts.isClassDeclaration(statement)) && !statement.name) {
          const keyword = statement.getChildren(file).find((c) => c.kind === ts.SyntaxKind.FunctionKeyword || c.kind === ts.SyntaxKind.ClassKeyword);
          const at = ts.isFunctionDeclaration(statement) && statement.asteriskToken ? statement.asteriskToken.end : keyword?.end ?? head;
          all.push({ start: at, end: at + (source.slice(at).match(/^\s*/)?.[0].length ?? 0), text: ` ${names.get(entry)}` });
        }
      }
      const comments = ts.getLeadingCommentRanges(source, statement.getFullStart());
      const start = comments?.length ? comments[0].pos : head;
      const end = ts.getTrailingCommentRanges(source, statement.end)?.at(-1)?.end ?? statement.end;
      const inRange = all.filter((e) => e.start >= start && e.end <= end).sort((a, b) => a.start - b.start || a.end - b.end);
      let out = "", at = start;
      for (const e of inRange) {
        if (e.start < at) continue; // inside a range that is left out
        out += source.slice(at, e.start) + e.text;
        at = e.end;
      }
      out += source.slice(at, end);
      const together = previous?.file === file && /^[ \t]*\r?\n[ \t]*$/.test(source.slice(previous.end, start));
      if (parts.length) parts.push(together ? "\n" : "\n\n");
      parts.push(out);
      previous = { file, end };
    }

    const quote = /^import[^\n]*'/m.test(text) ? "'" : '"';
    const lines: string[] = [];
    for (const module of [...externals.keys()].sort((a, b) => Number(b === "breaktest") - Number(a === "breaktest"))) {
      const bindings = [...externals.get(module)!].sort(([a], [b]) => a.localeCompare(b));
      const from = ` from ${quote}${module}${quote};`;
      const named = bindings.filter(([, b]) => b.imported !== "*" && b.imported !== "default");
      const typed = named.length > 0 && named.every(([, b]) => b.typeOnly);
      const braces = named.length ? `{ ${named.map(([local, b]) => `${b.typeOnly && !typed ? "type " : ""}${b.imported === local ? local : `${b.imported} as ${local}`}`).join(", ")} }` : "";
      const main = bindings.find(([, b]) => b.imported === "default")?.[0];
      for (const [local, b] of bindings) if (b.imported === "*") lines.push(`import * as ${local}${from}`);
      if (main && typed) { lines.push(`import ${main}${from}`); lines.push(`import type ${braces}${from}`); }
      else if (main || braces) lines.push(`import ${typed ? "type " : ""}${[main, braces].filter(Boolean).join(", ")}${from}`);
    }
    const header = dataFiles.length
      ? `// Reads ${list(dataFiles)}, which ${dataFiles.length === 1 ? "is" : "are"} not part of this file: keep ${dataFiles.length === 1 ? "it" : "them"} beside this file, at ${dataFiles.length === 1 ? "that path" : "those paths"}.\n`
      : "";
    return { text: `${header}${lines.join("\n")}${lines.length ? "\n\n" : ""}${parts.join("")}\n`, dataFiles, notes };
  }

  return { name: projectName, flows, profiles, defaultProfile: profiles.find((p) => p.isDefault)?.name ?? profiles[0]?.name ?? null, testsFor, build };
}
