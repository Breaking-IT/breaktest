// Hiding request ids (`id: h3b0`, or the old `rec: h3b0`) in the YAML editor while "Show recording ids" is off. The
// text stays in the document: this is display only. The hidden text is a replace decoration and
// an atomic range, so the cursor steps over it; a transaction filter keeps typing, deleting and
// replacing next to it from changing the id or merging text into it. Which keys are ids comes
// from the shared parse (yaml-cache.ts), read again once typing pauses; in between the keys are
// mapped through the edits and the text around each edited one is read again.
import {EditorSelection, EditorState, MapMode, RangeSetBuilder, StateEffect, StateField, Transaction, type ChangeDesc, type ChangeSpec, type Extension, type Text} from '@codemirror/state';
import {Decoration, EditorView, ViewPlugin, type DecorationSet, type ViewUpdate} from '@codemirror/view';
import {SearchQuery, setSearchQuery} from '@codemirror/search';
import {recKeys, spanAt, touchesHidden, type HiddenSpan, type RecKey, type Source} from './yaml-rec.ts';
import {timed} from './perf.ts';

type Value = {
  show: boolean;
  keys: RecKey[];
  /** The span of each key (null: cannot be hidden cleanly), kept also while shown. */
  byKey: (HiddenSpan | null)[];
  /** The spans, in text order. */
  spans: HiddenSpan[];
  deco: DecorationSet;
  atomic: DecorationSet;
  fresh: boolean;
};

/** Shows (true) or hides (false) the recording ids. */
export const setShowRecordingIds = StateEffect.define<boolean>();
const setKeys = StateEffect.define<RecKey[]>();

const docSource = (doc: Text): Source => ({length: doc.length, slice: (from, to) => doc.sliceString(from, to)});
const hide = Decoration.replace({});
const atom = Decoration.mark({});

function build(show: boolean, keys: RecKey[], byKey: (HiddenSpan | null)[], fresh: boolean): Value {
  const spans: HiddenSpan[] = [];
  let last = -1;
  // Overlapping spans cannot happen in valid YAML; the second one stays visible.
  for (const s of byKey) if (s && s.from >= last) { spans.push(s); last = s.end; }
  if (show || !spans.length) return {show, keys, byKey, spans, deco: Decoration.none, atomic: Decoration.none, fresh};
  const deco = new RangeSetBuilder<Decoration>(), atomic = new RangeSetBuilder<Decoration>();
  for (const s of spans) { deco.add(s.from, s.to, hide); atomic.add(s.from, s.end, atom); }
  return {show, keys, byKey, spans, deco: deco.finish(), atomic: atomic.finish(), fresh};
}
function fromKeys(doc: Text, show: boolean, keys: RecKey[]): Value {
  const src = docSource(doc);
  return build(show, keys, keys.map((k) => spanAt(src, k.key, k.owner, k.flow)), true);
}
const keysFromParse = (doc: Text): RecKey[] | null => recKeys(doc.toString());

/** Keys mapped through `tr`'s changes; the spans of keys near a change are read again. */
function follow(value: Value, tr: Transaction): Value {
  const changes = tr.changes, doc = tr.state.doc;
  // The lines around each change (one more on each side), in the new text.
  const zones: [number, number][] = [];
  changes.iterChangedRanges((_fa, _ta, fromB, toB) => {
    const first = doc.lineAt(fromB), last = doc.lineAt(toB);
    const from = first.number > 1 ? doc.line(first.number - 1).from : first.from;
    const to = last.number < doc.lines ? doc.line(last.number + 1).to : last.to;
    const top = zones[zones.length - 1];
    if (top && top[1] >= from) top[1] = Math.max(top[1], to);
    else zones.push([from, to]);
  });
  const src = docSource(doc), keys: RecKey[] = [], byKey: (HiddenSpan | null)[] = [];
  let z = 0, reread = false;
  value.keys.forEach((k, i) => {
    const key = changes.mapPos(k.key, 1, MapMode.TrackDel);
    if (key === null) return;
    const moved: RecKey = {key, owner: changes.mapPos(k.owner, -1), flow: k.flow};
    while (z < zones.length && zones[z][1] < key) z++;
    const old = value.byKey[i];
    const touched = z < zones.length && zones[z][0] <= key || !!old && changes.touchesRange(Math.max(0, old.from - 1), Math.min(changes.length, old.end + 1)) !== false;
    keys.push(moved);
    const mapped = old && {...old, key, owner: moved.owner, from: changes.mapPos(old.from, 1), to: changes.mapPos(old.to, -1), end: changes.mapPos(old.end, -1)};
    if (touched || !old) {
      const span = spanAt(src, key, moved.owner, moved.flow);
      if (span?.from !== mapped?.from || span?.to !== mapped?.to || span?.end !== mapped?.end || span?.safe !== mapped?.safe) reread = true;
      byKey.push(span);
    } else byKey.push(mapped);
  });
  if (reread || keys.length !== value.keys.length) return build(value.show, keys, byKey, false);
  // Nothing hidden changed shape: the decorations move with the text (cheap for the view to
  // compare, unlike a new set).
  return {show: value.show, keys, byKey, spans: mapSpans(value.spans, changes), deco: value.deco.map(changes), atomic: value.atomic.map(changes), fresh: false};
}

export const recordingIds = StateField.define<Value>({
  create: (state) => fromKeys(state.doc, false, keysFromParse(state.doc) ?? []),
  update(value, tr) {
    if (tr.docChanged) {
      // Text set from outside the editor (another file opened, an edit in UI mode) is read at
      // once (its parse is usually cached already); typing is followed until typing pauses.
      const keys = tr.annotation(Transaction.userEvent) === undefined ? keysFromParse(tr.state.doc) : null;
      value = keys ? fromKeys(tr.state.doc, value.show, keys) : timed('rec-follow', () => follow(value, tr));
    }
    for (const effect of tr.effects) {
      if (effect.is(setShowRecordingIds) && effect.value !== value.show) value = build(effect.value, value.keys, value.byKey, value.fresh);
      if (effect.is(setKeys)) value = timed('rec-refresh', () => fromKeys(tr.state.doc, value.show, effect.value));
    }
    return value;
  },
  provide: (field) => [
    EditorView.decorations.from(field, (v) => v.deco),
    EditorView.atomicRanges.of((view) => view.state.field(field).atomic),
  ],
});

/** The spans hidden now (empty while ids are shown). */
export function hiddenNow(state: EditorState): readonly HiddenSpan[] {
  const value = state.field(recordingIds, false);
  return !value || value.show ? [] : value.spans;
}

/** Whether the ids are shown. */
export const recordingIdsShown = (state: EditorState): boolean => state.field(recordingIds, false)?.show ?? true;

/** Line starts of the block `rec` lines hidden after the line that ends at `lineEnd`: on screen
 * they are part of that line, so indenting it indents them too. */
export function hiddenLinesAfter(state: EditorState, lineEnd: number): number[] {
  const out: number[] = [];
  for (const s of near(hiddenNow(state), lineEnd, lineEnd)) if (!s.flow && s.from === lineEnd) out.push(state.doc.lineAt(s.key).from);
  return out;
}

/** Where a diagnostic at `from`..`to` is shown: on the line of its request when it points into
 * a hidden id. */
export function diagnosticRange(state: EditorState, from: number, to: number): {from: number; to: number; hidden: boolean} {
  for (const s of near(hiddenNow(state), from, to)) {
    if (from === to ? from > s.from && from < s.end || from === s.key : from < s.end && to > s.from) {
      const line = state.doc.lineAt(s.owner);
      return {from: line.from + (line.text.length - line.text.trimStart().length), to: line.to, hidden: true};
    }
  }
  return {from, to, hidden: false};
}

// ---------------------------------------------------------------------------------------------
// Editing next to hidden text.

/** Hidden spans that touch `from`..`to` (both ends inclusive). */
function near(spans: readonly HiddenSpan[], from: number, to: number): HiddenSpan[] {
  let low = 0, high = spans.length;
  while (low < high) { const mid = (low + high) >> 1; if (spans[mid].end < from) low = mid + 1; else high = mid; }
  const out: HiddenSpan[] = [];
  for (let i = low; i < spans.length && spans[i].from <= to; i++) out.push(spans[i]);
  return out;
}

type Change = {from: number; to: number; insert: string};
type Rewrite = {changes: Change[]; cursor?: number} | 'drop' | 'keep';

/** What a user's change `c` becomes next to hidden span `s` (positions in the old text). */
export function rewrite(doc: Text, s: HiddenSpan, c: Change, event: string): Rewrite {
  const {from: a, to: b, insert: t} = c;
  if (!s.flow) {
    // The step over the hidden line removed or replaced on its own (Backspace at the start of
    // the line below, Delete at the end of the line above, or the line break between them
    // selected): as if the id were not there, the two visible lines join; the id stays, as its
    // own line below the joined one.
    if (a === s.from && b === s.end && s.end > s.to) return join(doc, s, b, t);
    if (a <= s.from && b >= s.to) return 'keep';
    // Typed at the end of the hidden line: goes to the end of the line above.
    if (a === s.to && b === a) return {changes: [{from: s.from, to: s.from, insert: t}], cursor: s.from + t.length};
    // A change from the line break after the id on: as if it started at the end of the line above.
    if (a >= s.to && a < s.end && b > a) return join(doc, s, b, t);
    if (b <= s.from || a >= s.end) return 'keep';
    // A change that reaches the line break before the id (deleting the line above) keeps the id
    // a line of its own; one that would put text in front of it does not happen.
    if (b <= doc.lineAt(s.key).from) {
      if (t.endsWith('\n') || !t && (a === 0 || doc.sliceString(a - 1, a) === '\n')) return 'keep';
      // The line break after the line above deleted without stepping over the id (no editor
      // view to widen it): the same as Delete at the end of that line.
      if (!t && a === s.from && s.end > s.to) return join(doc, s, s.end, '');
    }
    return 'drop';
  }
  if (!t && a === s.from && b === s.to && /^delete\.(backward|forward)/.test(event)) {
    // One character deleted next to a flow id, widened to the id: the visible character beyond
    // it goes instead, unless that is the separator the id needs.
    if (event.startsWith('delete.backward')) return s.from > 0 ? {changes: [{from: s.from - 1, to: s.from, insert: ''}], cursor: s.from - 1} : 'drop';
    return s.safe === 'from' || s.to >= doc.length ? 'drop' : {changes: [{from: s.to, to: s.to + 1, insert: ''}], cursor: s.to};
  }
  if (a <= s.from && b >= s.to) return 'keep';
  if (b === a) {
    if (s.safe === 'from' && a === s.to) return {changes: [{from: s.from, to: s.from, insert: t}], cursor: s.from + t.length};
    if (s.safe === 'to' && a === s.from) return {changes: [{from: s.to, to: s.to, insert: t}], cursor: s.to + t.length};
    // The id alone in its mapping: what is typed becomes the next entry.
    if (s.safe === 'none' && (a === s.from || a === s.to)) return {changes: [{from: s.to, to: s.to, insert: ', ' + t}], cursor: s.to + 2 + t.length};
    // On the safe side, or away from it.
    return a <= s.from || a >= s.to ? 'keep' : 'drop';
  }
  if (b <= s.from) return 'keep';
  // Deleting the separator after a later entry's id would join the next entry to the id.
  if (a >= s.to) return s.safe === 'from' && a === s.to ? 'drop' : 'keep';
  return 'drop';
}

/** The old text from the hidden line's end to `b` replaced by `t` as if the hidden line were not
 * there: `t` and the rest of the line at `b` go to the end of the line above, and the hidden
 * line follows that line. */
function join(doc: Text, s: HiddenSpan, b: number, t: string): Rewrite {
  const lineEnd = doc.lineAt(b).to;
  return {changes: [{from: s.from, to: s.from, insert: t + doc.sliceString(b, lineEnd)}, {from: s.to, to: lineEnd, insert: ''}], cursor: s.from + t.length};
}

/** The user event of a change the filter looks at: typing, pasting, deleting, replacing. */
function guarded(tr: Transaction): string | null {
  const event = tr.annotation(Transaction.userEvent);
  if (!event || event === 'input.indent' || event === 'delete.dedent') return null;
  return /^(input|delete|move\.drop)/.test(event) ? event : null;
}

const protect = EditorState.transactionFilter.of((tr) => {
  const spans = hiddenNow(tr.startState);
  if (!spans.length) return tr;
  const event = tr.docChanged ? guarded(tr) : null;
  if (event) {
    const doc = tr.startState.doc, out: Change[] = [];
    let touched = false, cursor: number | undefined;
    tr.changes.iterChanges((fromA, toA, _fb, _tb, inserted) => {
      let parts: Change[] = [{from: fromA, to: toA, insert: inserted.toString()}];
      for (const s of near(spans, fromA, toA)) {
        const next: Change[] = [];
        for (const c of parts) {
          const r = rewrite(doc, s, c, event);
          if (r === 'keep') next.push(c);
          else { touched = true; if (r !== 'drop') { next.push(...r.changes); cursor = r.cursor; } }
        }
        parts = next;
      }
      out.push(...parts);
    });
    if (touched) {
      out.sort((x, y) => x.from - y.from || x.to - y.to);
      for (let i = 1; i < out.length; i++) if (out[i].from < out[i - 1].to) return [];
      const set = tr.startState.changes(out as ChangeSpec[]);
      const selection = cursor !== undefined && tr.startState.selection.ranges.length === 1
        ? EditorSelection.single(cursor) : tr.startState.selection.map(set, 1);
      return {changes: set, selection: snap(tr.startState, selection, mapSpans(spans, set), event, set.newLength),
        effects: tr.effects, scrollIntoView: tr.scrollIntoView, annotations: [Transaction.userEvent.of(event)]};
    }
  }
  if (!tr.selection && !tr.docChanged) return tr;
  const after = tr.docChanged ? mapSpans(spans, tr.changes) : spans;
  const selection = tr.newSelection;
  const snapped = snap(tr.startState, selection, after, tr.annotation(Transaction.userEvent) ?? null, tr.newDoc.length);
  return snapped.eq(selection) ? tr : [tr, {selection: snapped, sequential: true}];
});

function mapSpans(spans: readonly HiddenSpan[], changes: ChangeDesc): HiddenSpan[] {
  if (changes.empty) return spans as HiddenSpan[];
  return spans.map((s) => ({...s, from: changes.mapPos(s.from, 1), to: changes.mapPos(s.to, -1), end: changes.mapPos(s.end, -1)}));
}

/** Keeps the cursor out of hidden text, and off the side of an id where typing would change it. */
function snap(start: EditorState, selection: EditorSelection, spans: readonly HiddenSpan[], event: string | null, length: number): EditorSelection {
  const before = start.selection.main;
  const step = event === 'select' && before.empty;
  const ranges = selection.ranges.map((range) => {
    if (range.empty) {
      const pos = range.head;
      for (const s of near(spans, pos, pos)) {
        if (s.flow) {
          // An arrow key over a flow id: one step, not two at the same place on screen.
          if (step && s.safe === 'from' && before.head === s.from && pos === s.to) return EditorSelection.cursor(Math.min(s.to + 1, length));
          if (step && s.safe === 'to' && before.head === s.to && pos === s.from) return EditorSelection.cursor(Math.max(s.from - 1, 0));
          if (pos > s.from && pos < s.to) return EditorSelection.cursor(s.safe === 'to' ? s.to : s.from);
        } else if (pos > s.from && pos < s.end) return EditorSelection.cursor(s.from);
      }
      return range;
    }
    const lo = Math.min(range.anchor, range.head);
    const out = (pos: number) => {
      for (const s of near(spans, pos, pos)) if (pos > s.from && pos < s.end) return pos === lo ? s.from : s.end;
      return pos;
    };
    return EditorSelection.range(out(range.anchor), out(range.head));
  });
  return EditorSelection.create(ranges, selection.mainIndex);
}

// ---------------------------------------------------------------------------------------------
// Search: while ids are hidden, a match inside one is skipped (found, highlighted and replaced
// only once the ids are shown).

/** The search test that skips matches in hidden ids. */
export const outsideHidden = (_match: string, state: EditorState, from: number, to: number) => !touchesHidden(hiddenNow(state), from, to);

function searchWithoutHidden(): Extension {
  const test = outsideHidden;
  return [
    EditorState.transactionFilter.of((tr) => {
      if (!tr.effects.some((e) => e.is(setSearchQuery) && e.value.test !== test)) return tr;
      const effects = tr.effects.map((e) => e.is(setSearchQuery) && e.value.test !== test ? setSearchQuery.of(new SearchQuery({
        search: e.value.search, caseSensitive: e.value.caseSensitive, literal: e.value.literal, regexp: e.value.regexp,
        replace: e.value.replace, wholeWord: e.value.wholeWord, test,
      })) : e);
      const event = tr.annotation(Transaction.userEvent);
      return {changes: tr.changes, selection: tr.selection, effects, scrollIntoView: tr.scrollIntoView, annotations: event ? [Transaction.userEvent.of(event)] : []};
    }),
  ];
}

// ---------------------------------------------------------------------------------------------

const REFRESH_MS = 400;
const refresh = ViewPlugin.fromClass(class {
  timer: ReturnType<typeof setTimeout> | undefined;
  update(update: ViewUpdate) {
    if (!update.docChanged) return;
    clearTimeout(this.timer);
    const view = update.view;
    this.timer = setTimeout(() => {
      if (view.state.field(recordingIds).fresh) return;
      // Text that does not parse keeps the keys followed through the edits.
      const keys = timed('rec-keys', () => keysFromParse(view.state.doc));
      if (keys) view.dispatch({effects: setKeys.of(keys)});
    }, REFRESH_MS);
  }
  destroy() { clearTimeout(this.timer); }
});

/** The editor extension; `show` is the starting state of the toggle. */
export function hideRecordingIds(show: boolean, options: {refresh?: boolean} = {}): Extension {
  return [
    recordingIds.init((state) => fromKeys(state.doc, show, keysFromParse(state.doc) ?? [])),
    protect,
    searchWithoutHidden(),
    options.refresh === false ? [] : refresh,
  ];
}

/** Reads the ids from the text again now (tests; the editor does this once typing pauses). */
export const reparseRecordingIds = (state: EditorState) => setKeys.of(keysFromParse(state.doc) ?? state.field(recordingIds).keys);
