// The explorer's edits of folders (folders.ts): each prepares one undoable change of the
// configuration and the project's modules, from their text. Nothing is written here.
import ts from "typescript";
import { createTsService, virtualName, PROJECT, applyEdits } from "./ts-service.ts";
import { collection, deleteEntity, planFlowDeletion, quoted, valid, withoutBlankLine, type Patch } from "./project-entities.ts";
import { parseSource, typescriptOutline } from "./typescript-plan.ts";
import { indentWidth } from "./editor-files.ts";
import { folderOf as directoryOf } from "./file-actions.ts";
import { flowFolder, folderKey, folderOf, tidyFolder, validFolder, withinFolder } from "./folders.ts";
import type { OutlineNode } from "./backend.ts";

type Sources = Record<string, string>;
type Item = { kind: string; label: string; file?: string };
const CONFIG = "breaktest.config.ts";

/** `folder` as it will be written; says what is wrong with it. */
export function folderName(folder: string): string {
  const name = tidyFolder(folder);
  if (!validFolder(name)) throw new Error("A folder needs a name with a letter or digit, and one between every /.");
  return name;
}

/** The patches from `before` to `after`: new files first, removed ones last. */
function patchesOf(before: Sources, after: Sources): Patch[] {
  const rank = (patch: Patch) => patch.before === null ? 0 : patch.after === null ? 2 : 1;
  return [...new Set([...Object.keys(before), ...Object.keys(after)])]
    .filter(file => before[file] !== after[file])
    .map(file => valid(file, before[file] ?? null, after[file] ?? null))
    .sort((a, b) => rank(a) - rank(b));
}
/** The project's text without a second entry for the configuration. */
function projectOf(sources: Sources): Sources {
  const { [CONFIG]: _, ...rest } = sources;
  return rest;
}

/** `config` with the folder of tests and profiles changed: `change` gives the new one, empty for
 *  none, or undefined to leave an entry as it is. */
function withFolders(config: string, change: (kind: "test" | "profile", name: string, folder: string) => string | undefined): string {
  const root = parseSource(config, CONFIG), nl = config.includes("\r\n") ? "\r\n" : "\n";
  const edits: { start: number; end: number; text: string; line?: boolean }[] = [];
  for (const [section, kind] of [["tests", "test"], ["profiles", "profile"]] as const) {
    let entries: ts.ObjectLiteralExpression;
    try { entries = collection(root, section); } catch { continue; }
    for (const entry of entries.properties) {
      if (!entry.name || !(ts.isIdentifier(entry.name) || ts.isStringLiteralLike(entry.name))) continue;
      const name = entry.name.text;
      const object = ts.isPropertyAssignment(entry) && ts.isObjectLiteralExpression(entry.initializer) ? entry.initializer : undefined;
      const own = object?.properties.find(p => p.name && (ts.isIdentifier(p.name) || ts.isStringLiteralLike(p.name)) && p.name.text === "folder");
      const literal = own && ts.isPropertyAssignment(own) && ts.isStringLiteralLike(own.initializer) ? own.initializer : undefined;
      const next = change(kind, name, literal?.text ?? "");
      if (next === undefined || next === (literal?.text ?? "") && (literal || !own)) continue;
      if (!object || own && !literal) throw new Error(`The folder of ${name} is computed. Change it in Code.`);
      if (literal && next) edits.push({ start: literal.getStart(root), end: literal.end, text: quoted(next, root) });
      else if (own) {
        const comma = config.slice(own.end).match(/^\s*,[ \t]*/)?.[0] ?? "";
        edits.push({ start: own.getStart(root), end: own.end + comma.length, text: "", line: true });
      } else {
        const text = "folder: " + quoted(next, root), start = object.getStart(root) + 1, first = object.properties[0];
        if (!first) edits.push({ start, end: object.end - 1, text: ` ${text} ` });
        else {
          const gap = config.slice(start, first.getStart(root));
          const line = config.slice(config.lastIndexOf("\n", entry.getStart(root)) + 1).match(/^[ \t]*/)![0];
          const unit = line.includes("\t") ? "\t" : " ".repeat(indentWidth(config));
          edits.push({ start, end: start, text: gap.includes("\n") ? nl + line + unit + text + "," : ` ${text},` });
        }
      }
    }
  }
  let out = config;
  for (const edit of edits.sort((a, b) => b.start - a.start)) {
    out = out.slice(0, edit.start) + edit.text + out.slice(edit.end);
    if (edit.line) out = withoutBlankLine(out, edit.start);
  }
  return out;
}

/** The directory for the flows of a folder: the one the project has for it, else named after it. */
export function flowDirectory(files: Iterable<string>, folder: string): string {
  const directories = new Map<string, string>();
  for (const file of files) {
    const parts = flowFolder(file).split("/");
    if (parts[0]) parts.forEach((_, i) => {
      const path = parts.slice(0, i + 1).join("/");
      if (!directories.has(folderKey(path))) directories.set(folderKey(path), path);
    });
  }
  const keys = folder ? folderKey(folder).split("/") : [];
  let out = "";
  keys.forEach((key, i) => { out = directories.get(keys.slice(0, i + 1).join("/")) ?? (out ? out + "/" + key : key); });
  return out ? "flows/" + out : "flows";
}

/** Moves modules and rewrites every relative import that names them or that they have. */
function withMovedFiles(sources: Sources, moves: Map<string, string>): Sources {
  const names = new Set(Object.keys(sources).map(file => file.toLowerCase()));
  const targets = new Set<string>();
  for (const [from, to] of moves) {
    if (targets.has(to.toLowerCase()) || names.has(to.toLowerCase()) && from.toLowerCase() !== to.toLowerCase())
      throw new Error(`${to} already exists. Rename one of the files first.`);
    targets.add(to.toLowerCase());
  }
  let work = sources;
  for (const [from, to] of moves) {
    const service = createTsService({ libs: {}, breaktest: "", native: "", playwright: "", expect: "" });
    try {
      for (const [file, text] of Object.entries(work)) service.setFile(virtualName(file || CONFIG), text);
      const next = { ...work };
      for (const edit of service.renameFile(virtualName(from), virtualName(to))) {
        const path = edit.fileName.slice(PROJECT.length + 1), file = path === CONFIG ? "" : path;
        next[file] = applyEdits(next[file], edit.textChanges.map(({ span, newText }) => ({ from: span.start, to: span.start + span.length, insert: newText })));
      }
      next[to] = next[from];
      delete next[from];
      work = next;
    } finally { service.dispose(); }
  }
  return work;
}

/** A new test or profile of `patches` (createEntity) goes into `folder`. */
export function createdIn(patches: Patch[], kind: "test" | "profile", name: string, folder: string): Patch[] {
  return patches.map(patch => patch.file === "" && patch.after !== null
    ? valid("", patch.before, withFolders(patch.after, (k, n) => k === kind && n === name ? folder : undefined)) : patch);
}

/** Puts tests, profiles and flows in `folder`, or with an empty one outside any folder. A flow
 *  moves with its module, so with the other flows written in it. */
export function moveToFolder(sources: Sources, items: readonly Item[], folder: string): Patch[] {
  const before = projectOf(sources), to = folder && folderName(folder);
  const named = new Set(items.filter(item => item.kind !== "flow").map(item => item.kind + ":" + item.label));
  const moves = new Map<string, string>();
  const directory = flowDirectory(Object.keys(before), to);
  for (const flow of items.filter(item => item.kind === "flow")) {
    if (!flow.file) throw new Error(`${flow.label} is written in ${CONFIG}. Move it to a file in flows/ to put it in a folder.`);
    // A module outside flows/ is in no folder already.
    if (folderKey(flowFolder(flow.file)) !== folderKey(to)) moves.set(flow.file, directory + "/" + flow.file.split("/").pop()!);
  }
  const moved = withMovedFiles(before, moves);
  return patchesOf(before, { ...moved, "": withFolders(moved[""], (kind, name) => named.has(kind + ":" + name) ? to : undefined) });
}

const modulesIn = (sources: Sources, key: string) => Object.keys(sources).filter(file => {
  const folder = flowFolder(file);
  return folder && withinFolder(folderKey(folder), key);
});

/** Renames a folder for its tests, profiles and flows, with the folders inside it. */
export function renameFolder(sources: Sources, from: string, name: string): Patch[] {
  const before = projectOf(sources), key = folderKey(from), to = folderName(name), depth = key.split("/").length;
  if (folderKey(to) !== key && withinFolder(folderKey(to), key)) throw new Error("A folder cannot be moved into itself.");
  const renamed = (folder: string) => [to, ...folder.split("/").slice(depth)].join("/");
  const moves = new Map<string, string>();
  if (folderKey(to) !== key) {
    const directory = flowDirectory(Object.keys(before), to);
    for (const file of modulesIn(before, key))
      moves.set(file, [directory, ...file.split("/").slice(1 + depth)].join("/"));
  }
  const moved = withMovedFiles(before, moves);
  return patchesOf(before, { ...moved, "": withFolders(moved[""], (_, __, folder) =>
    folder && validFolder(folder) && withinFolder(folderKey(folder), key) ? renamed(folder) : undefined) });
}

export type FolderDeletion = {
  patches: Patch[]; tests: string[]; profiles: string[]; flows: string[];
  /** The modules that go, flows and what else is in the folder. */
  files: string[];
  /** Tests outside the folder that lose a flow, and those that would have none left. */
  updatedTests: string[]; removedTests: string[];
};
/** Deletes a folder with everything in it. Refused while something outside it needs a profile or
 *  a module of it; a flow is taken out of the tests that run it. */
export function deleteFolder(sources: Sources, folder: string): FolderDeletion {
  const before = projectOf(sources), key = folderKey(folder);
  const inside = (node: OutlineNode) => { const own = folderOf(node); return !!own && withinFolder(folderKey(own), key); };
  const named = (config: string, kind: string) => typescriptOutline(config, CONFIG).outline.filter(node => node.kind === kind && inside(node));
  const tests = named(before[""], "test").map(node => node.label), profiles = named(before[""], "profile").map(node => node.label);
  const files = modulesIn(before, key);
  const outside = Object.fromEntries(Object.entries(before).filter(([file]) => !files.includes(file)));
  const config = (patches: Patch[]) => { const own = patches.find(patch => patch.file === ""); if (own) outside[""] = own.after!; };
  const first = (kind: string) => named(outside[""], kind)[0];
  for (let node = first("test"); node; node = first("test")) config(deleteEntity(outside, node));
  const flows: string[] = [], updated = new Set<string>(), removed = new Set<string>();
  for (const file of files) {
    for (const node of typescriptOutline(before[file], file).outline.filter(node => node.kind === "flow")) {
      // The other modules of the folder go too: only what is outside it can hold this flow.
      const plan = planFlowDeletion({ ...outside, [file]: before[file] }, { ...node, file });
      config(plan.patches);
      flows.push(node.label);
      plan.updatedTests.forEach(test => updated.add(test));
      plan.removedTests.forEach(test => removed.add(test));
    }
  }
  outside[""] = withoutImports(outside[""], files);
  for (const [file, text] of Object.entries(outside)) {
    const line = importLine(file, text, files);
    if (line) throw new Error(`${line.module} is used outside the folder, at ${file || CONFIG}:${line.line}. Move it out of the folder first.`);
  }
  for (let node = first("profile"); node; node = first("profile")) {
    try { config(deleteEntity(outside, node)); }
    catch (error) { throw new Error(`Profile ${node.label} is used outside the folder. ${error instanceof Error ? error.message : error}`); }
  }
  return { patches: patchesOf(before, outside), tests, profiles, flows, files, updatedTests: [...updated].filter(test => !removed.has(test)), removedTests: [...removed] };
}

/** The module a relative import of `file` names, when it is one of `files`. */
function imported(file: string, specifier: string, files: readonly string[]): string | undefined {
  if (!specifier.startsWith(".")) return;
  const parts = directoryOf(file).split("/").filter(Boolean);
  for (const part of specifier.split("/")) { if (part === "..") parts.pop(); else if (part && part !== ".") parts.push(part); }
  const base = parts.join("/");
  return [base, base + ".ts", base + ".js", base + "/index.ts"].find(path => files.includes(path));
}
/** `config` without the imports that only load one of `files`. */
function withoutImports(config: string, files: readonly string[]): string {
  const root = parseSource(config, CONFIG);
  let out = config;
  for (const node of root.statements.filter(ts.isImportDeclaration).reverse())
    if (!node.importClause && ts.isStringLiteral(node.moduleSpecifier) && imported("", node.moduleSpecifier.text, files))
      out = out.slice(0, node.getStart(root)) + out.slice(node.end).replace(/^[ \t]*\r?\n/, "");
  return out;
}
function importLine(file: string, text: string, files: readonly string[]): { module: string; line: number } | undefined {
  const root = parseSource(text, file || CONFIG);
  for (const node of root.statements) {
    if (!(ts.isImportDeclaration(node) || ts.isExportDeclaration(node)) || !node.moduleSpecifier || !ts.isStringLiteral(node.moduleSpecifier)) continue;
    const module = imported(file, node.moduleSpecifier.text, files);
    if (module) return { module, line: root.getLineAndCharacterOfPosition(node.getStart(root)).line + 1 };
  }
}
