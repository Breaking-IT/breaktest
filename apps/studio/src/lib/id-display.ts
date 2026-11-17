import { EditorState, Facet, StateEffect, StateField } from "@codemirror/state";
import { Decoration, EditorView } from "@codemirror/view";
import { SearchQuery, setSearchQuery } from "@codemirror/search";
import type { HiddenId } from "./request-ids.ts";

export const showRequestIds = Facet.define<boolean, boolean>({ combine: (values) => values.some(Boolean) });
export const scannedIds = StateEffect.define<HiddenId[]>();
const ranges = StateField.define<HiddenId[]>({
  create: () => [],
  update(ids, tr) {
    for (const effect of tr.effects) if (effect.is(scannedIds)) return effect.value;
    // Drop stale syntax immediately. The worker refreshes the ranges after typing settles.
    return tr.docChanged ? [] : ids;
  },
});

const hidden = StateField.define({
  create: () => Decoration.none,
  update(previous, tr) {
    if (!tr.docChanged && !tr.selection && !tr.reconfigured && !tr.effects.some((e) => e.is(scannedIds)))
      return previous;
    const state = tr.state;
    if (state.facet(showRequestIds)) return Decoration.none;
    // Line commands can affect a neighbour (move, join, forward/backward delete).
    // Reveal those requests before the command computes its physical line range.
    const editing = state.selection.ranges
      .flatMap((r) => [r.head, r.anchor])
      .map((pos) => {
        const n = state.doc.lineAt(pos).number;
        return {
          from: state.doc.line(Math.max(1, n - 1)).from,
          to: state.doc.line(Math.min(state.doc.lines, n + 1)).to,
        };
      });
    return Decoration.set(
      state
        .field(ranges)
        .filter((id) => !editing.some((r) => r.from <= id.requestTo && r.to >= id.requestFrom))
        .map((id) => Decoration.replace({ block: true }).range(id.from, id.to)),
    );
  },
  provide: (f) => [EditorView.decorations.from(f), EditorView.atomicRanges.of((view) => view.state.field(f))],
});

export const idDisplay = [
  ranges,
  hidden,
  EditorState.transactionExtender.of((tr) => {
    const query = tr.effects.find((e) => e.is(setSearchQuery))?.value as SearchQuery | undefined;
    if (!query) return null;
    return {
      effects: setSearchQuery.of(
        new SearchQuery({
          ...query,
          test(match, state, from, to) {
            if (query.test && !query.test(match, state, from, to)) return false;
            let visible = true;
            state.field(hidden, false)?.between(from, to, (a, b) => {
              if (a < to && from < b) visible = false;
            });
            return visible;
          },
        }),
      ),
    };
  }),
];
