import test from 'node:test';
import assert from 'node:assert/strict';
import { EditorState, Transaction, type TransactionSpec } from '@codemirror/state';
import { history, undo, redo, isolateHistory } from '@codemirror/commands';
import { switchFile } from '../src/lib/editor-files.ts';

/** An editor without a view: its state, switched between files as the code editor does. */
function editor(file: string, text: string) {
  const states = new Map<string, EditorState>();
  const create = (doc: string) => EditorState.create({ doc, extensions: [history()] });
  let state = create(text);
  let shown = file;
  const dispatch = (tr: Transaction) => { state = tr.state; };
  return {
    get text() { return state.doc.toString(); },
    get file() { return shown; },
    edit(spec: TransactionSpec) { dispatch(state.update(spec)); },
    show(file: string, text: string) {
      const next = switchFile(states, shown, state, file, text, create);
      shown = file; state = next.state;
      if (next.change) dispatch(state.update({ changes: next.change }));
    },
    undo: () => undo({ state, dispatch }),
    redo: () => redo({ state, dispatch }),
  };
}

test('undo after a file switch undoes the edit of that file, never the switch', () => {
  const e = editor('plan.ts', 'plan: 1\n');
  // An explorer delete in a flow file: the flow comes into the editor, then the edit.
  e.show('flows/browse.ts', 'steps:\n  - a\n  - b\n');
  e.edit({ changes: { from: 9, to: 15, insert: '' }, annotations: isolateHistory.of('full') });
  assert.equal(e.text, 'steps:\n  - b\n');
  // A click elsewhere puts the plan in the editor.
  e.show('plan.ts', 'plan: 1\n');
  assert.equal(e.undo(), false, 'the plan has no edit to undo; the switch is none');
  assert.equal(e.text, 'plan: 1\n');
  // Back in the flow file, undo restores the step there.
  e.show('flows/browse.ts', 'steps:\n  - b\n');
  assert.equal(e.undo(), true);
  assert.equal(e.text, 'steps:\n  - a\n  - b\n');
  assert.equal(e.redo(), true);
  assert.equal(e.text, 'steps:\n  - b\n');
});

test('a file changed while it was not shown comes back with the change as an edit', () => {
  const e = editor('a.ts', 'a: 1\n');
  e.edit({ changes: { from: 3, to: 4, insert: '2' }, annotations: Transaction.time.of(1000) });
  e.show('b.ts', 'b: 1\n');
  // The change from outside comes long after the edit: two undo steps.
  e.show('a.ts', 'a: 3\n');
  assert.equal(e.text, 'a: 3\n');
  e.undo();
  assert.equal(e.text, 'a: 2\n');
  e.undo();
  assert.equal(e.text, 'a: 1\n');
});

test('an isolated change is an undo step of its own, even right after another change', () => {
  const e = editor('a.ts', 'one\ntwo\n');
  const now = Date.now();
  e.edit({ changes: { from: 3, insert: '!' }, annotations: Transaction.time.of(now) });
  e.edit({ changes: { from: 4, to: 8, insert: '' }, annotations: [Transaction.time.of(now + 10), isolateHistory.of('full')] });
  assert.equal(e.text, 'one!\n');
  e.undo();
  assert.equal(e.text, 'one!\ntwo\n', 'only the isolated change is undone');
});

test('a kept file whose text comes back with CRLF line endings gets no extra lines', () => {
  const e = editor('a', 'one\ntwo\nthree\n');
  e.show('b', 'other');
  e.show('a', 'one\r\ntwo\r\nthree\r\n');
  assert.equal(e.text, 'one\ntwo\nthree\n');
  e.show('b', 'other');
  e.show('a', 'one\r\nTWO\r\nthree\r\n');
  assert.equal(e.text, 'one\nTWO\nthree\n');
});
