/** Studio's snapshot for the agent bridge (bridge.rs) carries the editor's text and every
 * unsaved file. It is published after each change (a log line, a selection), so a large text
 * goes once: after that, a snapshot names it by id, with the range that changed in it if any.
 * bridge.rs puts the whole texts back from the snapshot it holds. */

/** Texts smaller than this always go whole. */
export const WHOLE_BELOW = 64 * 1024;
/** bridge.rs's answer to an edit of a text it does not hold: send the texts whole. */
export const RESEND = "Studio bridge: send the texts whole";

/** The range of `before` (in UTF-16 units, as JavaScript counts) that `insert` replaces to
 * give `after`. */
export type TextEdit = { base: number; from: number; to: number; insert: string };

const CHUNK = 1 << 16;
const isHigh = (code: number) => code >= 0xd800 && code <= 0xdbff;
const isLow = (code: number) => code >= 0xdc00 && code <= 0xdfff;

/** What changed from `before` to `after`: the common start and end are kept. Compares in
 * chunks (2 ms for 64 MB, against 150 ms a character at a time), and never splits a
 * surrogate pair, so both ends fall between characters. */
export function changedRange(before: string, after: string) {
  const most = Math.min(before.length, after.length);
  let start = 0;
  while (start + CHUNK <= most && before.slice(start, start + CHUNK) === after.slice(start, start + CHUNK)) start += CHUNK;
  while (start < most && before.charCodeAt(start) === after.charCodeAt(start)) start++;
  if (start > 0 && isHigh(before.charCodeAt(start - 1))) start--;
  const left = most - start;
  let end = 0;
  while (end + CHUNK <= left && before.slice(before.length - end - CHUNK, before.length - end) === after.slice(after.length - end - CHUNK, after.length - end)) end += CHUNK;
  while (end < left && before.charCodeAt(before.length - 1 - end) === after.charCodeAt(after.length - 1 - end)) end++;
  if (end > 0 && isLow(before.charCodeAt(before.length - end))) end--;
  return { from: start, to: before.length - end, insert: after.slice(start, after.length - end) };
}

type Snapshot = { file?: string | null; text?: string; dirtyFiles?: Record<string, string> };

/** The texts the bridge was sent, by file, and the ids it knows them by. */
export class BridgeTexts {
  private sent = new Map<string, { text: string; id: number }>();
  private last = 0;
  /** After the bridge answered RESEND: the next snapshot sends every text whole. */
  clear() {
    this.sent.clear();
  }
  /** The snapshot to publish: each text carries its id in `textIds` (key "" is `text`,
   * others are `dirtyFiles` keys), and a large one the bridge was sent before goes as an
   * edit of that one in `textEdits` instead of whole. */
  encode<S extends Snapshot>(snapshot: S): S & { textIds: Record<string, number>; textEdits: Record<string, TextEdit> } {
    const textIds: Record<string, number> = {};
    const textEdits: Record<string, TextEdit> = {};
    const sent = new Map<string, { text: string; id: number }>();
    const send = (key: string, file: string, text: string) => {
      const before = this.sent.get(file);
      const id = before?.text === text ? before.id : ++this.last;
      sent.set(file, { text, id });
      textIds[key] = id;
      if (!before || text.length < WHOLE_BELOW) return true;
      textEdits[key] = { base: before.id, ...(id === before.id ? { from: 0, to: 0, insert: "" } : changedRange(before.text, text)) };
      return false;
    };
    const out: S & { textIds: Record<string, number>; textEdits: Record<string, TextEdit> } = { ...snapshot, textIds, textEdits };
    if (typeof snapshot.text === "string" && !send("", snapshot.file ?? "", snapshot.text)) delete out.text;
    if (snapshot.dirtyFiles) {
      const dirtyFiles: Record<string, string> = {};
      for (const [file, text] of Object.entries(snapshot.dirtyFiles)) if (send(file, file, text)) dirtyFiles[file] = text;
      out.dirtyFiles = dirtyFiles;
    }
    // Texts no longer in the snapshot are not kept: the bridge does not hold them either.
    this.sent = sent;
    return out;
  }
}
