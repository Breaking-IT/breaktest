// Changes Studio makes to a project's manifest (breaktest.yaml) when it adds or deletes a file:
// its `include` list names the files the project reads. The text to change is Studio's unsaved
// text for the manifest when it has some, else the file on disk, read again (a buffer without
// changes may be older than the file); the result is saved only in that second case.
import { ensureIncluded, removeInclude } from "./project-include.ts";

export type Buffer = { text: string; saved: string };

/** The manifest as Studio holds it: the editor's buffer when it is the file shown, the kept
 * buffer when another file is shown, and the file on disk. */
export type ManifestState = { editor?: Buffer; kept?: Buffer; read(): Promise<string> };

/** Stores the changed manifest: saved on disk when `save`, else kept as unsaved text. */
export type StoreManifest = (next: string, save: boolean) => Promise<void>;

/** The text an edit of the manifest starts from, and whether its result is saved. */
export async function manifestBase(state: ManifestState): Promise<{ text: string; save: boolean }> {
  const buffer = state.editor ?? state.kept;
  if (buffer && buffer.text !== buffer.saved) return { text: buffer.text, save: false };
  return { text: await state.read(), save: true };
}

const reason = (error: unknown) => error instanceof Error ? error.message : String(error);

/** Creates `file` (relative to the project) with `write` and makes the manifest include it. The
 * include edit is worked out first: when the manifest cannot take it, nothing is written.
 * Returns the new manifest text, or null when the list covered the file already. */
export async function createIncluded(state: ManifestState, file: string, write: () => Promise<void>, store: StoreManifest): Promise<string | null> {
  const base = await manifestBase(state);
  let next: string | null;
  try { next = ensureIncluded(base.text, file); }
  catch (error) { throw new Error(`${file} was not created: breaktest.yaml cannot include it. ${reason(error)}`); }
  await write();
  if (next !== null) await store(next, base.save);
  return next;
}

/** After `file` was deleted: an `include` entry that names just that file goes too (folders and
 * patterns stay). Returns what happened, for the status line. */
export async function uninclude(state: ManifestState, file: string, store: StoreManifest): Promise<"removed" | "none" | string> {
  const base = await manifestBase(state);
  let next: string | null;
  try { next = removeInclude(base.text, file); }
  catch (error) { return reason(error); }
  if (next === null) return "none";
  await store(next, base.save);
  return "removed";
}
