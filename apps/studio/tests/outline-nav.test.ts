import test from 'node:test';
import assert from 'node:assert/strict';
import { SECTIONS, visibleRows, keyAction, rowAfterRemove, shownChildren, explorerKey, sectionRowId, undoKey, followSelection, afterDrag, type Cursor, type Row, type RowEnv } from '../src/lib/outline-nav.ts';
import { nodeKey, type OutlineNode } from '../src/lib/backend.ts';

const node = (kind: string, path: string[], children: OutlineNode[] = [], extra: Partial<OutlineNode> = {}): OutlineNode => ({ kind, label: path.at(-1)!, detail: '', path, line: 1, children, ...extra });
const step = (list: string, i: number, kind = 'request', children: OutlineNode[] = []) => node(kind, ['flows', 'f', list, String(i), kind], children);

const workloads = [node('workload', ['tests', 'load', 'flows', '0']), node('workload', ['tests', 'load', 'flows', '1'])];
const tx = step('steps', 1, 'transaction', [node('request', ['flows', 'f', 'steps', '1', 'transaction', 'steps', '0', 'request']), node('request', ['flows', 'f', 'steps', '1', 'transaction', 'steps', '1', 'request'])]);
const flow = node('flow', ['flows', 'f'], [step('steps', 0), tx, step('steps', 2)]);
const flow2 = node('flow', ['flows', 'g'], [node('request', ['flows', 'g', 'steps', '0', 'request'])]);
const tests = [node('test', ['tests', 'load'], workloads), node('test', ['tests', 'soak'])];
const profiles = [node('profile', ['profiles', 'local']), node('profile', ['profiles', 'acc'])];
const headers = node('sharedGroup', ['@shared', 'headers'], [node('headerProfile', ['shared', 'headers', 'h'])]);
const transactions = node('sharedGroup', ['@shared', 'transactions'], [node('fragment', ['shared', 'transactions', 't'], [node('request', ['shared', 'transactions', 't', 'steps', '0', 'request'])])]);
const sections = [
  { id: 'tests', nodes: tests },
  { id: 'profiles', nodes: profiles },
  { id: 'shared', nodes: [headers, transactions] },
  { id: 'flows', nodes: [flow, flow2] },
];

/** Everything open except what `closed` lists (keys or section ids). */
const env = (closed: string[] = []): RowEnv => ({
  key: nodeKey,
  isOpen: (n) => !closed.includes(nodeKey(n)),
  sectionOpen: (id) => !closed.includes(id),
});
const ids = (rows: Row[]) => rows.map((r) => r.id);
const at = (rows: Row[], id: string) => rows.findIndex((r) => r.id === id);

test('sections are in the order tests, profiles, shared, flows, files', () => {
  assert.deepEqual(SECTIONS.map((s) => s.id), ['tests', 'profiles', 'flows', 'shared', 'files']);
  assert.deepEqual(ids(visibleRows(sections, env())).filter((id) => id.startsWith('section:')), ['section:tests', 'section:profiles', 'section:shared', 'section:flows']);
});

test('a test is a leaf: its flow entries are not rows and it cannot open', () => {
  assert.deepEqual(shownChildren(tests[0]), []);
  const rows = visibleRows(sections, env());
  assert.equal(rows.some((r) => r.node?.kind === 'workload'), false);
  assert.equal(rows[at(rows, 'tests/load')].open, null);
  assert.equal(keyAction(rows, at(rows, 'tests/load'), 'ArrowRight'), null);
  assert.deepEqual(keyAction(rows, at(rows, 'tests/load'), 'ArrowLeft'), { type: 'move', to: at(rows, 'section:tests') });
  // The outline keeps the entries for search and flags.
  assert.equal(tests[0].children.length, 2);
});

test('a flow entry is shown by its test', () => {
  assert.equal(explorerKey(workloads[1]), 'tests/load');
  assert.equal(explorerKey({ ...workloads[1], file: 'a.yaml' }), 'a.yaml:tests/load');
  assert.equal(explorerKey(profiles[0]), 'profiles/local');
});

test('visible rows cross sections and skip what is collapsed', () => {
  const rows = visibleRows(sections, env());
  assert.deepEqual(ids(rows).slice(0, 8), ['section:tests', 'tests/load', 'tests/soak', 'section:profiles', 'profiles/local', 'profiles/acc', 'section:shared', '@shared/headers']);
  assert.equal(rows.length, 21);
  const collapsed = visibleRows(sections, env(['flows/f/steps/1/transaction', 'profiles', 'flows/f']));
  assert.equal(collapsed.some((r) => r.id === 'profiles/local'), false);
  assert.equal(collapsed.some((r) => r.id === 'flows/f/steps/0/request'), false);
  assert.equal(collapsed[at(collapsed, 'flows/f')].open, false);
  const nested = visibleRows(sections, env(['flows/f/steps/1/transaction']));
  assert.equal(nested.some((r) => r.id.includes('transaction/steps')), false);
  assert.equal(nested.some((r) => r.id === 'flows/f/steps/2/request'), true);
});

test('arrow down and up step over visible rows, across sections, and stop at the ends', () => {
  const rows = visibleRows(sections, env(['flows/f/steps/1/transaction']));
  const down = (id: string) => (keyAction(rows, at(rows, id), 'ArrowDown') as any)?.to;
  const up = (id: string) => (keyAction(rows, at(rows, id), 'ArrowUp') as any)?.to;
  assert.equal(down('tests/soak'), at(rows, 'section:profiles'));
  assert.equal(down('profiles/acc'), at(rows, 'section:shared'));
  assert.equal(down('flows/f/steps/1/transaction'), at(rows, 'flows/f/steps/2/request'));
  assert.equal(up('flows/f/steps/2/request'), at(rows, 'flows/f/steps/1/transaction'));
  assert.equal(up('section:flows'), at(rows, 'shared/transactions/t/steps/0/request'));
  assert.equal(down(rows[rows.length - 1].id), undefined);
  assert.equal(keyAction(rows, 0, 'ArrowUp'), null);
});

test('home and end go to the first and last visible row', () => {
  const rows = visibleRows(sections, env());
  assert.deepEqual(keyAction(rows, 5, 'Home'), { type: 'move', to: 0 });
  assert.deepEqual(keyAction(rows, 5, 'End'), { type: 'move', to: rows.length - 1 });
  assert.equal(keyAction(rows, 0, 'Home'), null);
  assert.deepEqual(keyAction(rows, -1, 'ArrowDown'), { type: 'move', to: 0 });
  assert.equal(keyAction([], 0, 'ArrowDown'), null);
});

test('arrow right opens a collapsed node, else enters its first child', () => {
  const rows = visibleRows(sections, env(['flows/f/steps/1/transaction']));
  const closed = at(rows, 'flows/f/steps/1/transaction');
  assert.deepEqual(keyAction(rows, closed, 'ArrowRight'), { type: 'open', id: 'flows/f/steps/1/transaction' });
  const open = visibleRows(sections, env());
  assert.deepEqual(keyAction(open, at(open, 'flows/f/steps/1/transaction'), 'ArrowRight'), { type: 'move', to: at(open, 'flows/f/steps/1/transaction') + 1 });
  assert.equal(keyAction(open, at(open, 'flows/f/steps/0/request'), 'ArrowRight'), null);
  // A collapsed section opens too.
  const none = visibleRows(sections, env(['profiles']));
  assert.deepEqual(keyAction(none, at(none, 'section:profiles'), 'ArrowRight'), { type: 'open', id: 'section:profiles' });
});

test('arrow left closes an open node, else goes to the parent; a heading has none', () => {
  const rows = visibleRows(sections, env());
  const tr = at(rows, 'flows/f/steps/1/transaction');
  assert.deepEqual(keyAction(rows, tr, 'ArrowLeft'), { type: 'close', id: 'flows/f/steps/1/transaction' });
  const child = at(rows, 'flows/f/steps/1/transaction/steps/0/request');
  assert.deepEqual(keyAction(rows, child, 'ArrowLeft'), { type: 'move', to: tr });
  assert.deepEqual(keyAction(rows, at(rows, 'flows/f/steps/0/request'), 'ArrowLeft'), { type: 'move', to: at(rows, 'flows/f') });
  // A top-level element goes to its section's heading, a closed heading stays.
  assert.deepEqual(keyAction(rows, at(rows, 'profiles/local'), 'ArrowLeft'), { type: 'move', to: at(rows, 'section:profiles') });
  assert.deepEqual(keyAction(rows, at(rows, 'section:profiles'), 'ArrowLeft'), { type: 'close', id: 'section:profiles' });
  const shut = visibleRows(sections, env(['profiles']));
  assert.equal(keyAction(shut, at(shut, 'section:profiles'), 'ArrowLeft'), null);
});

test('after a delete the cursor goes to the next sibling, else the previous, else the parent', () => {
  const before = visibleRows(sections, env());
  const after = (removed: string) => before.filter((r) => r.id !== removed && !r.id.startsWith(removed + '/'));
  const check = (id: string, expected: string) => {
    const rest = after(id);
    const target = rowAfterRemove(before, at(before, id), rest);
    // Rows are named by their keys here; a real delete renumbers siblings, so compare positions.
    assert.equal(rest[target].id, expected, id);
  };
  // The transaction (with its two visible children) goes: the step after it is next.
  check('flows/f/steps/1/transaction', 'flows/f/steps/2/request');
  // The last step goes: its previous sibling is the transaction, not the transaction's last child.
  check('flows/f/steps/2/request', 'flows/f/steps/1/transaction');
  // The only step of a flow goes: the flow.
  check('flows/g/steps/0/request', 'flows/g');
  // The last test goes: the previous test; the first goes: the next.
  check('tests/soak', 'tests/load');
  check('tests/load', 'tests/soak');
  // The last profile: the previous one.
  check('profiles/acc', 'profiles/local');
});

test('after deleting the only element of a section the cursor lands on its heading', () => {
  const single = [{ id: 'tests', nodes: [tests[1]] }, { id: 'profiles', nodes: profiles }];
  const before = visibleRows(single, env());
  const after = before.filter((r) => r.id !== 'tests/soak');
  assert.equal(after[rowAfterRemove(before, at(before, 'tests/soak'), after)].id, 'section:tests');
});

test('after deleting a collapsed node its hidden children do not count', () => {
  const before = visibleRows(sections, env(['flows/f/steps/1/transaction']));
  const index = at(before, 'flows/f/steps/1/transaction');
  const after = before.filter((r) => r.id !== 'flows/f/steps/1/transaction');
  assert.equal(after[rowAfterRemove(before, index, after)].id, 'flows/f/steps/2/request');
});

test('nothing left gives -1, and the heading ids are stable', () => {
  assert.equal(rowAfterRemove([], 0, []), -1);
  assert.equal(sectionRowId('flows'), 'section:flows');
});

test('undo shortcuts in the explorer', () => {
  const key = (k: string, extra: Partial<{ metaKey: boolean; ctrlKey: boolean; shiftKey: boolean; altKey: boolean }> = {}) => undoKey({ key: k, metaKey: false, ctrlKey: false, shiftKey: false, altKey: false, ...extra });
  assert.equal(key('z', { metaKey: true }), 'undo');
  assert.equal(key('z', { ctrlKey: true }), 'undo');
  assert.equal(key('Z', { metaKey: true, shiftKey: true }), 'redo');
  assert.equal(key('Z', { ctrlKey: true, shiftKey: true }), 'redo');
  assert.equal(key('y', { ctrlKey: true }), 'redo');
  assert.equal(key('y', { metaKey: true }), null);
  assert.equal(key('z'), null);
  assert.equal(key('z', { metaKey: true, altKey: true }), null);
  assert.equal(key('Backspace', { metaKey: true }), null);
});

test('after a drag the cursor goes where the selection says the element went', () => {
  // Rows [A, B]; B was clicked last. A is dragged after B: A's new key is B's old one.
  const A = 'flows/f/steps/0/request', B = 'flows/f/steps/1/request';
  let state: Cursor = { cursor: B, committed: B, follow: false };
  state = afterDrag(state, A, true);
  assert.equal(state.cursor, A);
  // The move selects A at its new place, which has the key B had: the cursor goes there, on
  // the element the Inspector shows (it stayed on row 0, now B, before).
  state = followSelection(state, B);
  assert.deepEqual(state, { cursor: B, committed: B, follow: false });
  // Without a move (dropped nowhere) the explorer's own selection leaves the cursor alone.
  state = afterDrag({ cursor: B, committed: B, follow: false }, A, false);
  assert.equal(followSelection(state, B).cursor, A);
  // A selection made elsewhere moves the cursor; the explorer's own does not.
  assert.equal(followSelection({ cursor: A, committed: A, follow: false }, B).cursor, B);
  assert.equal(followSelection({ cursor: B, committed: A, follow: false }, A).cursor, B);
});
