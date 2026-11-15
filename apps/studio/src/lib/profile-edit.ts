// Edits of a profile's files: value files (`.yaml`, `.json`, `.xml`) and CSV data files with
// the options of the `csv` step. A file without options is written as its path alone.
import { isMap, isSeq, parseDocument, type Document } from "yaml";
import { placeKey } from "./key-order.ts";

export type Path = (string | number)[];
/** The CSV options a profile file can carry, as the schema names them. */
export const csvKeys = ["variables", "header", "delimiter", "quoted", "order", "seed", "sharing", "onEnd"] as const;
export type CsvKey = (typeof csvKeys)[number];

export const isValueFile = (file: string) => /\.(ya?ml|json|xml)$/i.test(file);
export const fileOf = (entry: unknown): string => entry && typeof entry === "object" ? String((entry as { file?: unknown }).file ?? "") : entry == null ? "" : String(entry);

function load(text: string): Document {
  const doc = parseDocument(text);
  if (doc.errors.length) throw new Error("Fix the YAML syntax before editing the profile.");
  return doc;
}
const out = (doc: Document) => doc.toString({ lineWidth: 0, flowCollectionPadding: false });

/** Adds a file to a profile's `files`, once. */
export function addProfileFile(text: string, profile: Path, file: string): string {
  const doc = load(text);
  const list = doc.getIn([...profile, "files"], true);
  if (isSeq(list)) {
    if (list.items.some((item) => fileOf((item as any)?.toJSON?.() ?? (item as any)?.value ?? item) === file)) return text;
    list.add(doc.createNode(file));
  } else placeKey(doc, profile, "files", doc.createNode([file]));
  return out(doc);
}

/** Takes a file out of a profile; an emptied list goes too. */
export function removeProfileFile(text: string, profile: Path, index: number): string {
  const doc = load(text);
  doc.deleteIn([...profile, "files", index]);
  const list = doc.getIn([...profile, "files"], true);
  if (isSeq(list) && !list.items.length) doc.deleteIn([...profile, "files"]);
  return out(doc);
}

/** Sets or clears one CSV option of a profile file. The entry becomes `{file, ...}` when it has
 * options and its path alone again when the last one goes. `variables` is typed as a
 * comma-separated list. */
export function setCsvOption(text: string, profile: Path, index: number, key: CsvKey, value: unknown): string {
  const doc = load(text);
  const path = [...profile, "files", index];
  const current = doc.getIn(path, true);
  if (current === undefined) throw new Error("The file changed. Select the profile again.");
  if (!isMap(current)) doc.setIn(path, doc.createNode({ file: fileOf((current as any)?.value ?? current) }));
  if (value === undefined || value === null || value === "") doc.deleteIn([...path, key]);
  else if (key === "variables") {
    const names = String(value).split(",").map((n) => n.trim()).filter(Boolean);
    if (names.length) doc.setIn([...path, key], doc.createNode(names, { flow: true }));
    else doc.deleteIn([...path, key]);
  } else if (key === "seed") {
    if (!/^\d+$/.test(String(value).trim())) throw new Error("The seed is a whole number.");
    doc.setIn([...path, key], Number(value));
  } else doc.setIn([...path, key], value);
  const entry = doc.getIn(path, true);
  if (isMap(entry) && entry.items.length === 1 && String(entry.items[0].key) === "file") doc.setIn(path, fileOf(entry.toJSON()));
  return out(doc);
}

/** Renames the path of a profile file, keeping its options. */
export function setFilePath(text: string, profile: Path, index: number, file: string): string {
  const doc = load(text);
  const path = [...profile, "files", index];
  if (isMap(doc.getIn(path, true))) doc.setIn([...path, "file"], file);
  else doc.setIn(path, file);
  return out(doc);
}

/** A free name for a file in a folder: `data/users.csv`, then `data/users-2.csv`. */
export function freeName(taken: string[], folder: string, name: string): string {
  const dot = name.lastIndexOf(".");
  const stem = dot > 0 ? name.slice(0, dot) : name, ext = dot > 0 ? name.slice(dot) : "";
  let candidate = `${folder}/${name}`;
  for (let n = 2; taken.includes(candidate); n++) candidate = `${folder}/${stem}-${n}${ext}`;
  return candidate;
}

/** The first rows of a CSV file as cells, for a preview; quotes are honoured on one line. */
export function previewRows(text: string, delimiter = ",", limit = 10): string[][] {
  const separator = delimiter === "\\t" ? "\t" : delimiter || ",";
  return text.split(/\r?\n/).filter((line) => line.length).slice(0, limit).map((line) => {
    const cells: string[] = [];
    let cell = "", quoted = false;
    for (let i = 0; i < line.length; i++) {
      const c = line[i];
      if (c === '"' && quoted && line[i + 1] === '"') { cell += '"'; i++; }
      else if (c === '"') quoted = !quoted;
      else if (!quoted && line.startsWith(separator, i)) { cells.push(cell); cell = ""; i += separator.length - 1; }
      else cell += c;
    }
    cells.push(cell);
    return cells;
  });
}
