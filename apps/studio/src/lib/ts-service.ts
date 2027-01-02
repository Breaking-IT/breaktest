// A TypeScript language service for the code editor: completion, hover, signature help and type
// diagnostics over a virtual file system. It holds the project's .ts/.js files (the editor's
// buffers), the declarations of the host module "breaktest" and the standard library, and nothing
// else, so it runs the same in a Web Worker (ts-worker.ts) and in node (the tests).
//
// The module does not import the declaration texts: the worker reads them with Vite's `?raw`
// (ts-declarations.ts), the tests read them from disk, and both hand them to `createTsService`.
import { tokenAt, variableAt, headersAt, headerObjects, headerProperty, headerCompletionAt } from "./ts-navigation.ts";
import { commonHeaders, headerHint } from "./http-headers.ts";
import { requestIds } from "./request-ids.ts";
import { csvPreview } from "./csv-preview.ts";
import ts from "typescript";
import { scanVars, varsDeclaration, type VarItem } from "./list-vars.ts";

export type Declarations = {
  /** The standard library: `lib.es5.d.ts` … `lib.es2022.d.ts` by file name. */
  libs: Record<string, string>;
  /** `packages/breaktest/index.d.ts`, `native.d.ts`, and `playwright.d.ts` and `expect.d.ts` (which index.d.ts references). */
  breaktest: string;
  native: string;
  playwright: string;
  /** `packages/breaktest/expect.d.ts`: Playwright's `expect`, which index.d.ts references. */
  expect: string;
};

/** Project files live under this folder of the virtual file system. */
export const PROJECT = "/project";
const LIB = "/lib";
const TYPES = "/types/breaktest";
const SHIM = "/types/shim.d.ts";
/** The project's known variables as properties of `vu.vars` (list-vars.ts), rebuilt as its files change. */
const VARS = "/types/vars.d.ts";

/** `Console` is a DOM/Node type; the declarations use it for `vu.log`, and no DOM library is loaded. */
const SHIM_TEXT = `interface Console { debug(...data: any[]): void; info(...data: any[]): void; log(...data: any[]): void; warn(...data: any[]): void; error(...data: any[]): void }
declare var console: Console;
`;

export const isSource = (file: string) => /\.[cm]?[jt]s$/.test(file) && !/\.d\.[cm]?ts$/.test(file);

/** The project's name for a file of the editor: relative to the project folder. */
export const virtualName = (relative: string) => `${PROJECT}/${relative.replace(/^\.?\/+/, "")}`;

export type Edit = { from: number; to: number; insert: string };

/** Applies edits given in the coordinates of `text` before any of them (a CodeMirror change set). */
export function applyEdits(text: string, edits: Edit[]): string {
  let out = "", at = 0;
  for (const e of [...edits].sort((a, b) => a.from - b.from)) { out += text.slice(at, e.from) + e.insert; at = e.to; }
  return out + text.slice(at);
}

/** What the snapshot of a new text changed against an older one: the common start and end are kept,
 * which is what lets the compiler reparse only the changed part of a 441 KB file. */
function changeRange(oldText: string, newText: string): ts.TextChangeRange {
  const max = Math.min(oldText.length, newText.length);
  let start = 0;
  while (start < max && oldText.charCodeAt(start) === newText.charCodeAt(start)) start++;
  let end = 0;
  while (end < max - start && oldText.charCodeAt(oldText.length - 1 - end) === newText.charCodeAt(newText.length - 1 - end)) end++;
  return { span: { start, length: oldText.length - start - end }, newLength: newText.length - start - end };
}

class Snapshot implements ts.IScriptSnapshot {
  readonly text: string;
  constructor(text: string) { this.text = text; }
  getText(start: number, end: number) { return this.text.substring(start, end); }
  getLength() { return this.text.length; }
  getChangeRange(old: ts.IScriptSnapshot): ts.TextChangeRange | undefined {
    return old instanceof Snapshot ? changeRange(old.text, this.text) : undefined;
  }
}

export type CompletionItem = {
  name: string; kind: string; kindModifiers?: string; sortText: string;
  documentation?: string;
  insertText?: string; replacementSpan?: { start: number; length: number };
  source?: string; data?: unknown; hasAction?: boolean; isRecommended?: boolean;
};
export type Completions = {
  entries: CompletionItem[];
  isMemberCompletion: boolean; isNewIdentifierLocation: boolean;
  /** Where the typed word starts, when the compiler knows (inside a string it is after the quote). */
  replacement?: { start: number; length: number };
};
export type Details = {
  display: string; documentation: string; tags: { name: string; text: string }[];
  /** Edits of the file that the completion needs (an import), in the coordinates of the text. */
  edits: Edit[];
};
export type Target = { file: string; pos: number; label: string };
export type Definition = { targets: Target[]; hover?: Hover | null };
export type Hover = { targets?:Target[]; start: number; length: number; display: string; documentation: string; tags: { name: string; text: string }[] };
export type Problem = { from: number; to: number; severity: "error" | "warning" | "info"; message: string; code: number; syntax: boolean };
export type Signature = {
  start: number; active: number; activeParameter: number;
  items: { prefix: string; parameters: { label: string; documentation: string }[]; separator: string; suffix: string; documentation: string; examples?: string[] }[];
};

const flatten = (parts: ts.SymbolDisplayPart[] | undefined) => ts.displayPartsToString(parts ?? []);
const tagsOf = (tags: ts.JSDocTagInfo[] | undefined) => (tags ?? []).map((t) => ({ name: t.name, text: flatten(t.text) }));

export const compilerOptions: ts.CompilerOptions = {
  target: ts.ScriptTarget.ES2022,
  module: ts.ModuleKind.ESNext,
  moduleResolution: ts.ModuleResolutionKind.Bundler,
  strict: true,
  noEmit: true,
  allowJs: true,
  checkJs: false,
  skipLibCheck: true,
  allowImportingTsExtensions: true,
  isolatedModules: true,
  esModuleInterop: true,
  types: [],
  lib: ["lib.es2022.d.ts"],
};

export function createTsService(decl: Declarations) {
  type Entry = { text: string; version: number; snapshot?: Snapshot };
  const files = new Map<string, Entry>();
  let sources: string[] = [];
  const fixed = new Map<string, string>([
    [`${TYPES}/index.d.ts`, decl.breaktest],
    [`${TYPES}/native.d.ts`, decl.native],
    [`${TYPES}/playwright.d.ts`, decl.playwright],
    [`${TYPES}/expect.d.ts`, decl.expect],
    [SHIM, SHIM_TEXT],
    ...Object.entries(decl.libs).map(([name, text]) => [`${LIB}/${name}`, text] as [string, string]),
  ]);
  const roots = [`${TYPES}/index.d.ts`, `${TYPES}/native.d.ts`, `${TYPES}/playwright.d.ts`, `${TYPES}/expect.d.ts`, SHIM, VARS];
  // The declaration of the known variables: its text and version, and per project file the
  // extractors found in the version last scanned. Scanned before a query, only when files changed.
  const vars = { text: varsDeclaration([]), version: 1, dirty: false };
  const scanned = new Map<string, { version: number; dataVersion: number; names: VarItem[]; csv: Set<string> }>();
  fixed.set(VARS, vars.text);
  const dirs = new Set<string>(["/", PROJECT, LIB, "/types", TYPES]);
  const read = (file: string) => files.get(file)?.text ?? fixed.get(file);

  const host: ts.LanguageServiceHost = {
    getCompilationSettings: () => compilerOptions,
    getScriptFileNames: () => [...roots, ...sources],
    getScriptVersion: (file) => { const e = files.get(file); return e ? String(e.version) : file === VARS ? String(vars.version) : "0"; },
    getScriptSnapshot: (file) => {
      const e = files.get(file);
      if (e) return (e.snapshot ??= new Snapshot(e.text));
      const text = fixed.get(file);
      return text === undefined ? undefined : new Snapshot(text);
    },
    getCurrentDirectory: () => PROJECT,
    getDefaultLibFileName: () => `${LIB}/lib.es2022.d.ts`,
    fileExists: (file) => read(file) !== undefined,
    readFile: (file) => read(file),
    directoryExists: (dir) => dirs.has(dir) || [...files.keys()].some((f) => f.startsWith(`${dir}/`)),
    getDirectories: () => [],
    realpath: (p) => p,
    useCaseSensitiveFileNames: () => true,
  };
  const service = ts.createLanguageService(host, ts.createDocumentRegistry(true, PROJECT), ts.LanguageServiceMode.Semantic);

  let dataVersion = 0;
  let deferVariableScanUntil = 0;
  const touch = (file: string, text: string) => {
    const e = files.get(file);
    if (e) { if (e.text === text) return false; e.text = text; e.version++; e.snapshot = undefined; }
    else files.set(file, { text, version: 1 });
    if (!isSource(file)) dataVersion++;
    sources = [...files.keys()].filter(isSource);
    vars.dirty = true;
    return true;
  };
  /** Brings the declaration of the known variables up to date with the project's files. The
   * files come parsed from the service's own program, so an edit is not parsed twice; a file is
   * walked again only when its version changed. */
  const syncVars = () => {
    if (!vars.dirty) return;
    vars.dirty = false;
    const program = service.getProgram();
    const found: [string, VarItem[]][] = [];
    for (const file of sources) {
      const version = files.get(file)!.version;
      let s = scanned.get(file);
      if (!s || s.version !== version || (s.csv.size && s.dataVersion !== dataVersion)) {
        const source = program?.getSourceFile(file);
        const csv = new Set<string>();
        const names = source ? scanVars(source, file.slice(PROJECT.length + 1), (path, delimiter, quoted) => {
          csv.add(path);
          return csvPreview(read(virtualName(path)) ?? "", delimiter, 2, quoted);
        }) : [];
        s = { version, dataVersion, names, csv };
        scanned.set(file, s);
      }
      found.push([file.slice(PROJECT.length + 1), s.names]);
    }
    for (const file of [...scanned.keys()]) if (!files.has(file)) scanned.delete(file);
    const text = varsDeclaration(found);
    if (text !== vars.text) { vars.text = text; vars.version++; fixed.set(VARS, text); }
  };

  function origins(name: string, file: string, pos: number): Target[] {
    let scope = token(file, pos);
    while (scope && !(ts.isCallExpression(scope) && ts.isIdentifier(scope.expression) && scope.expression.text === "flow")) scope = scope.parent;
    const targets: Target[] = [];
    for (const {names} of scanned.values()) for (const item of names) {
      if (item.name !== name || !item.origin) continue;
      targets.push({ file: virtualName(item.file), pos: item.pos, label: `${item.origin} — ${item.file}:${item.line}` });
    }
    const distance = (t: Target) => t.file === file && t.pos < pos && (!scope || t.pos >= scope.pos) ? pos - t.pos : Infinity;
    return targets.sort((a,b) => distance(a) - distance(b));
  }
  let headerCache: { program: ts.Program; objects: ReturnType<typeof headerObjects> } | undefined;
  function usedHeaderObjects(program: ts.Program) {
    if (headerCache?.program !== program) headerCache = { program, objects: headerObjects(program, sources) };
    return headerCache.objects;
  }
  function isHeaderObject(program: ts.Program, object: ts.ObjectLiteralExpression) {
    const parent = object.parent;
    if (ts.isPropertyAssignment(parent) && (ts.isIdentifier(parent.name) || ts.isStringLiteral(parent.name)) && parent.name.text === "headers") return true;
    let declaration = parent;
    while (ts.isAsExpression(declaration) || ts.isSatisfiesExpression(declaration) || ts.isParenthesizedExpression(declaration)) declaration = declaration.parent;
    return ts.isVariableDeclaration(declaration) &&
      (object.getSourceFile().fileName.endsWith("/shared/headers.ts") || usedHeaderObjects(program).has(object));
  }
  function token(file: string, pos: number) {
    const source = service.getProgram()?.getSourceFile(file);
    return source && tokenAt(source, pos);
  }
  return {
    getProgram: () => service.getProgram()!,
    moveFunction(file:string, pos:number, end:number, targetFile:string) {
      const result = service.getEditsForRefactor(file,{indentSize:4,tabSize:4,convertTabsToSpaces:true,newLineCharacter:"\n"},{pos,end},
        "Move to file","Move to file",{allowTextChangesInNewFiles:true},{targetFile});
      if (!result?.edits.length) throw new Error(result?.notApplicableReason ?? "TypeScript could not move this function.");
      return result.edits;
    },
    /** The edits of relative imports for a file that moves, in it and in the files that name it. */
    renameFile: (from: string, to: string) => service.getEditsForFileRename(from, to,
      {indentSize:4,tabSize:4,convertTabsToSpaces:true,newLineCharacter:"\n"}, {importModuleSpecifierEnding:"minimal"}),
    /** Replaces (or adds) a file's text. */
    setFile: (file: string, text: string) => touch(file, text),
    /** Applies the editor's changes to a file; false when the service does not know the file. */
    edit(file: string, edits: Edit[]) {
      const e = files.get(file);
      if (!e) return false;
      touch(file, applyEdits(e.text, edits));
      deferVariableScanUntil = Date.now() + 180;
      return true;
    },
    /** Forgets every project file not in `keep`. */
    retain(keep: Iterable<string>) {
      const names = new Set(keep);
      for (const file of files.keys()) {
        if (names.has(file)) continue;
        files.delete(file);
        scanned.delete(file);
        if (!isSource(file)) dataVersion++;
        vars.dirty = true;
      }
      sources = [...files.keys()].filter(isSource);
    },
    text: (file: string) => files.get(file)?.text,
    has: (file: string) => files.has(file),
    files: () => [...files.keys()],
    /** The declaration of the project's known variables, as the type checker sees it. */
    varsDeclaration: () => { syncVars(); return vars.text; },

    complete(file: string, pos: number, explicit: boolean, trigger?: string): Completions | null {
      // Automatic suggestions can reuse the last variable declaration while the author
      // is typing. Diagnostics refresh it after idle; an explicit query always refreshes.
      if (explicit || !scanned.has(file) || Date.now() >= deferVariableScanUntil) syncVars();
      const program = service.getProgram();
      const source = program?.getSourceFile(file);
      const header = source && headerCompletionAt(source, pos, object => isHeaderObject(program!, object));
      if (header) {
        const present = new Set(header.object.properties.flatMap(property => {
          if (property === header.property || !property.name) return [];
          const field = headerProperty(property.name);
          return field ? [field.name.toLowerCase()] : [];
        }));
        return {
          entries: commonHeaders.filter(([name]) => !present.has(name.toLowerCase())).map(([name, documentation]) => ({
            name, documentation, kind: "header", sortText: "11",
            insertText: JSON.stringify(name) + (header.hasColon ? "" : ": "),
            replacementSpan: { start: header.start, length: header.end - header.start },
          })),
          replacement: { start: header.from, length: pos - header.from },
          isMemberCompletion: true, isNewIdentifierLocation: true,
        };
      }
      const options: ts.GetCompletionsAtPositionOptions = {
        includeCompletionsForModuleExports: true,
        includeCompletionsWithInsertText: true,
        includeAutomaticOptionalChainCompletions: true,
        allowIncompleteCompletions: true,
        includePackageJsonAutoImports: "off",
        quotePreference: "double",
        triggerKind: trigger && !explicit ? ts.CompletionTriggerKind.TriggerCharacter : ts.CompletionTriggerKind.Invoked,
        triggerCharacter: trigger as ts.CompletionsTriggerCharacter | undefined,
      };
      const info = service.getCompletionsAtPosition(file, pos, options);
      if (!info) return null;
      // Auto-imports only from the project's own files; the standard library has no module exports.
      const entries = info.entries.filter((e) => !e.source || e.source.startsWith(PROJECT) || !e.source.startsWith("/"));
      return {
        entries: entries.map((e) => ({
          name: e.name, kind: e.kind, kindModifiers: e.kindModifiers, sortText: e.sortText,
          insertText: e.insertText, replacementSpan: e.replacementSpan, source: e.source, data: e.data,
          hasAction: e.hasAction, isRecommended: e.isRecommended,
        })),
        isMemberCompletion: info.isMemberCompletion, isNewIdentifierLocation: info.isNewIdentifierLocation,
        replacement: info.optionalReplacementSpan,
      };
    },

    details(file: string, pos: number, name: string, source?: string, data?: unknown): Details | null {
      if (!scanned.has(file) || Date.now() >= deferVariableScanUntil) syncVars();
      const d = service.getCompletionEntryDetails(file, pos, name, {}, source, { includeCompletionsForModuleExports: true, quotePreference: "double" }, data as ts.CompletionEntryData | undefined);
      if (!d) return null;
      const edits: Edit[] = [];
      for (const action of d.codeActions ?? []) for (const change of action.changes) {
        if (change.fileName !== file) continue;
        for (const t of change.textChanges) edits.push({ from: t.span.start, to: t.span.start + t.span.length, insert: t.newText });
      }
      return { display: flatten(d.displayParts), documentation: flatten(d.documentation), tags: tagsOf(d.tags), edits };
    },

    csvFiles() {
      syncVars();
      return [...new Set([...scanned.values()].flatMap(s => [...s.csv]))];
    },
    ids(file: string) {
      const source = service.getProgram()?.getSourceFile(file);
      return source ? requestIds(source) : [];
    },
    definition(file: string, pos: number): Definition {
      syncVars();
      const node = token(file, pos);
      const variable = node && variableAt(node);
      if (variable !== undefined) return { targets: origins(variable, file, pos) };
      const defs = service.getDefinitionAtPosition(file, pos) ?? [];
      const targets = defs.filter(d => files.has(d.fileName)).map(d => ({ file: d.fileName, pos: d.textSpan.start, label: d.name }));
      return { targets, hover: !targets.length && defs.some(d => d.fileName.startsWith(TYPES + "/")) ? this.hover(file, pos) : undefined };
    },
    hover(file: string, pos: number): Hover | null {
      syncVars();
      const q = service.getQuickInfoAtPosition(file, pos);
      const node = token(file, pos);
      const variable = node && variableAt(node);
      if (node && variable !== undefined) {
        const found = origins(variable, file, pos);
        return { start: node.getStart(), length: node.getWidth(), display: q ? flatten(q.displayParts) : variable,
          targets:found, documentation: found.length ? found.map(t => t.label).join("\n") : "not set anywhere in this project", tags: [] };
      }
      const header = node && headerProperty(node);
      const hint = header && headerHint(header.name);
      if (node && header && hint && isHeaderObject(service.getProgram()!, header.object)) {
        return { start: node.getStart(), length: node.getWidth(), display: header.name, documentation: hint, tags: [] };
      }
      if (!q) return null;
      if (node && ts.isIdentifier(node) && (q.kind === ts.ScriptElementKind.constElement || q.kind === ts.ScriptElementKind.alias || ts.isShorthandPropertyAssignment(node.parent))) {
        const program = service.getProgram()!;
        const documentation = headersAt(program, node, () => usedHeaderObjects(program));
        if (documentation) return { start: q.textSpan.start, length: q.textSpan.length, display: node.getText(), documentation, tags: [] };
      }
      return { start: q.textSpan.start, length: q.textSpan.length, display: flatten(q.displayParts), documentation: flatten(q.documentation), tags: tagsOf(q.tags) };
    },

    /** Syntax and type errors of one file, positions in its text. */
    diagnostics(file: string): Problem[] {
      syncVars();
      if (!files.has(file)) return [];
      const out: Problem[] = [];
      const add = (list: readonly ts.Diagnostic[], syntax: boolean) => {
        for (const d of list) {
          if (d.file === undefined || d.start === undefined) continue;
          out.push({
            from: d.start, to: d.start + Math.max(d.length ?? 0, 0), syntax, code: d.code,
            severity: d.category === ts.DiagnosticCategory.Error ? "error" : d.category === ts.DiagnosticCategory.Warning ? "warning" : "info",
            message: ts.flattenDiagnosticMessageText(d.messageText, "\n"),
          });
        }
      };
      add(service.getSyntacticDiagnostics(file), true);
      // Type errors of a file with syntax errors are noise.
      if (!out.length) add(service.getSemanticDiagnostics(file), false);
      return out;
    },

    signature(file: string, pos: number, retrigger = false): Signature | null {
      if (!scanned.has(file) || Date.now() >= deferVariableScanUntil) syncVars();
      const help = service.getSignatureHelpItems(file, pos, { triggerReason: retrigger ? { kind: "retrigger" } : { kind: "invoked" } });
      if (!help) return null;
      return {
        start: help.applicableSpan.start, active: help.selectedItemIndex, activeParameter: help.argumentIndex,
        items: help.items.map((i) => ({
          prefix: flatten(i.prefixDisplayParts), separator: flatten(i.separatorDisplayParts), suffix: flatten(i.suffixDisplayParts),
          documentation: flatten(i.documentation), examples: tagsOf(i.tags).filter(t => t.name === "example").map(t => t.text),
          parameters: i.parameters.map((p) => ({ label: flatten(p.displayParts), documentation: flatten(p.documentation) })),
        })),
      };
    },
    dispose: () => service.dispose(),
  };
}

export type TsService = ReturnType<typeof createTsService>;
