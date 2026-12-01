// The explorer's file actions that name an entry (new file, rename): the rules for names and
// paths, as the desktop app's project_files.rs applies them, and the browser preview's stand-in
// of those commands on its in-memory files.

/** Why `name` cannot name a file or folder: it must be one plain path component. */
export function nameError(name: string): string | null {
  const trimmed = name.trim();
  if (!trimmed) return "Enter a name";
  if (trimmed === "." || trimmed === ".." || /[\\/\0]/.test(trimmed)) return `\`${trimmed}\` is not a file name: use a name without \`/\`, \`\\\` or \`..\``;
  return null;
}

/** Why `relative` (with `/`, as the explorer names entries) is not a path below the project
 * folder; empty names the project folder itself. */
export function relativeError(relative: string): string | null {
  if (relative === "") return null;
  const outside = `\`${relative}\` is not a path inside the project folder`;
  if (/^([\\/]|[A-Za-z]:)/.test(relative)) return outside;
  return relative.split(/[\\/]/).every(part => part !== "" && part !== "." && part !== ".." && !part.includes("\0")) ? null : outside;
}

/** The folder of a file named relative to the project, empty for one at its top. */
export const folderOf = (file: string) => file.includes("/") ? file.slice(0, file.lastIndexOf("/")) : "";
export const joinPath = (folder: string, name: string) => folder ? `${folder}/${name}` : name;

/** Where `file` is after `from` (a file or a folder) became `to`; null when the rename does not concern it. */
export function renamedPath(file: string, from: string, to: string): string | null {
  if (file === from) return to;
  return file.startsWith(from + "/") ? to + file.slice(from.length) : null;
}

/** Whether `target` names a file of `files`, or a folder holding one. */
export function taken(files: Iterable<string>, target: string): boolean {
  for (const file of files) if (file === target || file.startsWith(target + "/")) return true;
  return false;
}

/** The preview's stand-in of the desktop's `create_project_file`: `files` by absolute path
 * (`root/relative`); answers the new file's path relative to `root`. */
export function createIn(files: Map<string, string>, root: string, folder: string, name: string): string {
  const problem = nameError(name) ?? relativeError(folder);
  if (problem) throw new Error(problem);
  const relative = joinPath(folder, name.trim());
  if (taken(files.keys(), `${root}/${relative}`)) throw new Error(`${relative} already exists`);
  files.set(`${root}/${relative}`, "");
  return relative;
}

/** The preview's stand-in of the desktop's `rename_project_entry`; answers the new path relative to `root`. */
export function renameIn(files: Map<string, string>, root: string, from: string, name: string, manifest: string): string {
  const problem = nameError(name) ?? relativeError(from) ?? (from === "" ? "Choose a file or folder of the project" : null);
  if (problem) throw new Error(problem);
  const source = `${root}/${from}`;
  if (renamedPath(manifest, source, source) !== null) throw new Error("The project's configuration file keeps its name");
  if (!taken(files.keys(), source)) throw new Error(`${from} does not exist`);
  const relative = joinPath(folderOf(from), name.trim());
  if (relative === from) return relative;
  const target = `${root}/${relative}`;
  if (taken(files.keys(), target)) throw new Error(`${relative} already exists`);
  for (const [file, text] of [...files]) {
    const moved = renamedPath(file, source, target);
    if (moved) { files.delete(file); files.set(moved, text); }
  }
  return relative;
}
