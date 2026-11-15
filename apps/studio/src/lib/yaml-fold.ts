import { isMap, isScalar, isSeq } from "yaml";
import { StateEffect, StateField, type EditorState } from "@codemirror/state";
import { ViewPlugin, type ViewUpdate } from "@codemirror/view";
import { parsed } from "./yaml-cache.ts";
import { codeFolding, foldEffect, foldedRanges, foldService, unfoldEffect } from "@codemirror/language";

export type NamedFold = { from: number; to: number; line: number; kind: string; label: string };
const kinds = new Set(["request", "transaction", "parallel", "background", "retry", "repeat", "while", "if", "forEach", "script", "csv", "set", "think"]);
export function namedFolds(state: EditorState): NamedFold[] {
  const text = state.doc.toString();
  const result: NamedFold[] = [];
  const doc = parsed(text);
  function walk(value: unknown, path: string[] = []) {
    if (isMap(value)) {
      for (const pair of value.items) {
        const key = isScalar(pair.key) ? String(pair.key.value) : "";
        const child = pair.value;
        if (["steps", "then", "else", "before", "after"].includes(path.at(-2) ?? "") && kinds.has(key) && isScalar(pair.key) && pair.key.range && (isMap(child) || isSeq(child)) && child.range) {
          const line = state.doc.lineAt(pair.key.range[0]);
          const to = line.to + text.slice(line.to, child.range[1]).trimEnd().length;
          if (to > line.to) {
            const get = (key: string) => isMap(child) ? child.get(key) : undefined;
            const name = get("name");
            const fallback = key === "request" ? `${get("method") ?? "GET"} ${get("path") ?? get("url") ?? "request"}` : get("file") ?? get("condition") ?? key;
            result.push({ from: line.to, to, line: line.from, kind: key, label: String(name ?? fallback).replace(/\s+/g, " ").slice(0, 160) });
          }
        }
        walk(child, [...path, key]);
      }
    } else if (isSeq(value)) value.items.forEach((item, index) => walk(item, [...path, String(index)]));
  }
  walk(doc.contents);
  return result;
}
/** The named folds read from the text again, once typing pauses. */
const setFolds = StateEffect.define<NamedFold[]>();
// Reading the folds means parsing the whole text: on a large plan too slow for every keystroke.
// An edit moves the folds along with the text; the text is read again once typing pauses.
const folds = StateField.define<{ list: NamedFold[]; fresh: boolean }>({
  create: (state) => ({ list: namedFolds(state), fresh: true }),
  update(value, transaction) {
    for (const effect of transaction.effects) if (effect.is(setFolds)) return { list: effect.value, fresh: true };
    if (!transaction.docChanged) return value;
    const changes = transaction.changes;
    const list = value.list.map((f) => {
      const line = transaction.state.doc.lineAt(changes.mapPos(f.line, -1)).from;
      return { ...f, line, from: changes.mapPos(f.from, -1), to: changes.mapPos(f.to, 1) };
    });
    return { list, fresh: false };
  },
});
const REFRESH_MS = 400;
const refresh = ViewPlugin.fromClass(class {
  timer: ReturnType<typeof setTimeout> | undefined;
  update(update: ViewUpdate) {
    if (!update.docChanged) return;
    clearTimeout(this.timer);
    const view = update.view;
    this.timer = setTimeout(() => { if (!view.state.field(folds).fresh) view.dispatch({ effects: setFolds.of(namedFolds(view.state)) }); }, REFRESH_MS);
  }
  destroy() { clearTimeout(this.timer); }
});
/** The named folds of the text as it is now. */
const current = (state: EditorState) => { const value = state.field(folds); return value.fresh ? value.list : namedFolds(state); };
export const namedYamlFolding = [
  folds,
  refresh,
  foldService.of((state, lineStart) => state.field(folds).list.find(f => f.line === lineStart) ?? null),
  codeFolding({
    preparePlaceholder: (state, range) => state.field(folds).list.find(f => f.from === range.from)?.label ?? "…",
    placeholderDOM: (_view, onclick, label: string) => {
      const button = document.createElement("button");
      button.className = "cm-foldPlaceholder";
      button.textContent = label === "…" ? "…" : ` (${label}) …`;
      button.title = `Expand ${label}`;
      button.setAttribute("aria-label", `Expand ${label}`);
      button.onclick = onclick;
      return button;
    },
  }),
];
export function collapseNamed(state: EditorState, requestsOnly = false) {
  const ranges = current(state).filter(f => !requestsOnly || f.kind === "request");
  let end = -1;
  return ranges.filter(f => { if (f.from < end) return false; end = f.to; return true; }).map(f => foldEffect.of({ from: f.from, to: f.to }));
}
export function revealLine(state: EditorState, position: number) {
  const effects: ReturnType<typeof unfoldEffect.of>[] = [];
  foldedRanges(state).between(0, state.doc.length, (from, to) => { if ((from <= position && position <= to) || state.doc.lineAt(from).number === state.doc.lineAt(position).number) effects.push(unfoldEffect.of({ from, to })); });
  return effects;
}
