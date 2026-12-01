// Opening a packed project (`.btz`): File › Open, a drop on the window and the command line
// unpack it into a project folder and open that; Import › Packed project adds it to the open
// project. The shell does the work (pack_open.rs); these are the decisions around it.
import type { PackUnpacked } from "./backend.ts";

/** Whether a path names a packed project. */
export const isPack = (path: string) => /\.btz$/i.test(path);

/** The archive a drop opens: one `.btz` dropped anywhere but on a folder of the explorer, where
 *  a dropped file is copied into the project as it is. */
export function droppedPack(paths: string[], onExplorerFolder: boolean): string | null {
  return !onExplorerFolder && paths.length === 1 && isPack(paths[0]) ? paths[0] : null;
}

/** What to tell after unpacking: the data files the pack left out, copied or still to copy. */
export function unpackNotes(unpacked: PackUnpacked): string[] {
  const join = (files: string[]) => files.join(", ");
  const notes: string[] = [];
  if (unpacked.copied?.length) notes.push(`The pack was exported without ${join(unpacked.copied)}; ${unpacked.copied.length === 1 ? "it was" : "they were"} found beside the pack and copied into the project.`);
  if (unpacked.missing?.length) notes.push(`The pack was exported without its data files. Copy ${join(unpacked.missing)} into ${unpacked.folder}, at ${unpacked.missing.length === 1 ? "that path" : "those paths"}, before the tests run.`);
  return notes;
}
