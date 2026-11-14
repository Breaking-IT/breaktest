import { isMap, isScalar, isSeq, parseDocument } from "yaml";
import { StateField, type EditorState } from "@codemirror/state";
import { codeFolding, foldEffect, foldedRanges, foldService, unfoldEffect } from "@codemirror/language";

export type NamedFold = { from: number; to: number; line: number; kind: string; label: string };
const kinds = new Set(["request", "transaction", "parallel", "background", "retry", "repeat", "while", "if", "forEach", "script", "csv", "set", "think"]);
export function namedFolds(state: EditorState): NamedFold[] {
  const text = state.doc.toString();
  const result: NamedFold[] = [];
  const doc = parseDocument(text);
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
const folds = StateField.define<NamedFold[]>({
  create: namedFolds,
  update: (value, transaction) => transaction.docChanged ? namedFolds(transaction.state) : value,
});
export const namedYamlFolding = [
  folds,
  foldService.of((state, lineStart) => state.field(folds).find(f => f.line === lineStart) ?? null),
  codeFolding({
    preparePlaceholder: (state, range) => state.field(folds).find(f => f.from === range.from)?.label ?? "…",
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
  const ranges = state.field(folds).filter(f => !requestsOnly || f.kind === "request");
  let end = -1;
  return ranges.filter(f => { if (f.from < end) return false; end = f.to; return true; }).map(f => foldEffect.of({ from: f.from, to: f.to }));
}
export function revealLine(state: EditorState, position: number) {
  const effects: ReturnType<typeof unfoldEffect.of>[] = [];
  foldedRanges(state).between(0, state.doc.length, (from, to) => { if ((from <= position && position <= to) || state.doc.lineAt(from).number === state.doc.lineAt(position).number) effects.push(unfoldEffect.of({ from, to })); });
  return effects;
}
