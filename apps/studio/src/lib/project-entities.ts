import ts from "typescript";
import {createTsService, virtualName, PROJECT, applyEdits} from "./ts-service.ts";
import { indentWidth } from "./editor-files.ts";
import {
  parseSource, selected, withoutRecordings,
  RESERVED,
  typescriptOutline,
  type TypeScriptNode,
} from "./typescript-plan.ts";
import type { OutlineNode } from "./backend.ts";

export type Patch = {
  file: string;
  before: string | null;
  after: string | null;
  cursor?: number;
  persist?: boolean;
};

/** Removing a module changes disk immediately. Save the matching manifest first,
 * and restore it after recreating the module on undo. Never auto-save unrelated edits. */
export function prepareModuleRemoval(patches: Patch[], savedManifest: string | undefined): Patch[] {
  if (!patches.some(p => p.after === null)) return patches;
  return patches.map(p => p.file === "" && p.before === savedManifest && p.after !== null
    ? { ...p, persist: true } : p).sort((a, b) => Number(a.after === null) - Number(b.after === null));
}
export type Entity =
  | "flows"
  | "tests"
  | "profiles"
  | "headers"
  | "transactions";
/** The new item opens directly in its editor, where its name can be changed. */
export function nextEntityName(outline: OutlineNode[], section: "tests" | "profiles", config?: string): string {
  const kind = section === "tests" ? "test" : "profile";
  const used = new Set(outline.filter(n => n.kind === kind).map(n => n.label));
  // The outline has no label for a computed key, even one that is plain text: ["test"].
  if (config !== undefined) try {
    for (const name of entryNames(collection(parseSource(config, "breaktest.config.ts"), section)).names) used.add(name);
  } catch { /* No collection to read: createEntity says why. */ }
  let name = kind;
  for (let i = 2; used.has(name); i++) name = kind + i;
  return name;
}

type Sources = Record<string, string>;

function identifier(label: string) {
  const words = label.match(/[a-z0-9_$]+/gi) ?? [];
  const id = words
    .map((word, i) =>
      i
        ? word[0].toUpperCase() + word.slice(1)
        : word[0].toLowerCase() + word.slice(1),
    )
    .join("");
  if (!/^[a-z_$][\w$]*$/i.test(id) || RESERVED.includes(id))
    throw new Error("Choose a name that can be a TypeScript identifier.");
  return id;
}

export function quoted(s: string, root: ts.SourceFile) {
  const sample = root.statements
    .find(ts.isImportDeclaration)
    ?.moduleSpecifier.getText(root);
  return sample?.startsWith("'")
    ? "'" + JSON.stringify(s).slice(1, -1).replace(/'/g, "\\'") + "'"
    : JSON.stringify(s);
}
export function collection(root: ts.SourceFile, section: string) {
  const expr = root.statements.find(ts.isExportAssignment)?.expression;
  const arg =
    expr &&
    ts.isCallExpression(expr) &&
    expr.expression.getText(root) === "defineProject" &&
    expr.arguments[0];
  if (!arg || !ts.isObjectLiteralExpression(arg))
    throw new Error("The project configuration is computed.");
  const obj = arg.properties.find(
    (p) =>
      ts.isPropertyAssignment(p) &&
      p.name.getText(root).replace(/^['"]|['"]$/g, "") === section,
  );
  if (
    !obj ||
    !ts.isPropertyAssignment(obj) ||
    !ts.isObjectLiteralExpression(obj.initializer)
  )
    throw new Error(
      "The " + section + " collection must be an object literal.",
    );
  return obj.initializer;
}
export function valid(
  file: string,
  before: string | null,
  after: string | null,
): Patch {
  if (after !== null && typescriptOutline(after, file).diagnostics.length)
    throw new Error(
      "This edit would produce invalid TypeScript in " +
        (file || "the configuration"),
    );
  return { file, before, after };
}

/** The entry names the source shows, and whether a spread or computed key hides others. */
function entryNames(obj: ts.ObjectLiteralExpression): { names: Set<string>; unresolved: boolean } {
  const names = new Set<string>();
  let unresolved = false;
  for (const { name } of obj.properties) {
    const key = name && ts.isComputedPropertyName(name) ? name.expression : name;
    if (key && (ts.isStringLiteralLike(key) || ts.isNumericLiteral(key) || (key === name && ts.isIdentifier(key))))
      names.add(key.text);
    else unresolved = true;
  }
  return { names, unresolved };
}

export class UnresolvedCollectionName extends Error {
  constructor(label: string) {
    super(`Studio can’t check every generated name. If “${label}” already exists, this entry will override it.`);
  }
}

export function createEntity(
  sources: Sources,
  outline: OutlineNode[],
  section: Entity,
  label: string,
  confirmedConfig?: string,
  /** Where the module of a new flow goes. */
  flowDirectory = "flows",
): Patch[] {
  label = label.trim();
  if (!label) throw new Error("Enter a name.");
  const config = sources[""],
    root = parseSource(config, "breaktest.config.ts");
  const q = (s: string) => quoted(s, root);
  const nl = config.includes("\r\n") ? "\r\n" : "\n";
  let next = config;
  const changes: Patch[] = [];
  function link(spec: string, binding?: string) {
    const imports = root.statements.filter(ts.isImportDeclaration);
    if (
      !binding &&
      imports.some(
        (n) =>
          ts.isStringLiteral(n.moduleSpecifier) &&
          n.moduleSpecifier.text === spec,
      )
    )
      return;
    const at = imports.at(-1)?.end ?? 0;
    let statement =
      "import " + (binding ? binding + " from " : "") + q(spec) + ";";
    next =
      next.slice(0, at) +
      (at ? nl : "") +
      statement +
      (at ? "" : nl) +
      next.slice(at);
  }
  if (section === "profiles" || section === "tests") {
    const obj = collection(root, section);
    const { names, unresolved } = entryNames(obj);
    if (names.has(label)) throw new Error("That name already exists.");
    if (unresolved && confirmedConfig !== config)
      throw new UnresolvedCollectionName(label);
    const base = config.slice(config.lastIndexOf("\n", obj.getStart(root)) + 1).match(/^[ \t]*/)![0];
    const unit = base.includes("\t") ? "\t" : " ".repeat(indentWidth(config));
    const indent = base + unit;
    let content = "{}";
    if (section === "tests") {
      const flow = outline.find((n) => n.kind === "flow");
      if (!flow) throw new Error("Add a flow first.");
      let id = flow.detail.split("#").at(-1)!;
      if (flow.file) {
        const spec = "./" + flow.file.replace(/\.ts$/, "");
        const imp = root.statements
          .filter(ts.isImportDeclaration)
          .find(
            (n) =>
              ts.isStringLiteral(n.moduleSpecifier) &&
              [spec, spec + ".ts"].includes(n.moduleSpecifier.text),
          );
        const names = imp?.importClause?.namedBindings;
        const existing =
          id === "default"
            ? imp?.importClause?.name?.text
            : names && ts.isNamedImports(names)
              ? names.elements.find(
                  (e) => (e.propertyName ?? e.name).text === id,
                )?.name.text
              : undefined;
        if (existing) id = existing;
        else {
          let alias = identifier(flow.label);
          while (new RegExp("\\b" + alias + "\\b").test(config))
            alias += "Flow";
          link(
            spec,
            id === "default" ? alias : "{ " + id + " as " + alias + " }",
          );
          id = alias;
        }
      }
      content = [
        "{",
        unit + "duration: " + q("1m") + ",",
        unit + "flows: [",
        unit.repeat(2) + "{",
        unit.repeat(3) + "flow: " + id + ",",
        unit.repeat(3) + "loops: 1,",
        unit.repeat(2) + "},",
        unit + "],",
        "}",
      ].join(nl + indent);
    }
    const last = obj.properties.at(-1);
    const close = obj.end - 1;
    const offset = next.length - config.length;
    const key = /^[a-z_$][\w$]*$/i.test(label) ? label : q(label);
    const tailStart = last?.end ?? obj.getStart(root) + 1;
    const tail = config.slice(tailStart, close).trimEnd();
    const separator = last && !obj.properties.hasTrailingComma ? "," : "";
    next =
      next.slice(0, tailStart + offset) + separator + tail +
      nl + indent + key + ": " + content + "," + nl + base +
      next.slice(close + offset);
  } else {
    const id = identifier(label);
    const slug = label
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-|-$/g, "");
    const file =
      section === "flows"
        ? flowDirectory + "/" + slug + ".ts"
        : section === "transactions" ? functionsFile : "shared/" + section + ".ts";
    const before = sources[file] ?? null;
    if (section === "flows" && before !== null)
      throw new Error(file + " already exists.");
    if (before && new RegExp("\\b" + id + "\\b").test(before))
      throw new Error(id + " already occurs in " + file);
    const typed =
      before &&
      /import\s+(?:type\s+)?\{[^}]*\bVU\b[^}]*\}\s+from\s+["']breaktest["']/.test(
        before,
      );
    const body = nl + " ".repeat(indentWidth(before || config));
    const content =
      section === "flows"
        ? "import { flow } from " +
          q("breaktest") +
          ";" +
          nl +
          nl +
          "export default flow({ name: " +
          q(label) +
          " }, async (vu) => {" +
          body +
          nl +
          "});"
        : section === "headers"
          ? `export const ${id} = { "Accept": "*/*" };`
          : (typed
              ? ""
              : "import type { VU } from " + q("breaktest") + ";" + nl + nl) +
            "export async function " +
            id +
            "(vu: VU) {" + body + nl + "}";
    const prefix = before ? before + nl : "";
    const patch = valid(file, before, prefix + content + nl);
    if (section !== "headers") patch.cursor = prefix.length + content.lastIndexOf(body) + body.length;
    changes.push(patch);
    link("./" + file.replace(/\.ts$/, ""));
  }
  if (config !== next) changes.push(valid("", config, next));
  return changes;
}

/** Prepare one undoable edit for a flow and the literal test entries that use it. */
export function planFlowDeletion(sources: Sources, node: OutlineNode) {
  const config = sources[""];
  const root = parseSource(config, "breaktest.config.ts");
  const file = node.file ?? "";
  const exported = node.detail.split("#").at(-1)!;
  const aliases = new Set<string>();
  const removedTests: string[] = [];
  const updatedTests: string[] = [];
  const edits: {start:number; end:number; text:string}[] = [];
  function edit(n:ts.Node, text = "", comma = false) {
    const tail = comma ? config.slice(n.end).match(/^([ \t]*,)/)?.[0] ?? "" : "";
    edits.push({start:n.getStart(root), end:n.end + tail.length, text});
  }
  if (!file) aliases.add(exported);
  for (const imp of root.statements) {
    if (!file || !ts.isImportDeclaration(imp) || !ts.isStringLiteral(imp.moduleSpecifier) ||
        imp.moduleSpecifier.text.replace(/^\.\//,"").replace(/\.ts$/,"") !== file.replace(/\.ts$/,"")) continue;
    const clause = imp.importClause;
    if (!clause) continue;
    const removeDefault = exported === "default" && !!clause.name;
    if (removeDefault) aliases.add(clause.name!.text);
    const named = clause.namedBindings;
    const bindings = named && ts.isNamedImports(named) ? named.elements : [];
    const matched = bindings.filter(b => (b.propertyName ?? b.name).text === exported);
    if (!removeDefault && !matched.length) continue;
    matched.forEach(b => aliases.add(b.name.text));
    const rest = bindings.filter(b => !matched.includes(b));
    const keep = [!removeDefault && clause.name?.text,
      named && ts.isNamespaceImport(named) ? named.getText(root) :
        rest.length ? "{ " + rest.map(b=>b.getText(root)).join(", ") + " }" : ""
    ].filter(Boolean);
    if (keep.length) edit(clause, keep.join(", "));
    else edit(imp, "import " + imp.moduleSpecifier.getText(root) + ";");
  }
  if (aliases.size) {
    const project = root.statements.find(ts.isExportAssignment)?.expression;
    const options = project && ts.isCallExpression(project) ? project.arguments[0] : undefined;
    function property(n:ts.Node | undefined, key:string) {
      if (!n || !ts.isObjectLiteralExpression(n)) return;
      return n.properties.find((p): p is ts.PropertyAssignment => ts.isPropertyAssignment(p) &&
        (ts.isIdentifier(p.name) || ts.isStringLiteral(p.name)) && p.name.text === key)?.initializer;
    }
    const tests = property(options, "tests");
    if (tests && ts.isObjectLiteralExpression(tests)) for (const test of tests.properties) {
      if (!ts.isPropertyAssignment(test)) continue;
      const flows = property(test.initializer, "flows");
      if (!flows || !ts.isArrayLiteralExpression(flows)) continue;
      const matches = flows.elements.filter(item=>{
        const flow = property(item, "flow");
        return flow && ts.isIdentifier(flow) && aliases.has(flow.text);
      });
      if (!matches.length) continue;
      const name = test.name.getText(root);
      if (matches.length === flows.elements.length) { removedTests.push(name); edit(test,"",true); }
      else { updatedTests.push(name); matches.forEach(item=>edit(item,"",true)); }
    }
    // An alias in arbitrary project code needs a human decision about its replacement.
    function inspect(n:ts.Node) {
      if (edits.some(e=>n.getStart(root)>=e.start && n.end<=e.end)) return;
      if (!file && n.getStart(root) === (node as TypeScriptNode).source?.start && n.end === (node as TypeScriptNode).source?.end) return;
      if (ts.isIdentifier(n) && aliases.has(n.text) &&
          !(ts.isPropertyAssignment(n.parent) && n.parent.name===n) &&
          !(ts.isPropertyAccessExpression(n.parent) && n.parent.name===n)) {
        throw new Error("Update the custom reference to " + n.text + " at breaktest.config.ts:" +
          (root.getLineAndCharacterOfPosition(n.getStart(root)).line+1) + " before deleting this flow.");
      }
      ts.forEachChild(n,inspect);
    }
    inspect(root);
  }
  let next = config;
  for(const e of edits.sort((a,b)=>b.start-a.start)) {
    next=next.slice(0,e.start)+e.text+next.slice(e.end);
    if(!e.text) next=withoutBlankLine(next,e.start);
  }
  const patches = deleteEntity({...sources,"":next},node);
  const manifest = patches.find(p=>p.file==="");
  if(manifest) manifest.before=config;
  else if(next!==config) patches.unshift(valid("",config,next));
  return {patches,removedTests,updatedTests};
}

/** `text` without the line around `at` when a removal left only white space on it. */
export function withoutBlankLine(text: string, at: number): string {
  const from = text.lastIndexOf("\n", at - 1) + 1;
  const newline = text.indexOf("\n", at);
  const to = newline < 0 ? text.length : newline + 1;
  return from > 0 && text.slice(from, to).trim() === "" ? text.slice(0, from) + text.slice(to) : text;
}

/** Follow profile values through the actual bindings, including imports and shorthand
 * properties. Never evaluate project code or recurse indefinitely on cyclic aliases. */
function referencesProfile(property: ts.PropertyAssignment | ts.ShorthandPropertyAssignment, name: string, checker: ts.TypeChecker): boolean {
  const seen = new Set<ts.Node>();
  function matches(value: ts.Expression): boolean {
    if (seen.has(value)) return false;
    seen.add(value);
    if (ts.isStringLiteralLike(value)) return value.text === name;
    if (ts.isConditionalExpression(value)) return matches(value.whenTrue) || matches(value.whenFalse);
    if (ts.isBinaryExpression(value)) return matches(value.left) || matches(value.right);
    if (ts.isCallExpression(value)) return value.arguments.some(matches);
    if (ts.isParenthesizedExpression(value) || ts.isAsExpression(value) || ts.isSatisfiesExpression(value) || ts.isNonNullExpression(value))
      return matches(value.expression);
    if (ts.isElementAccessExpression(value)) {
      // The key selects a property. Its own initializer is not the profile value.
      const object = checker.getTypeAtLocation(value.expression).getNonNullableType();
      const key = checker.getTypeAtLocation(value.argumentExpression);
      return (key.isUnion() ? key.types : [key]).some(k =>
        (k.isStringLiteral() || k.isNumberLiteral()) && declared(object.getProperty(String(k.value))));
    }
    return declared(ts.isShorthandPropertyAssignment(value.parent)
      ? checker.getShorthandAssignmentValueSymbol(value.parent)
      : checker.getSymbolAtLocation(value));
  }
  function declared(symbol: ts.Symbol | undefined): boolean {
    if (!symbol) return false;
    if (symbol.flags & ts.SymbolFlags.Alias) symbol = checker.getAliasedSymbol(symbol);
    const decl = symbol.valueDeclaration;
    if (!decl) return false;
    if (ts.isShorthandPropertyAssignment(decl)) return matches(decl.name);
    // `const { env } = settings`: the property it takes, else its default.
    if (ts.isBindingElement(decl) && ts.isObjectBindingPattern(decl.parent) && !decl.dotDotDotToken) {
      const key = decl.propertyName ?? decl.name;
      if ((ts.isIdentifier(key) || ts.isStringLiteralLike(key)) && !seen.has(decl)) {
        seen.add(decl);
        if (declared(checker.getTypeAtLocation(decl.parent).getProperty(key.text))) return true;
      }
    }
    return (ts.isVariableDeclaration(decl) || ts.isPropertyAssignment(decl) || ts.isParameter(decl) || ts.isBindingElement(decl) || ts.isEnumMember(decl))
      && !!decl.initializer && matches(decl.initializer);
  }
  return matches(ts.isPropertyAssignment(property) ? property.initializer : property.name);
}

export function deleteEntity(sources: Sources, node: OutlineNode): Patch[] {
  if (node.kind !== "profile") return checkedDeletion(sources, node);
  const service = createTsService({ libs: {}, breaktest: "", native: "", playwright: "", expect: "" });
  try {
    for (const [path, text] of Object.entries(sources))
      service.setFile(virtualName(path || "breaktest.config.ts"), text);
    return checkedDeletion(sources, node, service.getProgram());
  } finally {
    service.dispose();
  }
}

function checkedDeletion(sources: Sources, node: OutlineNode, program?: ts.Program): Patch[] {
  const file = node.file ?? "",
    source = sources[file],
    root = parseSource(source, file);
  const row = typescriptOutline(source, file).outline.find(
    (n) =>
      n.kind === node.kind &&
      n.label === node.label &&
      n.path.join("/") === node.path.join("/"),
  ) as TypeScriptNode | undefined;
  if (!row) throw new Error("The source changed. Select the element again.");
  let { start, end } = row.source;
  const uses: string[] = [];
  const moduleLinks: {path:string; statement:ts.ImportDeclaration|ts.ExportDeclaration}[] = [];
  const exported = node.kind === "flow" ? row.detail : node.label;
  const checker = program?.getTypeChecker();
  const byName = node.kind === "test" || node.kind === "profile";
  function namesEntity(n: ts.Node): boolean {
    const { parent } = n;
    return ((ts.isPropertyAccessExpression(parent) && parent.name === n) || (ts.isElementAccessExpression(parent) && parent.argumentExpression === n))
      && ts.isPropertyAccessExpression(parent.expression) && parent.expression.name.text === node.kind + "s";
  }
  for (const [path, text] of Object.entries(sources)) {
    // Declarations describe the API. Literal types such as vu.stop("test")
    // do not refer to project entities.
    if (path.endsWith(".d.ts")) continue;
    const tree = program?.getSourceFile(virtualName(path || "breaktest.config.ts")) ?? parseSource(text, path);
    function visit(n: ts.Node) {
      if (path === file && n.getStart(tree) >= start && n.end <= end) return;
      if (checker && (ts.isPropertyAssignment(n) || ts.isShorthandPropertyAssignment(n)) &&
          (ts.isIdentifier(n.name) || ts.isStringLiteralLike(n.name)) && n.name.text === "profile" &&
          referencesProfile(n, exported, checker)) mark(n);
      if (
        (ts.isImportDeclaration(n) || ts.isExportDeclaration(n)) &&
        n.moduleSpecifier && ts.isStringLiteral(n.moduleSpecifier) && n.moduleSpecifier.text.startsWith(".")
      ) {
        const components = path.split("/").slice(0, -1);
        for (const part of n.moduleSpecifier.text.split("/")) {
          if (part === "..") components.pop();
          else if (part !== ".") components.push(part);
        }
        if (
          components.join("/").replace(/\.ts$/, "") ===
          file.replace(/\.ts$/, "")
        ) {
          moduleLinks.push({path,statement:n});
          if (ts.isExportDeclaration(n)) { mark(n); return; }
          if (!n.importClause) return;
          const bindings = n.importClause.namedBindings;
          if (
            (exported === "default" && n.importClause.name) ||
            (bindings &&
              (ts.isNamespaceImport(bindings) ||
                bindings.elements.some(
                  (e) => (e.propertyName ?? e.name).text === exported,
                )))
          )
            mark(n);
        }
      }
      if (
        (ts.isIdentifier(n) || ts.isStringLiteralLike(n)) &&
        n.text === exported &&
        (!byName || namesEntity(n)) &&
        (node.kind !== "flow" || path === file) &&
        !["default"].includes(exported)
      ) {
        if (
          ts.isPropertyAssignment(n.parent) &&
          n === n.parent.name &&
          node.kind !== "headerProfile"
        )
          return;
        mark(n);
      }
      ts.forEachChild(n, visit);
    }
    function mark(n: ts.Node) {
      uses.push(
        (path || "breaktest.config.ts") +
          ":" +
          (tree.getLineAndCharacterOfPosition(n.getStart(tree)).line + 1),
      );
    }
    visit(tree);
  }
  if (uses.length)
    throw new Error("Still used at " + [...new Set(uses)].join(", "));
  if (node.kind === "test" || node.kind === "profile") {
    const container = collection(
      root,
      node.kind === "test" ? "tests" : "profiles",
    );
    const comma = container
      .getChildren(root)
      .flatMap((n) => n.getChildren(root))
      .filter((n) => n.kind === ts.SyntaxKind.CommaToken);
    const pos = comma.find((n) => n.getStart(root) >= end);
    const token = pos ?? comma.at(-1);
    const rest = source.slice(0, start) + source.slice(end);
    if (token) {
      const i = token.getStart(root) - (pos ? end - start : 0);
      return [valid(file, source, withoutBlankLine(rest.slice(0, i) + rest.slice(i + 1), pos ? start : start - 1))];
    }
  }
  const remaining = source.slice(0, start) + source.slice(end);
  // A Studio-created flow module has only this import after its declaration is removed.
  // Leave files containing comments, other declarations, or imports under user control.
  if (node.kind === "flow" && /^flows\/(?:[^/]+\/)*[\w-]+\.ts$/.test(file) &&
      /^\s*import\s*\{\s*flow\s*\}\s*from\s*["']breaktest["'];?\s*$/.test(remaining)) {
    const config = sources[""];
    const manifest = parseSource(config, "breaktest.config.ts");
    if (moduleLinks.length && moduleLinks.every(link => link.path === "" &&
        ts.isImportDeclaration(link.statement) && !link.statement.importClause)) {
      let next = config;
      for (const {statement} of moduleLinks.slice().reverse()) {
        next = next.slice(0, statement.getStart(manifest)) + next.slice(statement.end).replace(/^\r?\n/,"");
      }
      return [valid("", config, next), valid(file,source,null)];
    }
  }
  return [valid(file, source, remaining)];
}

/** Rename the profile key and literal profile references on tests and flows in one undoable edit. */
export function renameProfile(sources: Sources, from: string, to: string): Patch[] {
  to = to.trim();
  if (!to) throw new Error("Enter a profile name.");
  const config = parseSource(sources[""], "breaktest.config.ts");
  const profiles = collection(config, "profiles");
  const key = (p: ts.ObjectLiteralElementLike) =>
    p.name && (ts.isIdentifier(p.name) || ts.isStringLiteralLike(p.name)) ? p.name.text : null;
  const target = profiles.properties.find(p => key(p) === from);
  if (!target?.name || profiles.properties.some(p => !key(p))) throw new Error("Cannot rename a computed profile.");
  if (profiles.properties.some(p => key(p) === to)) throw new Error("That profile name already exists.");
  const patches: Patch[] = [];
  for (const [file, before] of Object.entries(sources)) {
    if (file.endsWith(".d.ts") || file === "breaktest.config.ts") continue;
    const root = file ? parseSource(before, file) : config;
    const spans: ts.Node[] = file ? [] : [target.name];
    function refs(options: ts.Expression | undefined) {
      if (!options || !ts.isObjectLiteralExpression(options)) return;
      for (const prop of options.properties) {
        if (ts.isPropertyAssignment(prop) && key(prop) === "profile" && ts.isStringLiteralLike(prop.initializer) && prop.initializer.text === from)
          spans.push(prop.initializer);
      }
    }
    function visit(n: ts.Node) {
      if (ts.isCallExpression(n) && ts.isIdentifier(n.expression)) {
        if (n.expression.text === "flow") refs(n.arguments[0]);
        if (n.expression.text === "defineProject" && n.arguments[0] && ts.isObjectLiteralExpression(n.arguments[0])) {
          const tests = n.arguments[0].properties.find(p => key(p) === "tests");
          if (tests && ts.isPropertyAssignment(tests) && ts.isObjectLiteralExpression(tests.initializer))
            for (const p of tests.initializer.properties) {
              if (!ts.isPropertyAssignment(p)) continue;
              refs(p.initializer);
              // Each entry of a test's `flows` array can name its own profile.
              if (!ts.isObjectLiteralExpression(p.initializer)) continue;
              const flows = p.initializer.properties.find(f => key(f) === "flows");
              if (flows && ts.isPropertyAssignment(flows) && ts.isArrayLiteralExpression(flows.initializer))
                for (const entry of flows.initializer.elements) refs(entry);
            }
        }
      }
      ts.forEachChild(n, visit);
    }
    visit(root);
    let after = before;
    for (const n of spans.sort((a,b) => b.pos-a.pos)) {
      const replacement = n === target.name && /^[A-Za-z_$][\w$]*$/.test(to) ? to : quoted(to, root);
      after = after.slice(0,n.getStart(root)) + replacement + after.slice(n.end);
    }
    if (after !== before) patches.push(valid(file,before,after));
  }
  return patches;
}

function testProperty(source: string, from: string, to: string) {
  const root = parseSource(source, "breaktest.config.ts");
  const tests = collection(root, "tests");
  const named = tests.properties.map(p => {
    if (!ts.isPropertyAssignment(p) || !(ts.isIdentifier(p.name) || ts.isStringLiteralLike(p.name))) {
      throw new Error("Edit computed test names in Code.");
    }
    return { key: p.name.text, property: p };
  });
  const item = named.find(p => p.key === from)?.property;
  if (!item) throw new Error("Select the test again.");
  if (named.some(p => p.key === to)) throw new Error("That test name already exists.");
  return {root, item};
}

export function renameTest(sources: Sources, from: string, to: string): Patch[] {
  to = to.trim();
  if (!to) throw new Error("Enter a test name.");
  const source = sources[""];
  const {root,item} = testProperty(source,from,to);
  return [valid("", source, source.slice(0,item.name.getStart(root)) + quoted(to,root) + source.slice(item.name.end))];
}

export function duplicateEntity(sources: Sources, outline: OutlineNode[], node: OutlineNode) {
  const file = node.file ?? "";
  const source = sources[file];
  const taken = new Set(outline.filter(n => n.kind === node.kind).map(n => n.label));
  let label = node.label + " copy";
  for (let i = 2; taken.has(label); i++) label = node.label + " copy " + i;
  let after: string;
  if (node.kind === "test") {
    const {root,item} = testProperty(source,node.label,label);
    const at = item.getStart(root);
    const indent = source.slice(source.lastIndexOf("\n",at)+1,at).match(/^\s*/)?.[0] ?? "";
    after = source.slice(0,item.end) + ",\n" + indent + quoted(label,root) + ": " + item.initializer.getText(root) + source.slice(item.end);
  } else {
    const {root, syntax} = selected(source,node);
    const expr = ts.isExportAssignment(syntax) ? syntax.expression : ts.isVariableStatement(syntax) ? syntax.declarationList.declarations[0]?.initializer : undefined;
    if (!expr || !ts.isCallExpression(expr) || expr.expression.getText(root) !== "flow") throw new Error("Select the flow again.");
    const options = expr.arguments[0];
    if (!options || !ts.isObjectLiteralExpression(options)) throw new Error("Edit computed flow options in Code.");
    const name = options.properties.find(p => ts.isPropertyAssignment(p) && p.name.getText(root).replace(/^['"]|['"]$/g,"") === "name");
    const insert = options.end - 1;
    const separator = options.properties.length && !options.properties.hasTrailingComma ? ", " : "";
    const rename = name && ts.isPropertyAssignment(name)
      ? {start: name.initializer.getStart(root), end: name.initializer.end, text: quoted(label,root)}
      : {start: insert, end: insert, text: separator + "name: " + quoted(label,root)};
    const code = withoutRecordings(root,source,expr,[rename]);
    let binding = "flowCopy";
    for (let i = 2; new RegExp("\\b" + binding + "\\b").test(source); i++) binding = "flowCopy" + i;
    after = source.trimEnd() + "\n\nexport const " + binding + " = " + code + ";\n";
  }
  return { label, patches: [valid(file,source,after)] };
}

export const functionsFile = "shared/functions.ts";

/** Let TypeScript relocate imports, exports and call sites across all project buffers. */
export function moveFunctionFile(sources:Sources, file:string, node:OutlineNode, configName:string):Patch[] {
  if (file===functionsFile) throw new Error("This function is already in "+functionsFile);
  const {syntax} = selected(sources[file],node);
  if (!ts.isFunctionDeclaration(syntax) || !syntax.name) throw new Error("Select a top-level function.");
  const dest = sources[functionsFile];
  if (dest && parseSource(dest,functionsFile).statements.some(s=>ts.isFunctionDeclaration(s) && s.name?.text===syntax.name!.text))
    throw new Error(syntax.name.text+" already exists in "+functionsFile);
  const service=createTsService({libs:{},breaktest:"export interface VU {}",native:"",playwright:"",expect:""});
  try {
    for(const [path,code] of Object.entries(sources)) if(path!==configName) service.setFile(virtualName(path || configName),code);
    const edits=service.moveFunction(virtualName(file || configName),syntax.getStart(),syntax.end,virtualName(functionsFile));
    return edits.map(edit=>{
      const path=edit.fileName.slice(PROJECT.length+1);
      const key=path===configName ? "" : path;
      const before=sources[key] ?? null;
      return valid(key,before,applyEdits(before ?? "",edit.textChanges.map(({span,newText})=>({from:span.start,to:span.start+span.length,insert:newText}))));
    });
  } finally {service.dispose();}
}
