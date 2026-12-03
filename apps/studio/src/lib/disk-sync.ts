// In a TypeScript project the chat agent edits the project's files on disk itself. Studio has
// no file watcher: it saves before a chat turn and, while the turn runs and when it ends, reads
// the files it holds in the editor again. A buffer without changes of its own takes the new
// text; a buffer with unsaved changes is never replaced without asking.

import type { ConfirmRequest } from "./confirm.ts";

/** A file's text in the editor and the text it had on disk when last read or saved. */
export type Buffer = { text: string; saved: string };

export type DiskChanges = {
  /** Files with no unsaved changes that changed on disk: their new text. */
  reload: Record<string, string>;
  /** Files whose unsaved text is now what is on disk: nothing to ask, they are saved. */
  settled: Record<string, string>;
  /** Files with unsaved changes that also changed on disk: their text on disk. */
  conflicts: Record<string, string>;
};

/** What changed on disk under `buffers` (by file), read with `read`. A file that cannot be read
 * (deleted, moved) keeps its buffer: the next check says what is missing. */
export async function diskChanges(buffers: Record<string, Buffer>, read: (file: string) => Promise<string>): Promise<DiskChanges> {
  const out: DiskChanges = { reload: {}, settled: {}, conflicts: {} };
  await Promise.all(Object.entries(buffers).map(async ([file, buffer]) => {
    let disk: string;
    try { disk = await read(file); } catch { return; }
    if (disk === buffer.saved) return;
    if (buffer.text === buffer.saved) out.reload[file] = disk;
    else if (buffer.text === disk) out.settled[file] = disk;
    else out.conflicts[file] = disk;
  }));
  return out;
}

/** The conflicts not asked about before with the same text on disk; `asked` remembers them. */
export function newConflicts(conflicts: Record<string, string>, asked: Map<string, string>): string[] {
  return Object.keys(conflicts).filter((file) => asked.get(file) !== conflicts[file]).sort();
}

export const conflictQuestion = (name: string): ConfirmRequest => ({
  title: `Load the version of ${name} on disk?`,
  message: `${name} was changed on disk (by the chat agent) while you have unsaved edits in it. Loading replaces your edits in the editor; Undo there brings them back.\n\nKeeping your edits leaves the file on disk as it is; saving will then ask before replacing it.`,
  confirm: "Load from disk",
  cancel: "Keep my edits",
});

/** Whether a save was refused because the file changed on disk since the editor read it. */
export const isStaleSave = (error: unknown) => /changed on disk/i.test(String(error));

export const staleSaveQuestion = (name: string): ConfirmRequest => ({
  title: `Replace ${name} on disk with your text?`,
  message: `${name} changed on disk since Studio read it (the chat agent may have edited it). Cancel keeps both: the file on disk as it is and your text unsaved in the editor.`,
  confirm: "Replace file on disk",
  danger: true,
});

/** Saves `text` as `file`. A save refused because the file changed on disk asks first; on yes
 * the text on disk is read (so the save is over that text) and the save made again. Returns
 * whether the file was saved; other errors are thrown. */
export async function saveChecked(file: string, name: string, text: string, io: { save: (file: string, text: string) => Promise<void>; read: (file: string) => Promise<string>; confirm: (question: ConfirmRequest) => Promise<boolean> }): Promise<boolean> {
  try {
    await io.save(file, text);
    return true;
  } catch (error) {
    if (!isStaleSave(error)) throw error;
    if (!(await io.confirm(staleSaveQuestion(name)))) return false;
    await io.read(file);
    await io.save(file, text);
    return true;
  }
}

/** When to read the files again during a chat turn: whenever a tool call of the turn finished
 * (an edit, a command, a validation) and when the turn ends. */
export function syncPoint(turn: { id: string; activity: { status: string }[] } | undefined, running: boolean): string {
  return `${turn?.id ?? ""}:${turn?.activity.filter((a) => a.status !== "running").length ?? 0}:${running}`;
}
