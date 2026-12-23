import { test } from 'node:test';
import assert from 'node:assert/strict';
import { phases, WaterfallBuilder, waterfalls } from '../src/lib/result-timing.ts';
import { atBottom, autoCollapsed, failed, finished, followAfterScroll, follows, groupStatus, isCollapsed, type Follow } from '../src/lib/validation-list.ts';
import { sseOpening, validationProfiles, applyAction, DetailsCache, emptyReplica, emptyValidation, errorsNotice, FOLLOW, Follower, Host, isCommand, isDetailsMessage, isLight, isReplyMessage, isStateMessage, lightSample, lightState, MAX_DIAGNOSTICS, MAX_LOG_LINES, NO_PICK, onErrorPolicy, PendingEdits, planChangedSince, pickAfter, pickIn, Publisher, readOptions, readView, restoredPick, runOptions, viewportArgument, networkArgument, isOptions, SnapshotGate, statusText, storeOptions, storeView, windowTitle, type Action, type Clock, type PickRef, type StateMessage, type WireCommand } from '../src/lib/validation-state.ts';
import { validationEvents } from '../src/lib/mock-validation.ts';
import type { EngineEvent, Sample } from '../src/lib/backend.ts';

const sample = (fields: Partial<Sample>): Sample => ({ type: 'sample', kind: 'request', name: 'r', ms: 10, startMs: 0, transaction: 'Login', transactionId: 'one', ok: true, status: 200, sent: 0, received: 0, error: null, url: null, requestHeaders: null, responseHeaders: null, responseBody: null, ...fields });
const transaction = (fields: Partial<Sample>): Sample => sample({ kind: 'transaction', name: 'Login', transaction: null, ...fields });
const memory = () => { const map = new Map<string, string>(); return { getItem: (key: string) => map.get(key) ?? null, setItem: (key: string, value: string) => void map.set(key, value) }; };

test('SSE arrivals resolve the exact opening request in full and detached validation lists', () => {
  const first = sample({ url: 'https://example.test/events', sseOpening: 1, requestBody: 'one' });
  const second = { ...first, sseOpening: 2, requestBody: 'two' };
  const arrival = sample({ kind: 'custom', url: first.url, sseSource: 2 });
  for (const rows of [[first, second], [lightSample(first), lightSample(second)]]) {
    const list = [{ flow: 'Feed' }, ...rows, arrival];
    assert.deepEqual(sseOpening(list, arrival.sseSource), { index: 2, row: rows[1] });
    assert.equal(sseOpening(list, 3), null);
    assert.equal(sseOpening(list, undefined), null);
  }
  assert.equal(lightSample(second).requestBody, undefined);
});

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

test('a failed request of the browser fails neither its transaction nor the validation', () => {
  // A page whose image answered 500, in a transaction that passed: only a check fails it.
  const image = sample({ name: 'GET /logo.png', ok: false, status: 500, error: 'status 500', resourceType: 'image' });
  const [page] = waterfalls([image, transaction({ ok: true })]);
  assert.equal(failed(page), false);
  assert.equal(groupStatus(page, false), 'ok');
  const [check] = waterfalls([image, transaction({ ok: false, error: "Timeout 500ms exceeded. waiting for locator('#missing')" })]);
  assert.equal(groupStatus(check, false), 'failed');
  const state = emptyValidation();
  applyAction(state, { type: 'reset', phase: '', agent: false });
  applyAction(state, { type: 'events', events: [image, transaction({ ok: true })] });
  applyAction(state, { type: 'exit', code: 0 });
  assert.deepEqual([state.failed, state.browserFailed], [0, 1]);
  assert.equal(statusText(state), 'Passed · 1 request · 1 failed in the browser');
  // The detached window counts the same from its light rows.
  applyAction(state, { type: 'replace', samples: [lightSample(image), transaction({ ok: true })], logs: [], summary: null, running: false, phase: '', exitCode: 0 });
  assert.deepEqual([state.failed, state.browserFailed], [0, 1]);
  // A protocol request that fails still fails it.
  applyAction(state, { type: 'reset', phase: '', agent: false });
  applyAction(state, { type: 'events', events: [sample({ ok: false, status: 500 })] });
  assert.equal(state.failed, 1);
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

test('diagnostics are kept as the engine wrote them, with their transaction, for the chat; a new run clears them', () => {
  const state = emptyValidation();
  const d = { type: 'diagnostic' as const, severity: 'error' as const, name: 'TypeScript flow', message: 'Error: second\n    at flows/a.ts:5', flowName: 'A', transactionId: 'two', transaction: 'Step' };
  applyAction(state, { type: 'events', events: [transaction({ transactionId: 'one', name: 'Step' }), transaction({ transactionId: 'two', name: 'Step', ok: false }), d] });
  assert.deepEqual(state.diagnostics, [d]);
  applyAction(state, { type: 'events', events: Array.from({ length: MAX_DIAGNOSTICS + 5 }, (_, i) => ({ ...d, message: `m${i}` })) });
  assert.equal(state.diagnostics.length, MAX_DIAGNOSTICS);
  assert.equal(state.diagnostics.at(-1)?.message, `m${MAX_DIAGNOSTICS + 4}`);
  applyAction(state, { type: 'reset', phase: '', agent: false });
  assert.deepEqual(state.diagnostics, []);
  applyAction(state, { type: 'replace', samples: [], diagnostics: [d], logs: [], summary: null, running: false, phase: '', exitCode: 1 });
  assert.deepEqual(state.diagnostics, [d], 'the chat\'s run brings its own');
  assert.deepEqual(lightState(state).diagnostics, [d], 'a detached window has them too');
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
  applyAction(state, { type: 'patch', fields: { planName: 'Shop', planPath: '/p/breaktest.config.ts', notice: 'Fix 2 errors first' } });
  applyAction(state, { type: 'reset', phase: '', agent: false });
  assert.equal(state.notice, '', 'a run that starts clears why the last one did not');
  applyAction(state, { type: 'clear' });
  assert.deepEqual(state.options, { onError: 'stop', thinkTime: true });
  assert.equal(state.planName, 'Shop');
});

// ---- Between the windows -----------------------------------------------------------------

/** What a message is after it crossed between two windows. */
const wire = <T>(message: T): T => JSON.parse(JSON.stringify(message));

/** A clock the test moves: timers run when their time is reached. */
function fakeClock() {
  let now = 0, ids = 0;
  let timers: { at: number; id: number; run: () => void }[] = [];
  return {
    now: () => now,
    after(ms: number, run: () => void) { const timer = { at: now + ms, id: ids++, run }; timers.push(timer); return () => { timers = timers.filter((other) => other !== timer); }; },
    advance(ms: number) {
      const end = now + ms;
      for (;;) {
        const next = timers.filter((timer) => timer.at <= end).sort((a, b) => a.at - b.at || a.id - b.id)[0];
        if (!next) break;
        timers = timers.filter((timer) => timer !== next);
        now = next.at;
        next.run();
      }
      now = end;
    },
  };
}

/** The main window: a state, a publisher, an open session, and the messages it sent. */
function mainWindow(clock: Clock = fakeClock()) {
  const state = emptyValidation();
  const publisher = new Publisher();
  const host = new Host(100);
  host.open();
  const sent: StateMessage[] = [];
  const snapshots: StateMessage[] = [];
  const snapshot = (pick?: number) => wire(publisher.snapshot(host.session!, lightState(state), pick));
  /** Called with each snapshot the gate sends; what it returns is when the snapshot has left. */
  const hooks: { leaving?: (message: StateMessage) => Promise<void> | void } = {};
  const gate = new SnapshotGate(() => { const message = snapshot(); snapshots.push(message); return { seq: message.seq, done: hooks.leaving?.(message) }; }, clock);
  return {
    state, publisher, host, sent, snapshots, gate, snapshot, hooks,
    dispatch(action: Action) { applyAction(state, action); sent.push(wire(publisher.actions(host.session!, [action]))); },
    /** A command from the wire, as App.svelte takes it. */
    command(command: WireCommand, mayJoin = false): string {
      const verdict = host.admit(command, mayJoin);
      if (verdict === 'ignore') return verdict;
      if (verdict === 'join') host.open();
      if (command.type === 'hello') gate.request(command.client, command.have);
      return verdict;
    },
  };
}

/** The detached window: its copy, its follower, and the commands it sent. */
function detachedWindow(clock: Clock = fakeClock(), client = 'window-1') {
  const replica = emptyReplica();
  const commands: WireCommand[] = [];
  const follower = new Follower(replica, (command) => commands.push(wire(command)), clock, client);
  return { replica, commands, follower, hellos: () => commands.filter((command) => command.type === 'hello').length };
}

const request = (index: number): Sample => sample({ name: `request ${index}`, startMs: index * 10, requestHeaders: 'GET / HTTP/1.1\r\nhost: shop\r\n\r\n', responseHeaders: 'HTTP/1.1 200 OK\r\n\r\n', responseBody: 'x'.repeat(2000), requestBody: 'y'.repeat(500), variables: [{ name: 'token', value: 'abc', changed: true }] });

test('a detached window that takes a snapshot and then the actions has the same state as the main window', () => {
  const main = mainWindow();
  main.dispatch({ type: 'patch', fields: { planName: 'Shop', planPath: '/p/plan.ts' } });
  main.dispatch({ type: 'reset', phase: 'Starting…', agent: false });
  main.dispatch({ type: 'events', events: engine().slice(0, 6) });
  // The window opens in the middle of the run.
  const { replica, follower } = detachedWindow();
  assert.equal(follower.take(main.snapshot(2)), 'applied');
  assert.deepEqual(replica.state, lightState(main.state));
  assert.equal(replica.session, main.host.session);
  const from = main.sent.length;
  main.dispatch({ type: 'events', events: engine().slice(6) });
  main.dispatch({ type: 'exit', code: 1 });
  main.dispatch({ type: 'patch', fields: { options: { onError: 'stop', thinkTime: true } } });
  main.dispatch({ type: 'reset', phase: 'Starting…', agent: false });
  for (const message of main.sent.slice(from)) assert.equal(follower.take(message), 'applied');
  assert.deepEqual(replica.state, lightState(main.state));
  assert.equal(replica.state!.run, 2);
  assert.deepEqual(replica.state!.options, { onError: 'stop', thinkTime: true });
});

test('a message that arrives twice is ignored; one that arrives early waits for the one before it', () => {
  const clock = fakeClock();
  const main = mainWindow(clock);
  main.dispatch({ type: 'reset', phase: '', agent: false });
  const { replica, follower, hellos } = detachedWindow(clock);
  follower.take(main.snapshot());
  for (const name of ['a', 'b', 'c', 'd']) main.dispatch({ type: 'events', events: [sample({ name })] });
  const [a, b, c, d] = main.sent.slice(-4);
  assert.equal(follower.take(a), 'applied');
  assert.equal(follower.take(a), 'ignored');
  // The desktop shell may deliver them out of order.
  assert.equal(follower.take(d), 'buffered');
  assert.equal(follower.take(c), 'buffered');
  assert.equal(replica.state!.samples.length, 1, 'nothing of c or d was applied before b');
  assert.equal(follower.take(b), 'applied');
  assert.equal(follower.waiting, 0);
  assert.deepEqual(replica.state, lightState(main.state));
  clock.advance(60_000);
  assert.equal(hellos(), 0, 'what came late was no reason to ask for a snapshot');
});

test('only a message that stays missing asks for a snapshot, and then less and less often', () => {
  const clock = fakeClock();
  const main = mainWindow(clock);
  const { replica, follower, commands, hellos } = detachedWindow(clock);
  follower.take(main.snapshot());
  for (const name of ['a', 'b', 'c']) main.dispatch({ type: 'events', events: [sample({ name })] });
  const [a, , c] = main.sent.slice(-3);
  follower.take(a);
  assert.equal(follower.take(c), 'buffered', 'b did not arrive');
  clock.advance(FOLLOW.gapWait - 1);
  assert.equal(hellos(), 0, 'it may still come');
  clock.advance(1);
  assert.equal(hellos(), 1);
  assert.deepEqual(commands.at(-1), { type: 'hello', client: 'window-1', have: 1, session: 100 });
  // No answer: again after 1 s, 2 s, 4 s, 8 s, and from then every 8 s.
  clock.advance(1000 + 2000 + 4000 + 8000);
  assert.equal(hellos(), 5);
  clock.advance(16_000);
  assert.equal(hellos(), 7);
  // The snapshot holds everything; the late c is then old, and nothing more is asked.
  assert.equal(follower.take(main.snapshot()), 'applied');
  assert.equal(follower.take(c), 'ignored');
  assert.deepEqual(replica.state, lightState(main.state));
  clock.advance(60_000);
  assert.equal(hellos(), 7);
});

test('a window that joins a large run gets one snapshot, though the actions overtake it', () => {
  // The storm: the snapshot is large and slow, the small action messages sent after it
  // arrive first. Each of them used to ask for another snapshot.
  const clock = fakeClock();
  const main = mainWindow(clock);
  main.dispatch({ type: 'reset', phase: '', agent: false });
  for (let i = 0; i < 3000; i += 100) main.dispatch({ type: 'events', events: Array.from({ length: 100 }, (_, n) => request(i + n)) });
  const window = detachedWindow(clock);
  const toMain = () => { for (const command of window.commands.splice(0)) main.command(command); };
  window.follower.start();
  toMain();
  assert.equal(main.snapshots.length, 1);
  // The run goes on: 50 flushes, 40 ms apart, reach the window before the snapshot does.
  const from = main.sent.length;
  for (let i = 0; i < 50; i++) {
    main.dispatch({ type: 'events', events: [request(3000 + i)] });
    assert.equal(window.follower.take(main.sent.at(-1)!), 'buffered');
    clock.advance(40);
    toMain();
  }
  assert.equal(window.follower.hellos, 2, 'the hello, and one more after a second without an answer');
  assert.equal(main.snapshots.length, 1, 'the snapshot is on its way: asking again sends no other');
  assert.equal(window.follower.take(main.snapshots[0]), 'applied');
  assert.equal(window.follower.waiting, 0);
  assert.deepEqual(window.replica.state, lightState(main.state));
  assert.equal(window.replica.seq, main.sent.at(-1)!.seq);
  assert.equal(main.sent.length - from, 50);
  clock.advance(60_000);
  toMain();
  assert.equal(window.follower.hellos, 2);
  assert.equal(main.snapshots.length, 1);
});

test('a snapshot older than the copy is not taken', () => {
  const main = mainWindow();
  main.dispatch({ type: 'reset', phase: '', agent: false });
  const { replica, follower } = detachedWindow();
  follower.take(main.snapshot());
  const old = main.snapshot();
  main.dispatch({ type: 'events', events: [sample({ name: 'a' })] });
  main.dispatch({ type: 'events', events: [sample({ name: 'b' })] });
  for (const message of main.sent.slice(-2)) follower.take(message);
  assert.equal(follower.take(old), 'ignored', 'it would take the two requests away again');
  assert.equal(replica.state!.samples.length, 2);
  assert.equal(replica.seq, 3);
});

test('the messages that wait are bounded; what was dropped is asked for again', () => {
  const clock = fakeClock();
  const main = mainWindow(clock);
  const { replica, follower, hellos } = detachedWindow(clock);
  follower.start();
  const snapshot = main.snapshot();
  for (let i = 0; i < FOLLOW.maxBuffered + 40; i++) {
    main.dispatch({ type: 'events', events: [sample({ name: `r${i}` })] });
    follower.take(main.sent.at(-1)!);
  }
  assert.equal(follower.waiting, FOLLOW.maxBuffered);
  const asked = hellos();
  assert.equal(follower.take(snapshot), 'applied');
  assert.equal(replica.state!.samples.length, 0, 'the first 40 are gone: the rest cannot be applied');
  clock.advance(2000);
  assert.equal(hellos(), asked + 1);
  assert.equal(follower.take(main.snapshot()), 'applied');
  assert.deepEqual(replica.state, lightState(main.state));
  assert.equal(follower.waiting, 0);
});

test('a main window that loaded again has a newer session, and its snapshot is taken', () => {
  const main = mainWindow();
  for (let i = 0; i < 5; i++) main.dispatch({ type: 'events', events: [sample({ name: `r${i}` })] });
  const { replica, follower } = detachedWindow();
  follower.take(main.snapshot());
  assert.equal(replica.seq, 5);
  const reloaded = mainWindow();
  reloaded.host.close();
  reloaded.host.open();
  assert.ok(reloaded.host.session! > main.host.session!);
  assert.equal(follower.take(reloaded.snapshot()), 'applied', 'its numbers start anew');
  assert.equal(replica.seq, 0);
  reloaded.dispatch({ type: 'reset', phase: '', agent: false });
  assert.equal(follower.take(reloaded.sent[0]), 'applied');
  assert.deepEqual(replica.state, lightState(reloaded.state));
  main.dispatch({ type: 'events', events: [sample({ name: 'late' })] });
  assert.equal(follower.take(main.sent.at(-1)!), 'ignored', 'of the session before');
  assert.equal(follower.take(main.snapshot()), 'ignored');
});

test('the main window sends one snapshot at a time, and never two within a second', async () => {
  const clock = fakeClock();
  const main = mainWindow(clock);
  // Ten windows (or one that asks ten times under ten names) at once.
  for (let i = 0; i < 10; i++) main.gate.request(`w${i}`, -1);
  assert.equal(main.snapshots.length, 1);
  clock.advance(999);
  assert.equal(main.snapshots.length, 1);
  clock.advance(1);
  assert.equal(main.snapshots.length, 2, 'those that asked after the first share the second');
  clock.advance(10_000);
  assert.equal(main.snapshots.length, 2);
  // A snapshot that is still leaving (the desktop shell's emit takes its time): none beside it.
  let left = () => {};
  main.hooks.leaving = () => new Promise<void>((resolve) => { left = resolve; });
  main.gate.request('a', -1);
  assert.equal(main.snapshots.length, 3);
  for (let i = 0; i < 5; i++) { clock.advance(700); main.gate.request(`b${i}`, -1); }
  assert.equal(main.snapshots.length, 3, 'not while one is on its way');
  left();
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(main.snapshots.length, 4, 'one for all that asked meanwhile');
  assert.equal(main.gate.sent, 4);
});

test('a window that asks again for the snapshot on its way to it is not sent another; one that has it and lost messages is', () => {
  const clock = fakeClock();
  const main = mainWindow(clock);
  for (let i = 0; i < 3; i++) main.dispatch({ type: 'events', events: [sample({ name: `r${i}` })] });
  main.gate.request('w', -1);
  assert.equal(main.snapshots.at(-1)!.seq, 3);
  clock.advance(1000);
  main.gate.request('w', -1);
  clock.advance(1000);
  assert.equal(main.snapshots.length, 1, 'its retry: what it lacks is in the snapshot it was sent');
  // It has that snapshot (and more) and still asks: messages were lost.
  main.gate.request('w', 5);
  assert.equal(main.snapshots.length, 2);
  // A snapshot that never arrived is sent again once it had its time.
  clock.advance(2500);
  main.gate.request('w', -1);
  assert.equal(main.snapshots.length, 3);
  // The same name after the session ended is a new window.
  main.gate.reset();
  clock.advance(1000);
  main.gate.request('w', -1);
  assert.equal(main.snapshots.length, 4);
});

test('a hello that arrives after Attach does not detach again', () => {
  const clock = fakeClock();
  const main = mainWindow(clock);
  const window = detachedWindow(clock);
  window.follower.start();
  const hello = window.commands[0];
  assert.equal(main.command(hello), 'take');
  window.follower.take(main.snapshots[0]);
  // A hello is on its way (a retry, or lost messages) when the user attaches.
  main.dispatch({ type: 'events', events: [sample({ name: 'a' })] });
  main.dispatch({ type: 'events', events: [sample({ name: 'b' })] });
  window.follower.take(main.sent.at(-1)!);
  clock.advance(FOLLOW.gapWait);
  const stray = window.commands.at(-1)!;
  assert.equal(stray.type, 'hello');
  window.follower.send({ type: 'attach', pick: -1, run: 0 });
  window.follower.stop();
  assert.equal(main.command(window.commands.at(-1)!), 'take');
  main.host.close();
  assert.equal(main.command(stray), 'ignore', 'the window was closed: its hello opens nothing');
  assert.equal(main.command(hello), 'ignore');
  assert.equal(main.host.session, null);
  // The window that went asks for nothing more and takes nothing more.
  const sent = window.commands.length;
  clock.advance(60_000);
  window.follower.send({ type: 'start' });
  assert.equal(window.commands.length, sent);
  assert.equal(window.follower.take(main.snapshots[0]), 'ignored');
});

test('commands of a session before the one that is open are not taken', () => {
  const main = mainWindow();
  const first = main.host.session!;
  main.host.close();
  const second = main.host.open();
  assert.notEqual(second, first);
  assert.equal(main.host.open(), second, 'an open session stays');
  for (const type of ['attach', 'bye', 'start', 'stop'] as const) {
    const command = type === 'attach' ? { type, pick: 0, run: 1 } : { type };
    assert.equal(main.host.admit({ ...command, session: first }), 'ignore', type);
    assert.equal(main.host.admit({ ...command, session: null }), 'ignore', type);
    assert.equal(main.host.admit({ ...command, session: second }), 'take', type);
  }
  // A hello is how a window learns the session: taken while one is open.
  assert.equal(main.host.admit({ type: 'hello', client: 'w', have: -1, session: null }), 'take');
  assert.equal(main.host.admit({ type: 'hello', client: 'w', have: 4, session: first }), 'take');
  // The preview's second tab is opened by hand: only its first hello may open a session.
  main.host.close();
  assert.equal(main.host.admit({ type: 'hello', client: 'w', have: -1, session: null }), 'ignore');
  assert.equal(main.host.admit({ type: 'hello', client: 'w', have: -1, session: null }, true), 'join');
  assert.equal(main.host.admit({ type: 'hello', client: 'w', have: 4, session: second }, true), 'ignore');
  assert.equal(main.host.admit({ type: 'start', session: null }, true), 'ignore');
  assert.ok(new Host().open() > 1_000_000, 'numbered from the time: a main window loaded again does not reuse one');
});

test('the detached window says hello until it has a snapshot, less and less often', () => {
  const clock = fakeClock();
  const { follower, hellos, commands } = detachedWindow(clock);
  follower.start();
  follower.start();
  assert.equal(hellos(), 1);
  assert.deepEqual(commands[0], { type: 'hello', client: 'window-1', have: -1, session: null });
  clock.advance(1000 + 2000 + 4000);
  assert.equal(hellos(), 4);
  clock.advance(60_000);
  assert.equal(hellos(), 4 + 7, 'every 8 s, not every second');
  const main = mainWindow(clock);
  follower.take(main.snapshot());
  clock.advance(60_000);
  assert.equal(hellos(), 11);
});

// ---- Light rows, and details on demand ---------------------------------------------------

test('what crosses has the rows of the list, not what was sent and received', () => {
  const full = validationEvents({ requests: 40, stopOnError: false, thinkTime: false });
  const main = mainWindow();
  main.dispatch({ type: 'reset', phase: '', agent: false });
  main.dispatch({ type: 'events', events: full });
  for (const text of [JSON.stringify(main.snapshot()), JSON.stringify(main.sent)]) {
    for (const heavy of ['responseBody', 'requestBody', 'requestHeaders', 'responseHeaders', 'variables', 'url', 'destination']) assert.equal(text.includes(heavy), false, heavy);
  }
  // The list draws the same from the rows as from the results themselves.
  const rows = main.snapshot().state.samples;
  const whole = waterfalls(main.state.samples), light = waterfalls(rows);
  assert.deepEqual(light.map((g) => [g.id, g.name, g.flow, g.requests.length, g.timed, g.start, g.span]), whole.map((g) => [g.id, g.name, g.flow, g.requests.length, g.timed, g.start, g.span]));
  assert.deepEqual(light.map(autoCollapsed), whole.map(autoCollapsed));
  const near = (parts: { key: string; ms: number }[]) => parts.map((part) => [part.key, Math.round(part.ms * 1000) / 1000]);
  main.state.samples.forEach((item, index) => {
    const row = rows[index];
    if ('flow' in item || 'flow' in row) { assert.deepEqual(row, item); return; }
    assert.ok(isLight(row));
    assert.deepEqual([row.name, row.ok, row.status, row.kind], [item.name, item.ok, item.status, item.kind]);
    assert.deepEqual(near(phases(row)), near(phases(item)));
  });
  // Timing without a wait of its own is worked out from the time to the first byte, as before.
  const old = sample({ ms: 30, responseStats: { dnsMs: 2, connectionMs: 3, sslMs: 4, source: null, destination: null, tlsVersion: null, reused: false, ttfbMs: 20, receiveMs: 10, totalMs: 30, encodedBytes: 1, decodedBytes: 1, compression: null } });
  assert.deepEqual(near(phases(lightSample(old))), near(phases(old)));
  const row = lightSample(old);
  assert.equal(lightSample(row), row, 'a row stays a row');
  // A browser transaction's screenshot stays in the main window, as a request's body does.
  const shot = { mimeType: 'image/jpeg', width: 1280, height: 720, size: 3, base64: 'AAAA' };
  const browsed = { ...sample({ kind: 'transaction', name: 'Checkout', transaction: null }), screenshot: shot } as Sample;
  assert.equal(JSON.stringify(lightSample(browsed)).includes('screenshot'), false);
});

test('a snapshot of 5,000 requests with bodies is small, and is plain data', () => {
  const events = validationEvents({ requests: 5000, stopOnError: false, thinkTime: false });
  // Each request with what a real one carries: headers, a 20 kB response, variables.
  const heavy = events.map((event) => event.type === 'sample' && event.kind === 'request' ? { ...event, name: `GET /api/catalogue/products/${event.name}`, responseBody: 'x'.repeat(20_000), requestBody: 'y'.repeat(1_000), transaction: event.transaction && `Browse the catalogue: ${event.transaction}` } : event);
  const main = mainWindow();
  main.dispatch({ type: 'reset', phase: '', agent: false });
  main.dispatch({ type: 'events', events: heavy });
  assert.equal(main.state.requests, 5000);
  const snapshot = main.publisher.snapshot(main.host.session!, lightState(main.state));
  const bytes = JSON.stringify(snapshot).length;
  const whole = JSON.stringify(main.state).length;
  console.log(`snapshot of 5,000 requests (${main.state.samples.length} rows): ${(bytes / 1e6).toFixed(2)} MB as JSON, ${(bytes / main.state.samples.length).toFixed(0)} bytes a row; with bodies it was ${(whole / 1e6).toFixed(0)} MB`);
  assert.ok(bytes < 2_000_000, `${bytes} bytes`);
  assert.ok(whole > 50 * bytes);
  assert.deepEqual(structuredClone(snapshot), snapshot);
  assert.deepEqual(wire(snapshot), snapshot, 'nothing in it is lost as JSON');
  assert.ok(isStateMessage(wire(snapshot)));
  assert.ok(main.sent.every(isStateMessage));
});

test('a run reported whole crosses as rows too', () => {
  const main = mainWindow();
  const { replica, follower } = detachedWindow();
  follower.take(main.snapshot());
  main.dispatch({ type: 'replace', samples: [{ flow: 'main' }, request(1), request(2)], logs: ['a'], summary: null, running: false, phase: 'Validation from chat finished', exitCode: 0 });
  assert.equal(JSON.stringify(main.sent.at(-1)).includes('responseBody'), false);
  assert.equal(follower.take(main.sent.at(-1)!), 'applied');
  assert.deepEqual(replica.state, lightState(main.state));
  assert.deepEqual([replica.state!.requests, replica.state!.run, replica.state!.agent], [2, 1, true]);
});

test('the details of a result are asked for once, kept, and asked for again when they do not come', () => {
  let now = 0;
  const cache = new DetailsCache(3, 1500, () => now);
  const full = request(7), row = lightSample(full);
  assert.equal(cache.get(1, 7, row), undefined);
  const command = cache.ask(1, 7);
  assert.deepEqual(command, { type: 'details', run: 1, index: 7 });
  assert.ok(isCommand(wire({ ...command, session: 100 })));
  assert.equal(cache.ask(1, 7), null, 'asked a moment ago');
  now = 1500;
  assert.deepEqual(cache.ask(1, 7), command, 'no answer: asked again');
  const answer = wire({ kind: 'details' as const, run: 1, index: 7, sample: full });
  assert.ok(isDetailsMessage(answer));
  assert.equal(isStateMessage(answer), false);
  assert.equal(cache.take(answer), true);
  assert.deepEqual(cache.get(1, 7, row), full);
  assert.equal(cache.get(1, 7, row)!.responseBody!.length, 2000);
  // Another run, or another result at that place (the run was reported anew): not these.
  assert.equal(cache.get(2, 7, row), undefined);
  assert.equal(cache.get(1, 7, lightSample(request(8))), undefined);
  assert.equal(cache.get(1, 7, row), undefined, 'and they are dropped, to be asked for again');
  // The main window has no such result (another run by now): nothing is kept.
  assert.equal(cache.take({ kind: 'details', run: 1, index: 9, sample: null }), false);
  assert.ok(isDetailsMessage({ kind: 'details', run: 1, index: 9, sample: null }));
  // Only the last few are kept.
  for (let i = 0; i < 10; i++) cache.take({ kind: 'details', run: 1, index: i, sample: request(i) });
  assert.equal(cache.size, 3);
  assert.equal(cache.get(1, 0, lightSample(request(0))), undefined);
  assert.ok(cache.get(1, 9, lightSample(request(9))));
  for (const bad of [null, {}, { kind: 'details', run: 1, index: 0 }, { kind: 'details', run: 'x', index: 0, sample: null }, { kind: 'details', run: 1, index: 0, sample: 'text' }]) assert.equal(isDetailsMessage(bad), false, JSON.stringify(bad));
});

// ---- The notice and the selection --------------------------------------------------------

test('why nothing started shows beside how the results went, and goes with the errors', () => {
  const state = emptyValidation();
  assert.equal(statusText(state), '');
  applyAction(state, { type: 'reset', phase: '', agent: false });
  applyAction(state, { type: 'events', events: [sample({ name: 'a' }), sample({ name: 'b', ok: false })] });
  assert.equal(statusText(state), 'Running · 2 requests · 1 failed');
  applyAction(state, { type: 'exit', code: 1 });
  applyAction(state, { type: 'patch', fields: { notice: errorsNotice(2) } });
  assert.equal(state.notice, 'Fix 2 errors first');
  assert.equal(statusText(state), 'Failed · 2 requests · 1 failed', 'the results still say how they went');
  assert.equal(errorsNotice(1), 'Fix 1 error first');
  assert.equal(errorsNotice(0), '', 'no errors left: nothing to say');
  applyAction(state, { type: 'patch', fields: { notice: errorsNotice(0) } });
  assert.equal(state.notice, '');
  applyAction(state, { type: 'patch', fields: { notice: 'The plan could not be saved' } });
  applyAction(state, { type: 'reset', phase: '', agent: false });
  assert.equal(state.notice, '', 'a run that starts takes it away');
  applyAction(state, { type: 'events', events: [sample({ name: 'a' })] });
  applyAction(state, { type: 'exit', code: 0 });
  assert.equal(statusText(state), 'Passed · 1 request');
});

test('results of a plan edited since the run say so, until the next run', () => {
  const state = emptyValidation();
  assert.equal(planChangedSince(state, 3, 4), false, 'no results: nothing to be stale');
  applyAction(state, { type: 'reset', phase: '', agent: false });
  applyAction(state, { type: 'events', events: [sample({ name: 'a' })] });
  assert.equal(planChangedSince(state, 4, 4), false);
  assert.equal(planChangedSince(state, 4, 5), true);
  applyAction(state, { type: 'patch', fields: { stale: true } });
  applyAction(state, { type: 'exit', code: 0 });
  assert.equal(state.stale, true, 'the end of the run does not make its results current');
  assert.equal(statusText(state), 'Passed · 1 request', 'and they still say how they went');
  // It crosses to the detached window with the rest of the state.
  assert.equal(lightState(state).stale, true);
  applyAction(state, { type: 'reset', phase: '', agent: false });
  assert.equal(state.stale, false, 'the next run is of the plan as it is');
  applyAction(state, { type: 'patch', fields: { stale: true } });
  applyAction(state, { type: 'clear' });
  assert.equal(state.stale, false);
  // A run reported whole: the same run growing stays stale, another one is not.
  const report = (samples: Sample[]): Action => ({ type: 'replace', samples, logs: [], summary: null, running: true, phase: '', exitCode: null });
  applyAction(state, report([sample({})]));
  applyAction(state, { type: 'patch', fields: { stale: true } });
  applyAction(state, report([sample({}), sample({})]));
  assert.equal(state.stale, true);
  applyAction(state, report([sample({})]));
  assert.equal(state.stale, false);
});

test('the selection is of its run: a new run, or none, has nothing selected', () => {
  const state = emptyValidation();
  const act = (pick: PickRef, action: Action) => { const run = state.run; applyAction(state, action); return pickAfter(pick, action, run, state.run); };
  applyAction(state, { type: 'reset', phase: '', agent: false });
  applyAction(state, { type: 'events', events: [{ type: 'flow', name: 'main' }, sample({ name: 'a' }), sample({ name: 'b' })] });
  let pick: PickRef = { run: state.run, index: 2 };
  assert.equal(pickIn(state, pick), 2);
  assert.equal(pickIn(state, { run: state.run, index: 0 }), -1, 'a flow line is no request');
  assert.equal(pickIn(state, { run: state.run, index: 3 }), -1);
  assert.equal(pickIn(state, NO_PICK), -1);
  pick = act(pick, { type: 'events', events: [sample({ name: 'c' })] });
  pick = act(pick, { type: 'exit', code: 0 });
  pick = act(pick, { type: 'patch', fields: { planName: 'Shop' } });
  assert.equal(pickIn(state, pick), 2, 'the run goes on and ends: the selection stays');
  // Clear, then a new run: it is run 1 again, and its third result is another request.
  pick = act(pick, { type: 'clear' });
  assert.deepEqual(pick, NO_PICK);
  act(pick, { type: 'reset', phase: '', agent: false });
  applyAction(state, { type: 'events', events: [{ type: 'flow', name: 'main' }, sample({ name: 'x' }), sample({ name: 'y' })] });
  assert.equal(state.run, 1);
  assert.equal(pickIn(state, pick), -1);
  assert.deepEqual(act({ run: 1, index: 2 }, { type: 'reset', phase: '', agent: false }), NO_PICK);
  assert.equal(pickIn(state, { run: 1, index: 2 }), -1, 'of the run before');
  // A run reported whole anew is another run.
  applyAction(state, { type: 'events', events: [sample({ name: 'a' }), sample({ name: 'b' })] });
  assert.deepEqual(act({ run: state.run, index: 1 }, { type: 'replace', samples: [sample({})], logs: [], summary: null, running: true, phase: '', exitCode: null }), NO_PICK);
});

test('a selection is restored only where nothing is selected, and stays the same result in a newer copy', () => {
  const items = [{ flow: 'main' }, sample({ name: 'a' }), sample({ name: 'b' })];
  assert.equal(restoredPick(2, -1, items), 2);
  assert.equal(restoredPick(2, 1, items), -1, 'the user selected another meanwhile');
  assert.equal(restoredPick(-1, -1, items), -1);
  assert.equal(restoredPick(5, -1, items), -1, 'not there');
  assert.equal(restoredPick(0, -1, items), -1, 'a flow line');
  // The detached window's copy is replaced by a newer snapshot: the place names the same result.
  const main = mainWindow();
  main.dispatch({ type: 'reset', phase: '', agent: false });
  main.dispatch({ type: 'events', events: [{ type: 'flow', name: 'main' }, sample({ name: 'a' }), sample({ name: 'b' })] });
  const { replica, follower } = detachedWindow();
  follower.take(main.snapshot(2));
  const before = replica.state!.samples[2];
  main.dispatch({ type: 'events', events: [sample({ name: 'c' })] });
  main.dispatch({ type: 'events', events: [sample({ name: 'd' })] });
  follower.take(main.sent.at(-1)!);
  follower.take(main.snapshot());
  const after = replica.state!.samples[2];
  assert.notEqual(after, before, 'another object');
  assert.deepEqual(after, before);
  assert.equal(pickIn(replica.state!, { run: replica.state!.run, index: 2 }), 2);
  assert.equal(replica.state!.samples.indexOf(before), -1, 'which is why the selection is kept by place, not by object');
});

test('the snapshot carries the selected request only when there is one', () => {
  const main = mainWindow();
  assert.equal('pick' in main.snapshot(), false);
  assert.equal('pick' in main.snapshot(-1), false);
  assert.equal(main.snapshot(3).pick, 3);
});

test('only well-formed messages and commands are taken from the wire', () => {
  const session = 100;
  for (const good of [{ type: 'hello', client: 'w', have: -1, session: null }, { type: 'hello', client: 'w', have: 12, session }, { type: 'bye', session }, { type: 'start', session }, { type: 'stop', session }, { type: 'options', options: { onError: 'stop', thinkTime: false, headed: true }, session }, { type: 'pause', session }, { type: 'resume', session }, { type: 'navigate', index: 0, session }, { type: 'attach', pick: -1, run: 0, session }, { type: 'details', run: 1, index: 3, session }]) assert.equal(isCommand(wire(good)), true, JSON.stringify(good));
  for (const bad of [null, 'start', {}, { type: 'start' }, { type: 'start', session: 'x' }, { type: 'hello', session }, { type: 'hello', client: 'w', session }, { type: 'run', session }, { type: 'options', session }, { type: 'options', options: { onError: 'never', thinkTime: false, headed: false }, session }, { type: 'options', options: { onError: 'stop' }, session }, { type: 'options', options: { onError: 'stop', thinkTime: false }, session }, { type: 'options', options: { onError: 'stop', thinkTime: false, headed: 'yes' }, session }, { type: 'pause' }, { type: 'navigate', index: -1, session }, { type: 'navigate', index: 'x', session }, { type: 'attach', session }, { type: 'attach', pick: 1, session }, { type: 'details', run: 1, index: -1, session }, { type: 'details', index: 1, session }]) assert.equal(isCommand(bad), false, JSON.stringify(bad));
  for (const bad of [null, {}, { kind: 'snapshot', seq: 0, session }, { kind: 'snapshot', seq: 0, session, state: {} }, { kind: 'snapshot', seq: 0, state: emptyValidation() }, { kind: 'actions', seq: 1, session }, { kind: 'actions', seq: 'x', session, actions: [] }, { kind: 'actions', seq: 1, session, actions: [1] }, { kind: 'actions', seq: 1, actions: [] }, { kind: 'other', seq: 1, session, actions: [] }]) assert.equal(isStateMessage(bad), false, JSON.stringify(bad));
});

// ---- Options and what is kept ------------------------------------------------------------

test('validation continues on error and runs without think time and headless unless chosen otherwise', () => {
  const store = memory();
  assert.deepEqual(readOptions(store), { onError: 'continue', thinkTime: false, headed: false, viewport: '', filmstrip: false, network: '' });
  storeOptions(store, { onError: 'stop', thinkTime: true, headed: true, viewport: '' });
  assert.equal(store.getItem('bt-validate-on-error'), 'stop', 'the key the top bar used before');
  assert.equal(store.getItem('bt-validate-headed'), 'on');
  assert.deepEqual(readOptions(store), { onError: 'stop', thinkTime: true, headed: true, viewport: '', filmstrip: false, network: '' });
  storeOptions(store, { onError: 'stop', thinkTime: true, headed: false, viewport: '' });
  assert.equal(readOptions(store).headed, false);
  assert.equal(emptyValidation().options.headed, false, 'a new window is headless');
  assert.equal(onErrorPolicy({ onError: 'stop', thinkTime: false, headed: false, viewport: '' }), 'stop');
  assert.equal(onErrorPolicy({ onError: 'continue', thinkTime: false, headed: false, viewport: '' }), 'continue');
});

test('the page size picker is kept, defaults to as configured and becomes --viewport of a validation only', () => {
  const store = memory();
  assert.equal(readOptions(store).viewport, '', 'as configured');
  assert.equal(emptyValidation().options.viewport, '');
  storeOptions(store, { onError: 'continue', thinkTime: false, headed: false, viewport: '390x844' });
  assert.equal(store.getItem('bt-validate-viewport'), '390x844');
  assert.equal(readOptions(store).viewport, '390x844');
  assert.equal(viewportArgument(readOptions(store)), '390x844');
  // Written as people type it, it is the engine's spelling; a broken value is as configured.
  storeOptions(store, { onError: 'continue', thinkTime: false, headed: false, viewport: '1366×768' });
  assert.equal(readOptions(store).viewport, '1366x768');
  store.setItem('bt-validate-viewport', '0x10');
  assert.equal(readOptions(store).viewport, '');
  assert.equal(viewportArgument({ onError: 'continue', thinkTime: false, headed: false, viewport: '' }), null);
  storeOptions(store, { onError: 'continue', thinkTime: false, headed: false, viewport: '' });
  assert.equal(store.getItem('bt-validate-viewport'), '');
  // The options command carries it; a malformed size is refused on the wire.
  const session = 1;
  assert.equal(isCommand({ type: 'options', options: { onError: 'stop', thinkTime: false, headed: true, viewport: '390x844' }, session }), true);
  assert.equal(isCommand({ type: 'options', options: { onError: 'stop', thinkTime: false, headed: true, viewport: 'big' }, session }), false);
  // The run shown says the size it ran at, and a later run without one does not.
  const state = emptyValidation();
  applyAction(state, { type: 'reset', phase: '', agent: false, viewport: '390x844' });
  assert.equal(state.viewport, '390x844');
  applyAction(state, { type: 'reset', phase: '', agent: false });
  assert.equal(state.viewport, '');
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

test('the preview validation has transactions, a failure in some, and can stop each flow at its first failure', () => {
  const all = validationEvents({ requests: 1000, stopOnError: false, thinkTime: false });
  const requests = all.filter((e): e is Sample => e.type === 'sample' && e.kind === 'request');
  assert.equal(requests.length, 1000);
  assert.ok(requests.some((r) => !r.ok));
  const groups = waterfalls(all.flatMap((e) => e.type === 'sample' ? [e] : e.type === 'flow' ? [{ flow: e.name }] : []));
  assert.ok(groups.some(autoCollapsed) && groups.some((g) => finished(g) && !autoCollapsed(g)) && groups.some((g) => !finished(g)));
  const stopped = validationEvents({ requests: 1000, stopOnError: true, thinkTime: false });
  const outcomes: boolean[][] = [];
  for (const event of stopped) {
    if (event.type === 'flow') outcomes.push([]);
    if (event.type === 'sample' && event.kind === 'request') outcomes.at(-1)!.push(event.ok);
  }
  assert.equal(outcomes.length, 2);
  for (const flow of outcomes) {
    assert.ok(flow.slice(0, -1).every(ok => ok));
    assert.equal(flow.at(-1), false);
  }
});

// ---- Edits of the plan asked for in the detached window ----------------------------------

test('an edit asked for in the detached window is answered by its number', async () => {
  const edits = new PendingEdits();
  const edit = { target: { sourcePath: ['flows', 'main', 'steps', '0'], name: 'home' }, show: 'Assertions' as const };
  const first = edits.ask(edit), second = edits.ask(edit);
  assert.ok(isCommand(wire({ ...first.command, session: 100 })));
  assert.equal(isCommand(wire(first.command)), false, 'a command on the wire says its session');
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
  for (const bad of [{ type: 'edit', session: 1 }, { type: 'edit', id: 1, session: 1 }, { type: 'edit', id: 'a', edit: { target: {} }, session: 1 }, { type: 'edit', id: 1, edit: {}, session: 1 }]) assert.equal(isCommand(bad), false, JSON.stringify(bad));
  for (const bad of [{ kind: 'reply' }, { kind: 'reply', id: 1, result: { ok: 'yes', message: '' } }, { kind: 'reply', id: 1, result: { ok: true } }]) assert.equal(isReplyMessage(bad), false, JSON.stringify(bad));
});

test("a validation the user stopped reads as stopped, not passed", async () => {
  const { emptyValidation, applyAction, statusText } = await import("../src/lib/validation-state.ts");
  const s = emptyValidation();
  applyAction(s, { type: "reset", agent: false, phase: "validate" } as any);
  applyAction(s, { type: "patch", fields: { stopping: true } });
  applyAction(s, { type: "exit", code: 0 } as any);
  assert.equal(s.stopped, true);
  assert.match(statusText(s), /^Stopped/);
});

test('response difference reaches detached rows without sending their response text', () => {
  const state = emptyValidation();
  applyAction(state, {type:'reset', phase:'start', agent:false});
  applyAction(state, {type:'events', events:[sample({responseBody:'private body'})]});
  applyAction(state, {type:'responseDiff', run:state.run, values:[[0, 25]]});
  const row = lightState(state).samples[0] as Sample;
  assert.equal(row.responseDiff, 25);
  assert.equal(row.responseBody, undefined);
  applyAction(state, {type:'responseDiff', run:state.run-1, values:[[0, 100]]});
  assert.equal((state.samples[0] as Sample).responseDiff, 25);
});

test('a validation without a browser flow runs without the browser options, which stay chosen for the next one', () => {
  const chosen = { onError: 'stop' as const, thinkTime: true, headed: true, viewport: '1280x720' };
  assert.deepEqual(runOptions(chosen, true), chosen, 'a browser flow gets them as chosen');
  const plain = runOptions(chosen, false);
  assert.deepEqual(plain, { onError: 'stop', thinkTime: true, headed: false, viewport: '', filmstrip: false, network: '' });
  assert.equal(viewportArgument(plain), null, 'no --viewport');
  assert.deepEqual(chosen, { onError: 'stop', thinkTime: true, headed: true, viewport: '1280x720' }, 'the choice itself is kept');
  // The view learns whether its target drives a browser from the main window, as other fields.
  const state = emptyValidation();
  assert.equal(state.browser, true, 'shown until known');
  applyAction(state, { type: 'patch', fields: { browser: false } });
  assert.equal(state.browser, false);
});

test('the network picker is kept, defaults to as configured and becomes --network of a validation only', () => {
  const store = memory();
  assert.equal(readOptions(store).network, '', 'as configured');
  assert.equal(networkArgument(readOptions(store)), null);
  storeOptions(store, { onError: 'continue', thinkTime: false, headed: false, viewport: '', network: 'slow4g' });
  assert.equal(store.getItem('bt-validate-network'), 'slow4g');
  assert.equal(networkArgument(readOptions(store)), 'slow4g');
  storeOptions(store, { onError: 'continue', thinkTime: false, headed: false, viewport: '', network: 'none' });
  assert.equal(networkArgument(readOptions(store)), 'none', 'no throttling, over a profile that throttles');
  // A value Studio does not offer is as configured.
  store.setItem('bt-validate-network', '5g');
  assert.equal(readOptions(store).network, '');
  assert.equal(isOptions({ onError: 'continue', thinkTime: false, headed: false, viewport: '', network: '5g' }), false);
  assert.equal(isOptions({ onError: 'continue', thinkTime: false, headed: false, viewport: '', network: '3g' }), true);
  assert.equal(runOptions({ onError: 'continue', thinkTime: false, headed: false, viewport: '', network: '3g' }, false).network, '', 'no browser flow, no --network');
  // The run shown says what it ran with.
  const state = emptyValidation();
  applyAction(state, { type: 'reset', phase: '', agent: false, network: '3g' });
  assert.equal(state.network, '3g');
  applyAction(state, { type: 'clear' });
  assert.equal(state.network, '');
});

test('validation prefers the last available profile, then the default, with a flow settings option', () => {
  const local = {kind: 'profile', label: 'local', detail: 'default'};
  const other = {kind: 'profile', label: 'other', detail: ''};
  const outline = [other, local, {kind: 'flow', label: 'checkout', detail: ''}];
  assert.equal(validationProfiles(outline, null).profile, 'local');
  assert.equal(validationProfiles(outline, 'other').profile, 'other');
  assert.equal(validationProfiles(outline, 'removed').profile, 'local');
  assert.equal(validationProfiles(outline, '').profile, '');
  assert.equal(validationProfiles([other], null).profile, 'other');
  assert.deepEqual(validationProfiles([{kind: 'profile', label: 'Code', detail: 'computed'}], null), {profile:'', profiles:[]});
});

test('detached validation keeps the profile used for results when the next selection changes', () => {
  assert.ok(isCommand({type:'profile', value:'qa', session:1}));
  assert.ok(!isCommand({type:'profile', value:1, session:1}));
  const state = emptyValidation();
  applyAction(state, {type:'reset', phase:'Starting', agent:false, profile:'qa'});
  applyAction(state, {type:'exit', code:0});
  applyAction(state, {type:'patch', fields:{profile:'local'}});
  const copy = lightState(state);
  assert.equal(copy.profile, 'local');
  assert.equal(copy.runProfile, 'qa');
});
