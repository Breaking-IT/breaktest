// In a TypeScript project the chat agent edits the project's files on disk itself. Studio has
// no file watcher: it saves before a chat turn and, while the turn runs and when it ends, reads
// the files it holds in the editor again. A buffer without changes of its own takes the new
// text; a buffer with unsaved changes is never replaced without asking.

import { diffLines } from "./recorded.ts";
import { sameText, withLf } from "./text-change.ts";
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
    if (sameText(buffer.text, buffer.saved)) out.reload[file] = disk;
    else if (sameText(buffer.text, disk)) out.settled[file] = disk;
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

/** `text` with the line endings most lines of the file on disk have: the editor gives LF whatever the file has. */
export function withEndingsOf(text: string, disk: string): string {
  const crlf = disk.split("\r\n").length - 1, lf = disk.split("\n").length - 1 - crlf;
  return crlf > lf ? withLf(text).replaceAll("\n", "\r\n") : withLf(text);
}

type Edit = { from: number; to: number; lines: string[] };

function edits(base: string[], next: string): Edit[] {
  const result: Edit[] = [];
  let pos = 0, current: Edit | undefined;
  for (const { op, text } of diffLines(base, next.split("\n"))) {
    if (op === "same") { current = undefined; pos++; continue; }
    if (!current) {
      current = { from: pos, to: pos, lines: [] };
      result.push(current);
    }
    if (op === "removed") current.to = ++pos;
    else current.lines.push(text);
  }
  return result;
}

/** A proposal for review only, with LF line endings. Never guess how to order competing insertions or overlapping edits. */
export function combine(buffer: Buffer, disk: string): string | null {
  const base = withLf(buffer.saved).split("\n");
  const changes = [...edits(base, withLf(buffer.text)), ...edits(base, withLf(disk))].sort((a,b) => a.from - b.from);
  const output: string[] = [];
  let pos = 0, previous: Edit | undefined;
  for (const change of changes) {
    if (previous && change.from === previous.from && change.to === previous.to &&
        change.lines.length === previous.lines.length && change.lines.every((line, i) => line === previous!.lines[i])) continue;
    if (change.from < pos || change.from === previous?.from) return null;
    while (pos < change.from) output.push(base[pos++]);
    for (const line of change.lines) output.push(line);
    pos = change.to;
    previous = change;
  }
  return output.concat(base.slice(pos)).join("\n");
}

export type SaveConflict = Buffer & { name: string; disk: string };
export type SaveDecision = "disk" | "editor" | { combined: string } | null;

/** Use the buffer's own baseline, even if a background read has updated the backend cache.
 * Never adopt an unreviewed disk revision as the basis for overwriting a file. */
export async function saveChecked(file: string, name: string, buffer: Buffer, io: {
  save: (file: string, text: string, expected: string) => Promise<void>;
  read: (file: string) => Promise<string>;
  resolve: (conflict: SaveConflict) => Promise<SaveDecision>;
}): Promise<string | null> {
  const { saved } = buffer;
  // Not edited: a file with mixed line endings keeps them.
  if (sameText(buffer.text, saved)) return io.read(file);
  const text = withEndingsOf(buffer.text, saved);
  try {
    await io.save(file, text, saved);
    return text;
  } catch (error) {
    if (!isStaleSave(error)) throw error;
  }
  const disk = await io.read(file);
  if (sameText(disk, text)) return disk;
  const choice = await io.resolve({ name, text, saved, disk });
  if (choice === null) return null;
  const result = choice === "disk" ? disk : withEndingsOf(choice === "editor" ? text : choice.combined, disk);
  if (result !== disk) await io.save(file, result, disk);
  else if (await io.read(file) !== disk) throw new Error(name + " changed again on disk. Review it again before saving.");
  return result;
}

/** The buffer after `result` was saved for the text it had `before`; `now` is what it holds.
 * Text typed while the file was written stays, as an unsaved edit of what was written. Null when
 * the buffer can no longer follow the save: another text was adopted, or it was loaded again. */
export function afterSave(before: Buffer, now: Buffer, result: string): Buffer | null {
  if (now.saved !== before.saved && now.saved !== result) return null;
  if (now.text === before.text) return { text: result, saved: result };
  return sameText(result, before.text) ? { text: now.text, saved: result } : null;
}

/** When to read the files again during a chat turn: whenever a tool call of the turn finished
 * (an edit, a command, a validation) and when the turn ends. */
export function syncPoint(turn: { id: string; activity: { status: string }[] } | undefined, running: boolean): string {
  return `${turn?.id ?? ""}:${turn?.activity.filter((a) => a.status !== "running").length ?? 0}:${running}`;
}
