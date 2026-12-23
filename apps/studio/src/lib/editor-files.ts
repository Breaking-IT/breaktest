// The editor keeps one editor state per file of a project, each with its own undo
// history: undo in a file never brings back text of the file that was in the editor before
// it (the switch itself is no edit), and an edit made in another file is undone in that file.
import type { ChangeSpec, EditorState } from "@codemirror/state";
import { textChange, withLf } from "./text-change.ts";

export type FileSwitch = {
  /** The state to show: the one kept for the file, or a new one. */
  state: EditorState;
  /** What changed in the file while it was not in the editor (on disk, by an edit made
   * elsewhere), to apply to the kept state as an edit of its own; null when nothing did. */
  change: ChangeSpec | null;
};

/** Keeps `current` as the state of `from` and gives the state for `to`, whose text is now
 * `text`. `create` makes the state of a file that has none yet. */
export function switchFile(states: Map<string, EditorState>, from: string, current: EditorState, to: string, text: string, create: (doc: string) => EditorState): FileSwitch {
  states.set(from, current);
  const kept = states.get(to);
  if (!kept) return { state: create(text), change: null };
  const doc = kept.doc.toString();
  text = withLf(text);
  return { state: kept, change: doc === text ? null : textChange(doc, text) };
}

/** The indentation step a text uses (spaces), read from how its lines indent; 4 when it does not show. */
export function indentWidth(text: string): number {
  let previous = 0, best = 0, seen = 0;
  for (const line of text.split("\n")) {
    if (!line.trim() || /^\s*(\/\/|\*|\/\*)/.test(line)) continue;
    const indent = line.match(/^ */)![0].length;
    if (indent > previous && (!best || indent - previous < best)) best = indent - previous;
    previous = indent;
    if (++seen > 400) break;
  }
  return best >= 1 && best <= 8 ? best : 4;
}
