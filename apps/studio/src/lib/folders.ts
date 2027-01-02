// Folders organize the tests, profiles and flows of a project; they never change how a test
// runs. A test or profile names its folder in the configuration (`folder: "Checkout benchmark"`,
// `/` nests); a flow is in the folder its module is in below `flows/`. Names that differ only in
// case, spaces or punctuation are one folder, so `flows/checkout-benchmark/` holds the flows of
// "Checkout benchmark". The engine applies the same rules (crates/bt-plan/src/folder.rs).
import type { OutlineNode } from "./backend.ts";
import type { DropdownOption } from "./dropdown.ts";

export type FolderSection = "tests" | "profiles" | "flows";
export const FOLDER_SECTIONS: readonly string[] = ["tests", "profiles", "flows"];
/** The kind of a folder's row in the explorer. */
export const FOLDER_ROW = "projectFolder";
/** A folder without items is kept by Studio until something is in it. */
export type EmptyFolder = { section: FolderSection; folder: string };

/** What a folder is compared by: each part in lower case, its words joined by `-`. */
export const folderKey = (folder: string) => folder.normalize("NFC").split("/")
  .map(part => (part.match(/[\p{L}\p{N}]+/gu) ?? []).join("-").toLowerCase()).join("/");
/** Every part of a folder's name needs a letter or digit. */
export const validFolder = (folder: string) => folderKey(folder).split("/").every(Boolean);
/** The name as it is written in the configuration: no spaces around its parts. */
export const tidyFolder = (folder: string) => folder.split("/").map(part => part.trim()).join("/");
/** Whether the folder with key `key` is the one with key `outer`, or inside it. */
export const withinFolder = (key: string, outer: string) => key === outer || key.startsWith(outer + "/");

/** The folder of a file by its place below `flows/`; empty for one directly in it or elsewhere. */
export function flowFolder(file: string | undefined): string {
  const folder = /^flows\/(.+)\/[^/]+$/.exec(file ?? "")?.[1] ?? "";
  return folder && validFolder(folder) ? folder : "";
}
/** The folder of a test, profile or flow as written; empty for none. */
export function folderOf(node: OutlineNode): string {
  if (node.kind === "flow") return flowFolder(node.file);
  return node.folder && validFolder(node.folder) ? node.folder : "";
}
/** Whether a row can be put in a folder: a test, profile or flow itself. */
export const foldable = (node: OutlineNode) => ["test", "profile", "flow"].includes(node.kind) && !node.path.includes("@caller");

/** The name to show for each folder and the folders around it, by key. What the configuration
 *  says goes before the name of a directory. */
function folderNames(outline: readonly OutlineNode[], empty: readonly EmptyFolder[]): Map<string, string> {
  const names = new Map<string, string>();
  const add = (folder: string) => {
    const parts = folder.split("/"), keys = folderKey(folder).split("/");
    parts.forEach((part, i) => {
      const key = keys.slice(0, i + 1).join("/");
      if (!names.has(key)) names.set(key, part.trim());
    });
  };
  const items = outline.filter(foldable);
  for (const node of items) if (node.kind !== "flow" && folderOf(node)) add(folderOf(node));
  for (const { folder } of empty) add(folder);
  for (const node of items) if (node.kind === "flow" && folderOf(node)) add(folderOf(node));
  return names;
}
const byName = (a: string, b: string) => a.localeCompare(b, undefined, { numeric: true, sensitivity: "base" });
const fullName = (names: Map<string, string>, key: string) => key.split("/").map((_, i, parts) => names.get(parts.slice(0, i + 1).join("/"))!).join("/");

/** Every folder of the project, in order of name. */
export function projectFolders(outline: readonly OutlineNode[], empty: readonly EmptyFolder[] = []): { key: string; name: string }[] {
  const names = folderNames(outline, empty);
  return [...names.keys()].map(key => ({ key, name: fullName(names, key) })).sort((a, b) => byName(a.name, b.name));
}

/** The items of a section arranged in their folders: the folders first, by name, then the items
 *  outside one in the order of the project. */
export function folderTree(items: OutlineNode[], section: FolderSection, outline: readonly OutlineNode[], empty: readonly EmptyFolder[] = []): OutlineNode[] {
  const own = empty.filter(entry => entry.section === section);
  if (!own.length && !items.some(folderOf)) return items;
  const names = folderNames(outline, empty);
  const top: OutlineNode[] = [], rows = new Map<string, OutlineNode>();
  const row = (key: string): OutlineNode => {
    let found = rows.get(key);
    if (!found) {
      found = { kind: FOLDER_ROW, label: names.get(key)!, detail: fullName(names, key), path: ["@folder", section, key], section, line: 0, children: [] };
      rows.set(key, found);
      const at = key.lastIndexOf("/");
      (at < 0 ? top : row(key.slice(0, at)).children).push(found);
    }
    return found;
  };
  for (const { folder } of own) row(folderKey(folder));
  const loose: OutlineNode[] = [];
  for (const item of items) {
    const folder = folderOf(item);
    (folder ? row(folderKey(folder)).children : loose).push(item);
  }
  const arrange = (nodes: OutlineNode[]) => {
    const folders = nodes.filter(node => node.kind === FOLDER_ROW).sort((a, b) => byName(a.label, b.label));
    for (const folder of folders) folder.children = arrange(folder.children);
    return [...folders, ...nodes.filter(node => node.kind !== FOLDER_ROW)];
  };
  return [...arrange(top), ...loose];
}

/** The items in a folder's row, those of the folders inside it too. */
export const itemsIn = (row: OutlineNode): OutlineNode[] => row.children.flatMap(node => node.kind === FOLDER_ROW ? itemsIn(node) : [node]);

/** The tests to choose from, under a heading per folder; those outside one first. */
export function testOptions(outline: readonly OutlineNode[], tests: readonly string[]): DropdownOption[] {
  const folders = testFolders(outline), names = folderNames(outline, []);
  const options = tests.map(test => ({ value: test, label: test, group: folders[test] ? fullName(names, folderKey(folders[test])).replaceAll("/", " / ") : undefined }));
  return options.sort((a, b) => byName(a.group ?? "", b.group ?? ""));
}
/** The folder of each test that is in one, and an empty text for the others. */
export const testFolders = (outline: readonly OutlineNode[]): Record<string, string> =>
  Object.fromEntries(outline.filter(node => node.kind === "test").map(node => [node.label, folderOf(node)]));

// --- Saved runs. A run is in the folder its test is in now. When the project no longer has the
// test, it stays in the folder the test was in when it ran.
type Run = { test: string; folder?: string };
export const NO_FOLDER = "-";
export const runFolder = (run: Run, folders: Record<string, string>): string =>
  Object.hasOwn(folders, run.test) ? folders[run.test] : run.folder && validFolder(run.folder) ? run.folder : "";
/** Whether a run is in the folder chosen: a key, `NO_FOLDER`, or empty for every run. */
export function inRunFolder(run: Run, chosen: string, folders: Record<string, string>): boolean {
  if (!chosen) return true;
  const folder = runFolder(run, folders);
  return chosen === NO_FOLDER ? !folder : !!folder && withinFolder(folderKey(folder), chosen);
}
/** The choices of the folder filter with how many runs each has; none when no run or test is in a folder. */
export function runFolderOptions(runs: readonly Run[], folders: Record<string, string>): DropdownOption[] {
  const names = new Map<string, string>();
  for (const folder of [...Object.values(folders), ...runs.map(run => runFolder(run, folders))]) {
    const parts = folder ? folder.split("/") : [];
    parts.forEach((_, i) => {
      const name = parts.slice(0, i + 1).join("/"), key = folderKey(name);
      if (!names.has(key)) names.set(key, name);
    });
  }
  if (!names.size) return [];
  const count = (chosen: string) => runs.filter(run => inRunFolder(run, chosen, folders)).length;
  const loose = count(NO_FOLDER);
  return [
    { value: "", label: `All folders (${runs.length})` },
    ...[...names].sort((a, b) => byName(a[1], b[1])).map(([key, name]) => ({ value: key, label: `${name.replaceAll("/", " / ")} (${count(key)})` })),
    ...(loose ? [{ value: NO_FOLDER, label: `Not in a folder (${loose})` }] : []),
  ];
}
