import {test} from 'node:test';
import assert from 'node:assert/strict';
import {parseDocument} from 'yaml';
import {EditorSelection, EditorState, type TransactionSpec} from '@codemirror/state';
import {SearchQuery, getSearchQuery, search, setSearchQuery} from '@codemirror/search';
import {hiddenSpans, recKeys, showRecordingIds, storeShowRecordingIds, touchesHidden, withoutRecordingIds} from '../src/lib/yaml-rec.ts';
import {diagnosticRange, hiddenNow, hideRecordingIds, outsideHidden, reparseRecordingIds, setShowRecordingIds} from '../src/lib/yaml-rec-hide.ts';
import {indentLines, outdentLines} from '../src/lib/yaml-indent.ts';
import {largePlan} from '../src/lib/large-plan.ts';
import {searchPlan, type SearchOptions} from '../src/lib/search-plan.ts';

const plan = `name: Shop
variables:
  rec: not-an-id
flows:
  main:
    steps:
      - request:
          name: Token
          path: /api/token
          useHeaders: [recorded-common]
          rec: udb6
          extract:
            token: {json: $.token}
      - request:
          name: Login
          rec: "h3b0"   # recorded
          body:
            text: "rec: not hidden"
      - request: {name: Pay, method: POST, path: /api/checkout, rec: c7d2, useHeaders: [client]}
      - request: {rec: 'aa11', name: First}
      - request: {name: Last, rec: zz99}
      - request: {rec: only}
      # rec: a comment
      - transaction:
          name: T
          steps:
            - request:
                rec: n3st
                path: /n
`;

const shown = (text: string) => withoutRecordingIds(text);

test('finds recording ids of requests only, from the parsed document', () => {
  const keys = recKeys(plan)!;
  const values = keys.map((k) => plan.slice(k.key).match(/^rec\s*:\s*([^,}\s]+)/)![1]);
  assert.deepEqual(values, ['udb6', '"h3b0"', 'c7d2', "'aa11'", 'zz99', 'only', 'n3st']);
  assert.deepEqual(keys.map((k) => k.flow), [false, false, true, true, true, true, false]);
  assert.ok(keys.every((k) => plan.slice(k.owner, k.owner + 7) === 'request'));
});

test('hides block lines with their line break and one separator in flow mappings', () => {
  const out = shown(plan);
  assert.ok(!/rec: (udb6|"h3b0"|c7d2|'aa11'|zz99|only|n3st)/.test(out), out);
  // Kept: a variable named rec, a string containing "rec:", a comment.
  assert.match(out, /  rec: not-an-id/);
  assert.match(out, /text: "rec: not hidden"/);
  assert.match(out, /# rec: a comment/);
  assert.match(out, /useHeaders: \[recorded-common\]\n          extract:/);
  assert.match(out, /name: Login\n          body:/);
  assert.match(out, /\{name: Pay, method: POST, path: \/api\/checkout, useHeaders: \[client\]\}/);
  assert.match(out, /\{name: First\}/);
  assert.match(out, /\{name: Last\}/);
  assert.match(out, /- request: \{\}/);
  assert.match(out, /- request:\n                path: \/n/);
  // What is shown is still the same plan, without the ids.
  const strip = (v: unknown): unknown => Array.isArray(v) ? v.map(strip) : v && typeof v === 'object'
    ? Object.fromEntries(Object.entries(v).filter(([k]) => k !== 'rec').map(([k, x]) => [k, strip(x)])) : v;
  const before = parseDocument(plan).toJS(), after = parseDocument(out).toJS();
  assert.deepEqual(after.variables, before.variables);
  assert.deepEqual(after.flows, strip(before.flows));
  assert.equal(parseDocument(out).errors.length, 0);
});

test('flow positions: first, middle, last, only, quoted, spread over lines', () => {
  const one = (inner: string) => shown(`steps:\n  - request: ${inner}\n`).split('\n')[1].slice('  - request: '.length);
  assert.equal(one('{rec: x1, name: A}'), '{name: A}');
  assert.equal(one('{ rec: x1, name: A }'), '{ name: A }');
  assert.equal(one('{name: A, rec: x1, path: /a}'), '{name: A, path: /a}');
  assert.equal(one('{name: A, rec: x1}'), '{name: A}');
  assert.equal(one('{rec: x1}'), '{}');
  assert.equal(one('{name: A, rec: "x 1", path: /a}'), '{name: A, path: /a}');
  assert.equal(one("{name: A, rec: 'x''1'}"), '{name: A}');
  assert.equal(shown('steps:\n  - request: {name: A,\n      rec: x1,\n      path: /a}\n'), 'steps:\n  - request: {name: A,\n      path: /a}\n');
});

test('CRLF files keep their line breaks', () => {
  const text = 'steps:\r\n  - request:\r\n      path: /a\r\n      rec: x1\r\n      name: A\r\n';
  assert.equal(shown(text), 'steps:\r\n  - request:\r\n      path: /a\r\n      name: A\r\n');
  const [span] = hiddenSpans(text)!;
  assert.equal(text.slice(span.to, span.end), '\r\n');
});

test('a comment after the id hides the line; a value continued on the next line is not hidden', () => {
  assert.equal(shown('steps:\n  - request:\n      path: /a\n      rec: x1 # from HAR\n'), 'steps:\n  - request:\n      path: /a\n');
  const continued = 'steps:\n  - request:\n      path: /a\n      rec: x1\n        more\n';
  assert.equal(shown(continued), continued);
});

test('text that does not parse hides nothing', () => {
  const broken = 'steps:\n  - request:\n      rec: x1\n      path: [/a\n';
  assert.equal(recKeys(broken), null);
  assert.equal(shown(broken), broken);
});

test('a match inside a hidden id is detected', () => {
  const spans = hiddenSpans(plan)!;
  const at = plan.indexOf('c7d2');
  assert.ok(touchesHidden(spans, at, at + 4));
  assert.ok(!touchesHidden(spans, plan.indexOf('not-an-id'), plan.indexOf('not-an-id') + 3));
});

test('the preference is off unless stored on', () => {
  const store = new Map<string, string>();
  const storage = {getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v)};
  assert.equal(showRecordingIds(storage), false);
  storeShowRecordingIds(true, storage);
  assert.equal(showRecordingIds(storage), true);
  assert.equal(showRecordingIds(undefined), false);
});

test('the generated large plan carries recording ids', () => {
  const text = largePlan(20);
  assert.equal(recKeys(text)!.length, 20);
  assert.equal(shown(text).includes('rec:'), false);
});

test('plan-wide search skips recording ids while they are hidden', () => {
  const nodes: any[] = [];
  const options: SearchOptions = {query: 'c7d2', regex: false, caseSensitive: false, scope: [], areas: [], rowField: 'both', types: [], byType: false};
  assert.equal(searchPlan(plan, nodes, options).length, 1);
  assert.equal(searchPlan(plan, nodes, {...options, hideRecordingIds: true}).length, 0);
  // A variable called rec is not a recording id.
  assert.equal(searchPlan(plan, nodes, {...options, query: 'not-an-id', hideRecordingIds: true}).length, 1);
});

// --- Editor behaviour, on an EditorState with the extension. ----------------------------------

const block = `steps:
  - request:
      name: A
      path: /a
      rec: h3b0
      method: GET
  - request: {name: B, rec: c7d2, path: /b}
`;
const create = (doc = block, show = false) => EditorState.create({doc, extensions: [hideRecordingIds(show, {refresh: false}), search()]});
const run = (state: EditorState, spec: TransactionSpec) => state.update(spec).state;
const head = (state: EditorState) => state.selection.main.head;
const lineEnd = (state: EditorState, text: string) => { const at = state.doc.toString().indexOf(text); return state.doc.lineAt(at).to; };
const lineStart = (state: EditorState, text: string) => state.doc.lineAt(state.doc.toString().indexOf(text)).from;

test('editor: hidden spans follow the toggle', () => {
  let state = create();
  assert.equal(hiddenNow(state).length, 2);
  state = run(state, {effects: setShowRecordingIds.of(true)});
  assert.equal(hiddenNow(state).length, 0);
  state = run(state, {effects: setShowRecordingIds.of(false)});
  assert.equal(hiddenNow(state).length, 2);
});

test('editor: the cursor never rests inside a hidden id', () => {
  let state = create();
  const [s] = hiddenNow(state);
  state = run(state, {selection: {anchor: s.to}});
  assert.equal(head(state), s.from);
  state = run(state, {selection: {anchor: s.key + 2}});
  assert.equal(head(state), s.from);
  // A selection ending inside it is widened over it.
  state = run(state, {selection: {anchor: lineStart(state, 'path: /a'), head: s.key + 2}});
  assert.equal(state.selection.main.head, s.end);
  // An arrow key over a flow id takes one step.
  const flow = hiddenNow(state)[1];
  state = run(state, {selection: {anchor: flow.from}});
  state = run(state, {selection: {anchor: flow.to}, userEvent: 'select'});
  assert.equal(head(state), flow.to + 1);
});

test('editor: Enter at the end of the line above a hidden line adds a line above it', () => {
  let state = create();
  const end = lineEnd(state, 'path: /a');
  state = run(state, {selection: {anchor: end}});
  state = run(state, {changes: {from: end, insert: '\n      '}, selection: {anchor: end + 7}, userEvent: 'input'});
  state = run(state, {changes: {from: head(state), insert: 'x: 1'}, selection: {anchor: head(state) + 4}, userEvent: 'input.type'});
  assert.match(state.doc.toString(), /path: \/a\n      x: 1\n      rec: h3b0\n      method: GET/);
  assert.equal(hiddenNow(state)[0].from, lineEnd(state, 'x: 1'));
});

test('editor: typing at the end of a hidden line goes to the line above', () => {
  let state = create();
  const [s] = hiddenNow(state);
  state = run(state, {changes: {from: s.to, insert: 'X'}, userEvent: 'input.type'});
  assert.match(state.doc.toString(), /path: \/aX\n      rec: h3b0\n/);
  assert.equal(head(state), lineEnd(state, 'path: /aX'));
});

test('editor: Backspace at the start of the line below joins the visible lines and keeps the id', () => {
  for (const widened of [false, true]) {
    let state = create();
    const [s] = hiddenNow(state);
    state = run(state, {selection: {anchor: s.end}});
    // Without a view the step is one character; an editor view widens it over the atomic id.
    state = run(state, {changes: {from: widened ? s.from : s.to, to: s.end}, userEvent: 'delete.backward'});
    assert.match(state.doc.toString(), /path: \/a      method: GET\n      rec: h3b0\n  - request/);
    assert.equal(head(state), s.from);
    assert.equal(hiddenNow(state)[0].from, lineEnd(state, 'method: GET'));
  }
});

test('editor: Delete at the end of the line above joins the line below, keeping the id', () => {
  for (const widened of [false, true]) {
    let state = create();
    const [s] = hiddenNow(state);
    state = run(state, {selection: {anchor: s.from}});
    state = run(state, {changes: {from: s.from, to: widened ? s.end : s.from + 1}, userEvent: 'delete.forward'});
    assert.match(state.doc.toString(), /path: \/a      method: GET\n      rec: h3b0\n/);
  }
});

test('editor: deleting or cutting a selection over a hidden id removes it; copying it copies the id', () => {
  let state = create();
  const from = state.doc.toString().indexOf('/a'), to = state.doc.toString().indexOf('GET');
  state = run(state, {selection: {anchor: from, head: to}});
  assert.match(state.sliceDoc(state.selection.main.from, state.selection.main.to), /rec: h3b0/);
  state = run(state, {changes: {from, to}, userEvent: 'delete.cut'});
  assert.equal(state.doc.toString().includes('h3b0'), false);
  assert.match(state.doc.toString(), /path: GET/);
  assert.equal(hiddenNow(state).length, 1);
});

test('editor: pasting a request with an id hides it after the next parse', () => {
  let state = create();
  const end = state.doc.length;
  state = run(state, {changes: {from: end, insert: '  - request:\n      path: /c\n      rec: p4st\n'}, userEvent: 'input.paste'});
  state = run(state, {effects: reparseRecordingIds(state)});
  assert.equal(hiddenNow(state).length, 3);
  assert.ok(state.doc.toString().includes('rec: p4st'));
});

test('editor: flow ids keep their separator when typing or deleting next to them', () => {
  let state = create();
  const flow = hiddenNow(state)[1];
  // Typed on the visible side: as it is.
  assert.match(run(state, {changes: {from: flow.from, insert: 'Y'}, userEvent: 'input.type'}).doc.toString(), /\{name: BY, rec: c7d2, path: \/b\}/);
  let first = create('steps:\n  - request: {rec: x1, name: A}\n');
  first = run(first, {changes: {from: hiddenNow(first)[0].to, insert: 'Y'}, userEvent: 'input.type'});
  assert.match(first.doc.toString(), /\{rec: x1, Yname: A\}/);
  first = run(first, {changes: {from: hiddenNow(first)[0].from, insert: 'Z'}, userEvent: 'input.type'});
  assert.match(first.doc.toString(), /\{rec: x1, ZYname: A\}/);
  // Typed after the hidden ", rec: c7d2": goes after "B".
  state = run(state, {changes: {from: flow.to, insert: 'X'}, userEvent: 'input.type'});
  assert.match(state.doc.toString(), /\{name: BX, rec: c7d2, path: \/b\}/);
  // Delete at the end of "BX" (widened over the id): the separator after it stays.
  const f2 = hiddenNow(state)[1];
  state = run(state, {changes: {from: f2.from, to: f2.to}, userEvent: 'delete.forward'});
  assert.match(state.doc.toString(), /\{name: BX, rec: c7d2, path: \/b\}/);
  // Backspace there deletes the X.
  state = run(state, {changes: {from: f2.from, to: f2.to}, userEvent: 'delete.backward'});
  assert.match(state.doc.toString(), /\{name: B, rec: c7d2, path: \/b\}/);
  // An only entry: typing makes a next entry.
  let only = create('steps:\n  - request: {rec: x1}\n');
  const s = hiddenNow(only)[0];
  only = run(only, {changes: {from: s.from, insert: 'n'}, userEvent: 'input.type'});
  assert.equal(only.doc.toString(), 'steps:\n  - request: {rec: x1, n}\n');
  assert.equal(withoutRecordingIds(only.doc.toString(), [...hiddenNow(only)]), 'steps:\n  - request: {n}\n');
});

test('editor: Tab and Shift-Tab move a hidden line with the line it is shown on', () => {
  let state = create();
  const target = {get state() { return state; }, dispatch: (tr: any) => { state = state.update(tr).state; }};
  const from = lineStart(state, 'name: A'), to = lineEnd(state, 'path: /a');
  state = run(state, {selection: EditorSelection.single(from, to)});
  indentLines(target as any);
  assert.match(state.doc.toString(), / {8}name: A\n {8}path: \/a\n {8}rec: h3b0\n {6}method: GET/);
  outdentLines(target as any);
  assert.equal(state.doc.toString(), block);
});

test('editor: search skips matches inside hidden ids while hidden', () => {
  let state = create(block + '  - think: h3b0\n');
  state = run(state, {effects: setSearchQuery.of(new SearchQuery({search: 'h3b0', replace: 'zzzz'}))});
  const query = getSearchQuery(state);
  assert.equal(query.test, outsideHidden);
  const found = (st: EditorState) => { const out: number[] = []; const c = query.getCursor(st); for (let m = c.next(); !m.done; m = c.next()) out.push(m.value.from); return out; };
  assert.deepEqual(found(state), [state.doc.toString().lastIndexOf('h3b0')]);
  state = run(state, {effects: setShowRecordingIds.of(true)});
  assert.equal(found(state).length, 2);
});

test('editor: a replacement inside a hidden id is not applied', () => {
  let state = create();
  const at = state.doc.toString().indexOf('h3b0');
  state = run(state, {changes: {from: at, to: at + 4, insert: 'zzzz'}, userEvent: 'input.replace.all'});
  assert.equal(state.doc.toString(), block);
});

test('editor: a diagnostic on a hidden line is shown on its request line', () => {
  const state = create();
  const at = state.doc.toString().indexOf('rec: h3b0');
  const range = diagnosticRange(state, at, at + 9);
  assert.equal(range.hidden, true);
  assert.equal(state.sliceDoc(range.from, range.to), '- request:');
  assert.equal(diagnosticRange(run(state, {effects: setShowRecordingIds.of(true)}), at, at + 9).hidden, false);
});

test('editor: text replaced from outside is read again at once', () => {
  let state = create();
  const other = 'steps:\n  - request: {path: /x, rec: q1q1}\nvariables:\n  rec: keep\n';
  state = run(state, {changes: {from: 0, to: state.doc.length, insert: other}});
  assert.equal(withoutRecordingIds(state.doc.toString(), [...hiddenNow(state)]), 'steps:\n  - request: {path: /x}\nvariables:\n  rec: keep\n');
});

test('editor: ids followed through edits until the next parse; broken text keeps them', () => {
  let state = create();
  const start = lineStart(state, 'name: A');
  state = run(state, {changes: {from: start, insert: '      x: [\n'}, userEvent: 'input.type'});
  assert.equal(hiddenNow(state).length, 2);
  state = run(state, {effects: reparseRecordingIds(state)});
  assert.equal(hiddenNow(state).length, 2);
  assert.match(withoutRecordingIds(state.doc.toString(), [...hiddenNow(state)]), /path: \/a\n      method: GET/);
});
