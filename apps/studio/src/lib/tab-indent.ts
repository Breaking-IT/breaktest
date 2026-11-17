import { indentLess, indentMore } from "@codemirror/commands";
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
