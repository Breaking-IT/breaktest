import { indentLess, indentMore, insertNewlineAndIndent, insertNewlineKeepIndent } from "@codemirror/commands";
import { indentUnit } from "@codemirror/language";
import type { KeyBinding } from "@codemirror/view";

export const tabIndent: KeyBinding = {
  key: "Tab",
  run(view) {
    if (view.state.selection.ranges.some((r) => !r.empty)) return indentMore(view);
    view.dispatch(view.state.replaceSelection(view.state.facet(indentUnit)), { userEvent: "input" });
    return true;
  },
  shift: indentLess,
};

const newline: NonNullable<KeyBinding["run"]> = view => {
  const { doc, selection } = view.state;
  const opensBlock = selection.ranges.some(({ from }) => {
    const line = doc.lineAt(from);
    return /[([{]\s*$/.test(doc.sliceString(line.from, from));
  });
  return opensBlock ? insertNewlineAndIndent(view) : insertNewlineKeepIndent(view);
};

export const newlineIndent: KeyBinding = { key: "Enter", run: newline, shift: newline };
