import { Decoration, MatchDecorator, ViewPlugin, type ViewUpdate } from "@codemirror/view";
import { syntaxTree } from "@codemirror/language";

// No title attribute: the hover tooltip (yaml-navigate.ts) explains the variable.
const variable = Decoration.mark({ class: "cm-bt-variable" });

// Match inside YAML strings too: YAML itself treats interpolation as plain string text.
// Restrict work to visible text so large imported recordings remain responsive.
const matcher = new MatchDecorator({
  regexp: /\$\{[^{}\r\n]+\}/g,
  decoration: (match, view, from) => {
    if (syntaxTree(view.state).resolveInner(from, 1).name.includes("Comment")) return null;
    // BreakTest's $$ escapes a dollar; $$$ denotes a literal $ followed by a reference.
    let dollars = 0;
    for (let at = from - 1; at >= 0 && view.state.doc.sliceString(at, at + 1) === "$"; at--) dollars++;
    return dollars % 2 === 0 ? variable : null;
  },
});

export const breaktestVariables = ViewPlugin.define(view => ({
  decorations: matcher.createDeco(view),
  update(update: ViewUpdate) {
    this.decorations = matcher.updateDeco(update, this.decorations);
  },
}), { decorations: value => value.decorations });
