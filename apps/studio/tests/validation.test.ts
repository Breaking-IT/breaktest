import { test } from 'node:test';
import assert from 'node:assert/strict';
import { WaterfallBuilder, waterfalls } from '../src/lib/result-timing.ts';
import { atBottom, autoCollapsed, failed, finished, followAfterScroll, follows, groupStatus, isCollapsed, type Follow } from '../src/lib/validation-list.ts';
import { applyAction, emptyReplica, emptyValidation, isCommand, isReplyMessage, isStateMessage, MAX_LOG_LINES, onErrorPolicy, PendingEdits, Publisher, readOptions, readView, receive, storeOptions, storeView, windowTitle, type Action, type StateMessage } from '../src/lib/validation-state.ts';
import { validationEvents } from '../src/lib/mock-validation.ts';
import type { EngineEvent, Sample } from '../src/lib/backend.ts';

const sample = (fields: Partial<Sample>): Sample => ({ type: 'sample', kind: 'request', name: 'r', ms: 10, startMs: 0, transaction: 'Login', transactionId: 'one', ok: true, status: 200, sent: 0, received: 0, error: null, url: null, requestHeaders: null, responseHeaders: null, responseBody: null, ...fields });
const transaction = (fields: Partial<Sample>): Sample => sample({ kind: 'transaction', name: 'Login', transaction: null, ...fields });
const memory = () => { const map = new Map<string, string>(); return { getItem: (key: string) => map.get(key) ?? null, setItem: (key: string, value: string) => void map.set(key, value) }; };

// ---- The list: groups that only change where a result arrived ----------------------------

test('the incremental grouping gives what grouping the whole list gives, at every length', () => {
  const events = validationEvents({ requests: 60, stopOnError: false, thinkTime: false });
  const items = events.flatMap((e) => e.type === 'sample' ? [e] : e.type === 'flow' ? [{ flow: e.name }] : []);
  const builder = new WaterfallBuilder();
  const grown: (Sample | { flow: string })[] = [];
  for (const item of items) {
    grown.push(item);
    assert.deepEqual(builder.sync(grown), waterfalls(grown));
  }
  assert.ok(builder.sync(grown).length > 10);
});

test('a new result replaces only its own group; nothing new gives the same list back', () => {
  const builder = new WaterfallBuilder();
  const items: (Sample | { flow: string })[] = [{ flow: 'main' }, sample({ transactionId: 'one' }), transaction({ transactionId: 'one' }), sample({ transactionId: 'two', transaction: 'Search' })];
  const before = builder.sync(items);
  assert.equal(builder.sync(items), before);
  items.push(sample({ transactionId: 'two', transaction: 'Search', startMs: 20 }));
  const after = builder.sync(items);
  assert.notEqual(after, before);
  assert.equal(after[0], before[0]);
  assert.notEqual(after[1], before[1]);
  assert.equal(before[1].requests.length, 1, 'the list handed out before is not changed');
  assert.equal(after[1].requests.length, 2);
  assert.deepEqual(after.map((g) => g.id), before.map((g) => g.id));
});

test('another list, or a shorter one, is a new run', () => {
  const builder = new WaterfallBuilder();
  const first = [sample({}), transaction({})];
  assert.equal(builder.sync(first).length, 1);
  assert.deepEqual(builder.sync([]), []);
  const second = [sample({ transactionId: 'x', transaction: 'Other' })];
  assert.equal(builder.sync(second)[0].name, 'Other');
  second.length = 0;
  assert.deepEqual(builder.sync(second), []);
});

test('only the first group of a flow is marked as its start', () => {
  const groups = waterfalls([{ flow: 'a' }, sample({ transactionId: '1' }), transaction({ transactionId: '1' }), sample({ transactionId: '2' }), { flow: 'b' }, sample({ transactionId: '3' })]);
  assert.deepEqual(groups.map((g) => [g.flow, g.flowStart]), [['a', true], ['a', false], ['b', true]]);
});

// ---- Collapse rules ----------------------------------------------------------------------

test('a transaction collapses once it finished without a failure', () => {
  const [live] = waterfalls([sample({})]);
  assert.equal(finished(live), false);
  assert.equal(autoCollapsed(live), false, 'still running: its requests show');
  const [done] = waterfalls([sample({}), transaction({})]);
  assert.equal(autoCollapsed(done), true);
  assert.equal(done.requests.length, 1, 'the collapsed row still knows its requests');
});

test('a transaction with a failed request, or that failed itself, stays expanded', () => {
  const [request] = waterfalls([sample({}), sample({ ok: false, startMs: 5 }), transaction({ ok: false })]);
  assert.equal(failed(request), true);
  assert.equal(autoCollapsed(request), false);
  const [own] = waterfalls([sample({}), transaction({ ok: false })]);
  assert.equal(autoCollapsed(own), false);
  // The engine can report the transaction as passed while a request in it failed.
  const [mixed] = waterfalls([sample({ ok: false }), transaction({ ok: true })]);
  assert.equal(autoCollapsed(mixed), false);
});

test('requests outside a transaction never collapse by themselves', () => {
  const [loose] = waterfalls([sample({ transaction: null, transactionId: null })]);
  assert.equal(autoCollapsed(loose), false);
  assert.equal(groupStatus(loose, false), 'ok');
});

test('a choice made by hand is kept, whatever happens to the transaction afterwards', () => {
  const manual = new Map<string, boolean>();
  const items = [sample({})];
  let [group] = waterfalls(items);
  assert.equal(isCollapsed(group, manual), false);
  manual.set(group.id, true); // collapsed by hand while it runs
  items.push(sample({ ok: false, startMs: 3 }), transaction({ ok: false }));
  [group] = waterfalls(items);
  assert.equal(isCollapsed(group, manual), true, 'a failure does not expand it again');
  const [passed] = waterfalls([sample({}), transaction({})]);
  manual.set(passed.id, false); // expanded by hand after it collapsed
  assert.equal(isCollapsed(passed, manual), false);
  manual.clear(); // a new run
  assert.equal(isCollapsed(passed, manual), true);
});

test('a group shows as running until its transaction arrives or the run ends', () => {
  const [live] = waterfalls([sample({})]);
  assert.equal(groupStatus(live, true), 'running');
  assert.equal(groupStatus(live, false), 'ok');
  assert.equal(groupStatus(waterfalls([sample({ ok: false })])[0], true), 'failed');
});

// ---- Auto-scroll -------------------------------------------------------------------------

test('following pauses when the user scrolls up and takes up again at the bottom', () => {
  let follow: Follow = { paused: false, top: 600 };
  // Content 1000 high in a view of 400: the bottom is at 600.
  follow = followAfterScroll(follow, { top: 400, height: 1000, viewport: 400 });
  assert.equal(follow.paused, true);
  assert.equal(follows(true, follow), false);
  // New rows arrive below: nothing scrolls, the user stays where they are.
  follow = followAfterScroll(follow, { top: 450, height: 1400, viewport: 400 });
  assert.equal(follow.paused, true, 'scrolling down a little is not the bottom');
  follow = followAfterScroll(follow, { top: 990, height: 1400, viewport: 400 });
  assert.equal(follow.paused, false, 'within the slack of the bottom');
  assert.equal(follows(true, follow), true);
  assert.equal(follows(false, follow), false, 'switched off, nothing follows');
});

test('content that grew between two scrolls does not pause following', () => {
  // The list scrolled itself to 600; before the scroll was reported, rows were added.
  const follow = followAfterScroll({ paused: false, top: 500 }, { top: 600, height: 1300, viewport: 400 });
  assert.equal(follow.paused, false);
  assert.equal(follow.top, 600);
});

test('a list that got shorter (a transaction collapsed) keeps following', () => {
  // The browser clamps the offset: it went down, but it is the bottom.
  const follow = followAfterScroll({ paused: false, top: 600 }, { top: 480, height: 880, viewport: 400 });
  assert.equal(follow.paused, false);
  assert.equal(atBottom({ top: 0, height: 300, viewport: 400 }), true, 'a list that fits is at its bottom');
});

// ---- The shared state --------------------------------------------------------------------

const engine = (): (EngineEvent | { type: 'log'; line: string })[] => [
  { type: 'engine', path: '/bin/bt', pid: 1 },
  { type: 'phase', message: 'Connecting…' },
  { type: 'flow', name: 'main' },
  { type: 'requestStart', name: 'home' },
  { type: 'requestStart', name: 'login' },
  sample({ name: 'home' }),
  { type: 'log', line: 'warning: slow' },
  sample({ name: 'login', ok: false, startMs: 12 }),
  transaction({ ok: false }),
  { type: 'tick', seconds: 2, users: 1, requests: 2, errors: 1, rows: [] },
];

test('events reduce into the state: results, pending requests, counts, log', () => {
  const state = emptyValidation();
  applyAction(state, { type: 'reset', phase: 'Starting…', agent: false });
  assert.deepEqual([state.run, state.running, state.phase], [1, true, 'Starting…']);
  applyAction(state, { type: 'events', events: engine().slice(0, 5) });
  assert.deepEqual(state.pending, ['home', 'login']);
  assert.equal(state.phase, 'Connecting…');
  applyAction(state, { type: 'events', events: engine().slice(5) });
  assert.deepEqual(state.pending, []);
  assert.equal(state.samples.length, 4, 'the flow, two requests and the transaction');
  assert.deepEqual([state.requests, state.failed, state.seconds], [2, 1, 2]);
  assert.deepEqual(state.logs, ['warning: slow']);
  applyAction(state, { type: 'patch', fields: { stopping: true } });
  applyAction(state, { type: 'exit', code: 1 });
  assert.deepEqual([state.running, state.stopping, state.exitCode], [false, false, 1]);
  // The next run starts empty and counts on.
  applyAction(state, { type: 'reset', phase: 'Starting…', agent: false });
  assert.deepEqual([state.run, state.samples.length, state.requests, state.failed, state.exitCode, state.logs.length], [2, 0, 0, 0, null, 0]);
});

test('the log keeps its last lines only', () => {
  const state = emptyValidation();
  applyAction(state, { type: 'events', events: Array.from({ length: MAX_LOG_LINES + 20 }, (_, i) => ({ type: 'log' as const, line: `line ${i}` })) });
  assert.equal(state.logs.length, MAX_LOG_LINES);
  assert.equal(state.logs.at(-1), `line ${MAX_LOG_LINES + 19}`);
});

test('a run reported whole (from the chat) replaces the results and keeps its number while it grows', () => {
  const state = emptyValidation();
  const report = (samples: Sample[], running: boolean): Action => ({ type: 'replace', samples, logs: [], summary: null, running, phase: 'Validating from chat…', exitCode: running ? null : 0 });
  applyAction(state, report([sample({})], true));
  assert.deepEqual([state.run, state.agent, state.running, state.requests], [1, true, true, 1]);
  applyAction(state, report([sample({}), sample({ ok: false }), transaction({})], false));
  assert.deepEqual([state.run, state.running, state.requests, state.failed, state.exitCode], [1, false, 2, 1, 0]);
  applyAction(state, report([sample({})], true));
  assert.equal(state.run, 2, 'fewer results: another run');
  applyAction(state, { type: 'clear' });
  assert.deepEqual([state.run, state.agent, state.samples.length], [0, false, 0]);
});

test('the options survive a run and a clear; the plan and notice are patched in', () => {
  const state = emptyValidation({ onError: 'stop', thinkTime: true });
  applyAction(state, { type: 'patch', fields: { planName: 'Shop', planPath: '/p/breaktest.yaml', notice: 'Fix 2 errors first' } });
  applyAction(state, { type: 'reset', phase: '', agent: false });
  assert.equal(state.notice, '', 'a run that starts clears why the last one did not');
  applyAction(state, { type: 'clear' });
  assert.deepEqual(state.options, { onError: 'stop', thinkTime: true });
  assert.equal(state.planName, 'Shop');
});

// ---- Between the windows -----------------------------------------------------------------

/** What a message is after it crossed between two windows. */
const wire = <T>(message: T): T => JSON.parse(JSON.stringify(message));

/** The main window: a state, a publisher, and the messages it sent. */
function mainWindow() {
  const state = emptyValidation();
  const publisher = new Publisher();
  const sent: StateMessage[] = [];
  return { state, publisher, sent, dispatch(action: Action) { applyAction(state, action); sent.push(wire(publisher.actions([action]))); }, snapshot: (pick?: number) => wire(publisher.snapshot(state, pick)) };
}

test('a detached window that takes a snapshot and then the actions has the same state as the main window', () => {
  const main = mainWindow();
  main.dispatch({ type: 'patch', fields: { planName: 'Shop', planPath: '/p/plan.yaml' } });
  main.dispatch({ type: 'reset', phase: 'Starting…', agent: false });
  main.dispatch({ type: 'events', events: engine().slice(0, 6) });
  // The window opens in the middle of the run.
  const replica = emptyReplica();
  assert.equal(receive(replica, main.sent.at(-1)!), 'resync', 'no snapshot yet: it asks for one');
  assert.equal(receive(replica, main.snapshot(2)), 'applied');
  assert.deepEqual(replica.state, main.state);
  const from = main.sent.length;
  main.dispatch({ type: 'events', events: engine().slice(6) });
  main.dispatch({ type: 'exit', code: 1 });
  main.dispatch({ type: 'patch', fields: { options: { onError: 'stop', thinkTime: true } } });
  main.dispatch({ type: 'reset', phase: 'Starting…', agent: false });
  for (const message of main.sent.slice(from)) assert.equal(receive(replica, message), 'applied');
  assert.deepEqual(replica.state, wire(main.state));
  assert.equal(replica.state!.run, 2);
  assert.deepEqual(replica.state!.options, { onError: 'stop', thinkTime: true });
});

test('a message that arrives twice is ignored; a missing one asks for a new snapshot', () => {
  const main = mainWindow();
  main.dispatch({ type: 'reset', phase: '', agent: false });
  const replica = emptyReplica();
  receive(replica, main.snapshot());
  main.dispatch({ type: 'events', events: [sample({ name: 'a' })] });
  main.dispatch({ type: 'events', events: [sample({ name: 'b' })] });
  main.dispatch({ type: 'events', events: [sample({ name: 'c' })] });
  const [a, b, c] = main.sent.slice(-3);
  assert.equal(receive(replica, a), 'applied');
  assert.equal(receive(replica, a), 'ignored');
  assert.equal(receive(replica, c), 'resync', 'b did not arrive');
  assert.equal(replica.state!.samples.length, 1, 'nothing of c was applied');
  // The snapshot it asked for holds everything; the late b is then old.
  assert.equal(receive(replica, main.snapshot()), 'applied');
  assert.equal(receive(replica, b), 'ignored');
  assert.deepEqual(replica.state, wire(main.state));
});

test('a main window that loaded again starts numbering anew, and its snapshot is taken', () => {
  const main = mainWindow();
  for (let i = 0; i < 5; i++) main.dispatch({ type: 'events', events: [sample({ name: `r${i}` })] });
  const replica = emptyReplica();
  receive(replica, main.snapshot());
  assert.equal(replica.seq, 5);
  const reloaded = mainWindow();
  assert.equal(receive(replica, reloaded.snapshot()), 'applied');
  assert.equal(replica.seq, 0);
  reloaded.dispatch({ type: 'reset', phase: '', agent: false });
  assert.equal(receive(replica, reloaded.sent[0]), 'applied');
  assert.deepEqual(replica.state, wire(reloaded.state));
});

test('the snapshot carries the selected request only when there is one', () => {
  const main = mainWindow();
  assert.equal('pick' in main.snapshot(), false);
  assert.equal('pick' in main.snapshot(-1), false);
  assert.equal(main.snapshot(3).pick, 3);
});

test('a message survives the copy between windows whole', () => {
  const main = mainWindow();
  main.dispatch({ type: 'reset', phase: '', agent: false });
  main.dispatch({ type: 'events', events: engine() });
  const snapshot = main.publisher.snapshot(main.state);
  assert.deepEqual(structuredClone(snapshot), snapshot);
  assert.deepEqual(wire(snapshot), snapshot, 'nothing in the state is lost as JSON');
  assert.ok(isStateMessage(wire(snapshot)));
  assert.ok(main.sent.every(isStateMessage));
});

test('only well-formed messages and commands are taken from the wire', () => {
  for (const good of [{ type: 'hello' }, { type: 'bye' }, { type: 'start' }, { type: 'stop' }, { type: 'options', options: { onError: 'stop', thinkTime: false } }, { type: 'navigate', index: 0 }, { type: 'attach', pick: -1 }]) assert.equal(isCommand(wire(good)), true, JSON.stringify(good));
  for (const bad of [null, 'start', {}, { type: 'run' }, { type: 'options' }, { type: 'options', options: { onError: 'never', thinkTime: false } }, { type: 'options', options: { onError: 'stop' } }, { type: 'navigate', index: -1 }, { type: 'navigate', index: 'x' }, { type: 'attach' }]) assert.equal(isCommand(bad), false, JSON.stringify(bad));
  for (const bad of [null, {}, { kind: 'snapshot', seq: 0 }, { kind: 'snapshot', seq: 0, state: {} }, { kind: 'actions', seq: 1 }, { kind: 'actions', seq: 'x', actions: [] }, { kind: 'actions', seq: 1, actions: [1] }, { kind: 'other', seq: 1, actions: [] }]) assert.equal(isStateMessage(bad), false, JSON.stringify(bad));
});

// ---- Options and what is kept ------------------------------------------------------------

test('validation continues on error and runs without think time unless chosen otherwise', () => {
  const store = memory();
  assert.deepEqual(readOptions(store), { onError: 'continue', thinkTime: false });
  storeOptions(store, { onError: 'stop', thinkTime: true });
  assert.equal(store.getItem('bt-validate-on-error'), 'stop', 'the key the top bar used before');
  assert.deepEqual(readOptions(store), { onError: 'stop', thinkTime: true });
  assert.equal(onErrorPolicy({ onError: 'stop', thinkTime: false }), 'stopTest');
  assert.equal(onErrorPolicy({ onError: 'continue', thinkTime: false }), 'continue');
});

test('the view follows the newest result and shows the list beside the details by default', () => {
  const store = memory();
  assert.deepEqual(readView(store), { layout: 'side', autoScroll: true, split: { side: 52, stacked: 45 } });
  storeView(store, { layout: 'stacked', autoScroll: false, split: { side: 30, stacked: 60 } });
  assert.deepEqual(readView(store), { layout: 'stacked', autoScroll: false, split: { side: 30, stacked: 60 } });
  store.setItem('bt-validation-view', '{"layout":"diagonal","split":{"side":2,"stacked":"x"}}');
  assert.deepEqual(readView(store), { layout: 'side', autoScroll: true, split: { side: 20, stacked: 45 } });
  store.setItem('bt-validation-view', 'not json');
  assert.equal(readView(store).layout, 'side');
});

test('the detached window is titled after the plan', () => {
  assert.equal(windowTitle('Shop'), 'Validation — Shop');
  assert.equal(windowTitle('  '), 'Validation');
});

// ---- The preview's validation ------------------------------------------------------------

test('the preview validation has transactions, a failure in some, and stops at the first on request', () => {
  const all = validationEvents({ requests: 1000, stopOnError: false, thinkTime: false });
  const requests = all.filter((e): e is Sample => e.type === 'sample' && e.kind === 'request');
  assert.equal(requests.length, 1000);
  assert.ok(requests.some((r) => !r.ok));
  const groups = waterfalls(all.flatMap((e) => e.type === 'sample' ? [e] : e.type === 'flow' ? [{ flow: e.name }] : []));
  assert.ok(groups.some(autoCollapsed) && groups.some((g) => finished(g) && !autoCollapsed(g)) && groups.some((g) => !finished(g)));
  const stopped = validationEvents({ requests: 1000, stopOnError: true, thinkTime: false }).filter((e): e is Sample => e.type === 'sample' && e.kind === 'request');
  assert.equal(stopped.filter((r) => !r.ok).length, 1);
  assert.equal(stopped.at(-1)!.ok, false);
  assert.ok(stopped.length < 100);
});

// ---- Edits of the plan asked for in the detached window ----------------------------------

test('an edit asked for in the detached window is answered by its number', async () => {
  const edits = new PendingEdits();
  const edit = { target: { sourcePath: ['flows', 'main', 'steps', '0'], name: 'home' }, show: 'Assertions' as const };
  const first = edits.ask(edit), second = edits.ask(edit);
  assert.ok(isCommand(wire(first.command)));
  const id = (command: typeof first.command) => (command.type === 'edit' ? command.id : -1);
  assert.notEqual(id(first.command), id(second.command));
  const reply = wire({ kind: 'reply' as const, id: id(second.command), result: { ok: true, message: 'Added' } });
  assert.ok(isReplyMessage(reply));
  assert.equal(isStateMessage(reply), false, 'an answer is no part of the state');
  assert.equal(edits.settle(reply), true);
  assert.deepEqual(await second.answer, { ok: true, message: 'Added' });
  assert.equal(edits.settle(reply), false, 'answered once');
  edits.settle({ kind: 'reply', id: id(first.command), result: { ok: false, message: 'gone' } });
  assert.deepEqual(await first.answer, { ok: false, message: 'gone' });
});

test('an edit that gets no answer fails with a message', async () => {
  const { answer } = new PendingEdits(5).ask({ target: { sourcePath: ['flows'], name: 'x' } });
  const result = await answer;
  assert.equal(result.ok, false);
  assert.match(result.message, /did not answer/);
});

test('malformed edits and answers are not taken', () => {
  for (const bad of [{ type: 'edit' }, { type: 'edit', id: 1 }, { type: 'edit', id: 'a', edit: { target: {} } }, { type: 'edit', id: 1, edit: {} }]) assert.equal(isCommand(bad), false, JSON.stringify(bad));
  for (const bad of [{ kind: 'reply' }, { kind: 'reply', id: 1, result: { ok: 'yes', message: '' } }, { kind: 'reply', id: 1, result: { ok: true } }]) assert.equal(isReplyMessage(bad), false, JSON.stringify(bad));
});
