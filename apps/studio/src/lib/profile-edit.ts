// Edits of a profile's files in its form model: value files (`.json`, `.xml`) and CSV data files
// with their options. A `.csv` file without options is written as its path alone; a CSV file with
// another extension is `{ file }`, as the engine reads a plain path by its extension.
import { deleteIn, getIn, isObject, setIn, type Json } from "./form-value.ts";
import { placeKey } from "./key-order.ts";

export type Path = (string | number)[];
/** The CSV options a profile file can carry, as the schema names them. */
export const csvKeys = ["variables", "header", "delimiter", "quoted", "order", "seed", "sharing", "onEnd"] as const;
export type CsvKey = (typeof csvKeys)[number];

export const isValueFile = (file: string) => /\.(json|xml)$/i.test(file);
/** Whether a plain path is enough for the engine: `.csv`, `.json` or `.xml`. */
const plainPath = (file: string) => /\.(csv|json|xml)$/i.test(file);
/** Files of a project a profile can use: CSV, text, JSON and XML data, not the project's own
 *  files (code, recordings, settings). */
export function dataFiles(files: readonly string[]): string[] {
  return files.filter((f) => /\.(csv|tsv|txt|json|xml)$/i.test(f) && !/(^|\/)(node_modules|recorded|\.[^/]*)\//.test(f) && !/(^|\/)\./.test(f)
    && !/^(tsconfig|package|package-lock|jsconfig|correlation-rules)\.json$/i.test(f.split("/").pop() ?? ""));
}
/** A new data file in the project: a CSV file with a header row (or an empty JSON or XML value
 *  file) at the name typed, `data/` when no folder is given. */
export function newDataFile(typed: string, taken: readonly string[]): { name: string; body: string } {
  let name = typed.trim().replace(/^\.?\/+/, "");
  if (!name) throw new Error("Enter a file name, for example data/users.csv.");
  if (name.split("/").includes("..")) throw new Error("A data file is inside the project folder.");
  if (!name.includes("/")) name = `data/${name}`;
  if (!/\.[^/.]+$/.test(name)) name += ".csv";
  if (!/\.(csv|json|xml)$/i.test(name)) throw new Error("A data file is .csv (a row per iteration), or .json or .xml (values).");
  if (taken.includes(name)) throw new Error(`${name} already exists; add it from the list instead.`);
  return { name, body: /\.csv$/i.test(name) ? "username,password\n" : /\.json$/i.test(name) ? "{}\n" : "<values/>\n" };
}
export const fileOf = (entry: unknown): string => entry && typeof entry === "object" ? String((entry as { file?: unknown }).file ?? "") : entry == null ? "" : String(entry);

/** Adds a file to a profile's `files`, once. */
export function addProfileFile(data: Json, profile: Path, file: string): Json {
  const list = getIn(data, [...profile, "files"]);
  const entry = plainPath(file) ? file : { file };
  if (Array.isArray(list)) {
    if (list.some((item) => fileOf(item) === file)) return data;
    return setIn(data, [...profile, "files", list.length], entry);
  }
  return placeKey(data, profile, "files", [entry]);
}

/** Takes a file out of a profile; an emptied list goes too. */
export function removeProfileFile(data: Json, profile: Path, index: number): Json {
  const next = deleteIn(data, [...profile, "files", index]);
  const list = getIn(next, [...profile, "files"]);
  return Array.isArray(list) && !list.length ? deleteIn(next, [...profile, "files"]) : next;
}

/** Sets or clears one CSV option of a profile file. The entry becomes `{file, ...}` when it has
 * options and its path alone again when the last one goes. `variables` is typed as a
 * comma-separated list. */
export function setCsvOption(data: Json, profile: Path, index: number, key: CsvKey, value: unknown): Json {
  const path = [...profile, "files", index];
  const current = getIn(data, path);
  if (current === undefined) throw new Error("The file changed. Select the profile again.");
  let next = isObject(current) ? data : setIn(data, path, { file: fileOf(current) });
  if (value === undefined || value === null || value === "") next = deleteIn(next, [...path, key]);
  else if (key === "variables") {
    const names = String(value).split(",").map((n) => n.trim()).filter(Boolean);
    next = names.length ? setIn(next, [...path, key], names) : deleteIn(next, [...path, key]);
  } else if (key === "seed") {
    if (!/^\d+$/.test(String(value).trim())) throw new Error("The seed is a whole number.");
    next = setIn(next, [...path, key], Number(value));
  } else next = setIn(next, [...path, key], value);
  const entry = getIn(next, path);
  if (isObject(entry) && Object.keys(entry).length === 1 && Object.keys(entry)[0] === "file" && plainPath(fileOf(entry))) next = setIn(next, path, fileOf(entry));
  return next;
}

/** Renames the path of a profile file, keeping its options. */
export function setFilePath(data: Json, profile: Path, index: number, file: string): Json {
  const path = [...profile, "files", index];
  return isObject(getIn(data, path)) ? setIn(data, [...path, "file"], file) : setIn(data, path, file);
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
