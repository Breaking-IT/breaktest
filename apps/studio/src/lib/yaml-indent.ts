// Tab / Shift-Tab in the YAML editor: indent or outdent the lines of the cursor or selection by
// the file's own indent width, always with spaces (YAML does not allow tabs for indentation).
import {EditorSelection, type ChangeSpec, type EditorState} from '@codemirror/state';
import type {Command} from '@codemirror/view';
import {hiddenLinesAfter} from './yaml-rec-hide.ts';

/** The indent width a YAML text uses: the smallest step between nested lines (2 if none). */
export function indentWidth(text: string): number {
  let previous = 0, best = 0, seen = 0;
  for (const line of text.split('\n')) {
    if (!line.trim() || /^\s*#/.test(line)) continue;
    const indent = line.match(/^ */)![0].length;
    if (indent > previous && (!best || indent - previous < best)) best = indent - previous;
    previous = indent;
    if (++seen > 400) break;
  }
  return best >= 1 && best <= 8 ? best : 2;
}

/** The changes that shift every line touched by `ranges` by `width` spaces, in (`dir` 1) or out
 * (-1). A range ending at the very start of a line leaves that line alone, as editors do. */
export function shiftLines(text: string, ranges: readonly {from: number; to: number}[], width: number, dir: 1 | -1, attached: (lineEnd: number) => number[] = () => []): {from: number; to: number; insert: string}[] {
  const starts = new Set<number>();
  for (const range of ranges) {
    const lineStart = (pos: number) => text.lastIndexOf('\n', pos - 1) + 1;
    let end = range.to;
    if (range.to > range.from && lineStart(range.to) === range.to) end = range.to - 1;
    for (let at = lineStart(range.from); at <= end; ) {
      starts.add(at);
      const next = text.indexOf('\n', at);
      if (next < 0) break;
      at = next + 1;
    }
  }
  // Lines hidden in the editor (a recording id) go with the line they are shown on.
  for (const start of [...starts]) {
    const end = text.indexOf('\n', start);
    for (const hidden of attached(end < 0 ? text.length : end)) starts.add(hidden);
  }
  const multiLine = starts.size > 1;
  const changes: {from: number; to: number; insert: string}[] = [];
  for (const start of [...starts].sort((a, b) => a - b)) {
    const end = text.indexOf('\n', start), line = text.slice(start, end < 0 ? text.length : end);
    if (dir > 0) {
      if (multiLine && !line.trim()) continue;
      changes.push({from: start, to: start, insert: ' '.repeat(width)});
    } else {
      const spaces = line.match(/^ */)![0].length;
      // Outdent to the previous multiple of the width, as far as there are spaces.
      const remove = Math.min(spaces, spaces % width || width);
      if (remove) changes.push({from: start, to: start + remove, insert: ''});
    }
  }
  return changes;
}

function shift(dir: 1 | -1): Command {
  return (view) => {
    const state: EditorState = view.state;
    if (state.readOnly) return false;
    const text = state.doc.toString();
    const changes = shiftLines(text, state.selection.ranges, indentWidth(text), dir, (lineEnd) => hiddenLinesAfter(state, lineEnd));
    if (!changes.length) return true;
    const set = state.changes(changes as ChangeSpec[]);
    // A caret at the start of an indented line moves with the text.
    const selection = EditorSelection.create(state.selection.ranges.map((r) =>
      EditorSelection.range(set.mapPos(r.anchor, r.empty ? 1 : -1), set.mapPos(r.head, 1))), state.selection.mainIndex);
    view.dispatch({changes: set, selection, scrollIntoView: true, userEvent: dir > 0 ? 'input.indent' : 'delete.dedent'});
    return true;
  };
}
export const indentLines = shift(1);
export const outdentLines = shift(-1);
export const yamlIndentKeys = [{key: 'Tab', run: indentLines}, {key: 'Shift-Tab', run: outdentLines}];
