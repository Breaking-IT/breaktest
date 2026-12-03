// The "Page" tab of a browser transaction: the validation state keeping `browserStats` and
// `browserLongFrame` events per transaction (and across to the detached window), the tabs of
// the details, and the pure logic of page-stats.ts.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { applyAction, emptyValidation, lightAction, lightState, MAX_LONG_FRAMES } from '../src/lib/validation-state.ts';
import { inspectorTabs, transactionTab, type InspectorTab, type TabFacts } from '../src/lib/inspector-tabs.ts';
import {
  blockingMs, cpuSplit, formatBytes, formatCount, formatMs, formatPercent, longFrameCause, longFrameRows, MAX_LONG_FRAME_ROWS,
  pageBadge, pageRows, pageWeight, transactionLongFrames, transactionStats, urlFile, type WeighedRequest,
} from '../src/lib/page-stats.ts';
import { validationEvents } from '../src/lib/mock-validation.ts';
import type { BrowserLongFrameEvent, BrowserStatsEvent, EngineEvent } from '../src/lib/backend.ts';

const stats = (transactionId: string, fields: Partial<BrowserStatsEvent> = {}): BrowserStatsEvent => ({
  type: 'browserStats', transactionId, cpu: { taskMs: 100, scriptMs: 50, layoutMs: 10, styleMs: 5 }, layouts: 3, styleRecalcs: 4,
  pages: [{ page: '/', elements: 1200, nodes: 2300, listeners: 100, documents: 1, frames: 1, heapUsed: 10 * 1048576, heapTotal: 16 * 1048576 }], ...fields,
});
const frame = (transactionId: string | undefined, startMs: number, blockingMs = 20, fields: Partial<BrowserLongFrameEvent> = {}): BrowserLongFrameEvent =>
  ({ type: 'browserLongFrame', transactionId, page: '/', startMs, durationMs: blockingMs + 50, blockingMs, ...fields });
const start = () => { const state = emptyValidation(); applyAction(state, { type: 'reset', phase: '', agent: false }); return state; };
const report = (fields: Partial<Extract<Parameters<typeof applyAction>[1], { type: 'replace' }>> = {}) =>
  ({ type: 'replace' as const, samples: [], logs: [], summary: null, running: false, phase: '', exitCode: 0, ...fields });

// ---- The state ------------------------------------------------------------------------------

test('stats are kept by transaction, long frames in order, and a run without them has none', () => {
  const state = start();
  assert.deepEqual(state.stats, {});
  assert.deepEqual(state.longFrames, []);
  applyAction(state, { type: 'events', events: [stats('a'), frame('a', 10), stats('b', { layouts: 9 }), frame(undefined, 20), frame('b', 30)] });
  assert.deepEqual(Object.keys(state.stats), ['a', 'b']);
  assert.equal(state.stats.b.layouts, 9);
  // A long frame may come after the stats of its transaction, and one without a transaction is kept but belongs to none.
  assert.equal(state.longFrames.length, 3);
  assert.deepEqual(transactionLongFrames(state.longFrames, 'a').map((f) => f.startMs), [10]);
  assert.deepEqual(transactionLongFrames(state.longFrames, 'b').map((f) => f.startMs), [30]);
  // The last stats of a transaction win.
  applyAction(state, { type: 'events', events: [stats('a', { layouts: 7 })] });
  assert.equal(transactionStats(state.stats, 'a')?.layouts, 7);
});

test('long frames are bounded like the console; clear and reset drop stats and frames', () => {
  const state = start();
  applyAction(state, { type: 'events', events: Array.from({ length: MAX_LONG_FRAMES + 5 }, (_, n) => frame('a', n)) });
  assert.equal(state.longFrames.length, MAX_LONG_FRAMES);
  assert.equal(state.longFrames.at(-1)!.startMs, MAX_LONG_FRAMES + 4);
  assert.equal(state.longFrames[0].startMs, 5);
  applyAction(state, { type: 'events', events: [stats('a')] });
  applyAction(state, { type: 'reset', phase: '', agent: false });
  assert.deepEqual(state.stats, {}); assert.equal(state.longFrames.length, 0);
  applyAction(state, { type: 'events', events: [stats('a'), frame('a', 1)] });
  applyAction(state, { type: 'clear' });
  assert.deepEqual(state.stats, {}); assert.equal(state.longFrames.length, 0);
});

test('a run reported whole keeps the stats and long frames it brings and drops those of the run before', () => {
  const state = start();
  applyAction(state, { type: 'events', events: [stats('old'), frame('old', 1)] });
  applyAction(state, report({ stats: [stats('a'), stats('b')], longFrames: [frame('a', 5)] }));
  assert.deepEqual(Object.keys(state.stats), ['a', 'b']);
  assert.deepEqual(state.longFrames.map((f) => f.startMs), [5]);
  applyAction(state, report({ longFrames: Array.from({ length: MAX_LONG_FRAMES + 3 }, (_, n) => frame('a', n)) }));
  assert.deepEqual(state.stats, {});
  assert.equal(state.longFrames.length, MAX_LONG_FRAMES);
  applyAction(state, report());
  assert.equal(state.longFrames.length, 0);
});

test('the detached window gets the stats and long frames in its snapshot and in the actions after it', () => {
  const state = start();
  applyAction(state, { type: 'events', events: [stats('a'), frame('a', 1, 20, { scripts: [{ function: 'run', durationMs: 30 }] })] });
  const light = lightState(state);
  assert.deepEqual(light.stats, JSON.parse(JSON.stringify(state.stats)));
  assert.deepEqual(light.longFrames, JSON.parse(JSON.stringify(state.longFrames)));
  // The action crosses as plain data and the copy applies it the same way.
  const copy = start();
  const events: EngineEvent[] = [stats('b'), frame('b', 2)];
  applyAction(copy, lightAction({ type: 'events', events }));
  applyAction(state, { type: 'events', events });
  assert.deepEqual(lightState(copy).stats.b, lightState(state).stats.b);
  assert.deepEqual(copy.longFrames, [lightState(state).longFrames[1]]);
  const replaced = lightAction(report({ stats: [stats('c')], longFrames: [frame('c', 3)] }));
  assert.equal(replaced.type === 'replace' && replaced.stats?.[0].transactionId, 'c');
  assert.equal(replaced.type === 'replace' && replaced.longFrames?.length, 1);
});

test('the mock browser flow has stats and long frames for its transactions, sent after their transaction closes', () => {
  const events = validationEvents({ requests: 5, stopOnError: false, thinkTime: false, browser: true });
  const state = start();
  applyAction(state, { type: 'events', events });
  const ids = Object.keys(state.stats);
  assert.ok(ids.includes('b-shop') && ids.includes('b-gallery'));
  assert.ok(state.longFrames.every((f) => f.transactionId === 'b-shop'));
  assert.ok(state.stats['b-gallery'].pages.length === 2 && state.stats['b-gallery'].pages[1].elements === undefined);
  for (const id of ids) assert.ok(events.findIndex((e) => e.type === 'sample' && e.kind === 'transaction' && e.transactionId === id) < events.findIndex((e) => e.type === 'browserStats' && e.transactionId === id));
});

// ---- The tabs -------------------------------------------------------------------------------

const facts = (fields: Partial<TabFacts> = {}): TabFacts => ({ transaction: true, shot: false, page: false, console: false, trail: false, ...fields });

test('the tabs that existed before are the same', () => {
  const request = ['request', 'response', 'variables', 'metadata'];
  assert.deepEqual(inspectorTabs(facts({ transaction: false })), request);
  assert.deepEqual(inspectorTabs(facts({ transaction: false, trail: true })), ['request', 'response', 'messages', 'variables', 'metadata']);
  // A transaction with nothing browser about it has always had a request's tabs.
  assert.deepEqual(inspectorTabs(facts()), request);
  assert.deepEqual(inspectorTabs(facts({ shot: true })), ['screenshot', 'metadata', 'variables']);
  assert.deepEqual(inspectorTabs(facts({ console: true })), ['console', 'metadata', 'variables']);
  assert.deepEqual(inspectorTabs(facts({ shot: true, console: true })), ['screenshot', 'console', 'metadata', 'variables']);
});

test('the Page tab comes after the screenshot and before the console, when the transaction has data', () => {
  assert.deepEqual(inspectorTabs(facts({ page: true })), ['page', 'metadata', 'variables']);
  assert.deepEqual(inspectorTabs(facts({ shot: true, page: true })), ['screenshot', 'page', 'metadata', 'variables']);
  assert.deepEqual(inspectorTabs(facts({ page: true, console: true })), ['page', 'console', 'metadata', 'variables']);
  assert.deepEqual(inspectorTabs(facts({ shot: true, page: true, console: true })), ['screenshot', 'page', 'console', 'metadata', 'variables']);
  // Never for a request, whatever its transaction has.
  assert.ok(!inspectorTabs(facts({ transaction: false, page: true })).includes('page'));
});

test('the tab shown: the one chosen when there is one, else the screenshot, else the metadata', () => {
  const all: InspectorTab[] = ['screenshot', 'page', 'console', 'metadata', 'variables'];
  assert.equal(transactionTab(all, null, true), 'screenshot');
  assert.equal(transactionTab(['page', 'metadata', 'variables'], null, false), 'metadata');
  assert.equal(transactionTab(['request', 'response', 'variables', 'metadata'], null, false), 'metadata');
  assert.equal(transactionTab(all, 'page', true), 'page');
  // A tab this transaction does not have falls back to the metadata.
  assert.equal(transactionTab(['screenshot', 'metadata', 'variables'], 'page', true), 'metadata');
  assert.equal(transactionTab(['metadata', 'variables'], null, true), 'metadata');
});

// ---- The helpers ----------------------------------------------------------------------------

test('the main thread split: other is what script, layout and style leave of the task; percentages add up', () => {
  const split = cpuSplit({ taskMs: 200, scriptMs: 100, layoutMs: 40, styleMs: 20 });
  assert.equal(split.otherMs, 40);
  assert.deepEqual(split.parts.map((p) => [p.key, p.ms, p.percent]), [['script', 100, 50], ['layout', 40, 20], ['style', 20, 10], ['other', 40, 20]]);
  assert.match(split.parts[3].title!, /neither script, layout nor style/);
  // Parts that add up to more than the task: no negative rest, still 100 % in all.
  const over = cpuSplit({ taskMs: 100, scriptMs: 90, layoutMs: 30, styleMs: 30 });
  assert.equal(over.otherMs, 0);
  assert.ok(Math.abs(over.parts.reduce((sum, p) => sum + p.percent, 0) - 100) < 1e-9);
  // No task time at all: nothing to divide.
  const none = cpuSplit({ taskMs: 0, scriptMs: 0, layoutMs: 0, styleMs: 0 });
  assert.deepEqual(none.parts.map((p) => p.percent), [0, 0, 0, 0]);
  assert.equal(cpuSplit({ taskMs: NaN, scriptMs: -5, layoutMs: 0, styleMs: 0 }).taskMs, 0);
});

test('a transaction heading shows the main thread’s time, or the blocking time without stats', () => {
  assert.equal(pageBadge(null, []), null, 'nothing to show');
  const both = pageBadge(stats('a', { cpu: { taskMs: 321.4, scriptMs: 263, layoutMs: 8, styleMs: 2 } }), [frame('a', 1, 248.8)]);
  assert.equal(both?.text, 'CPU 321 ms');
  assert.match(both!.title, /worked 321 ms in this transaction, 249 ms blocking in 1 long frame\. Select the transaction and open its Page tab/);
  assert.match(pageBadge(stats('a'), [])!.title, /no long frames/);
  const framesOnly = pageBadge(null, [frame('a', 1, 60), frame('a', 2, 40)]);
  assert.equal(framesOnly?.text, 'Blocked 100 ms');
  assert.match(framesOnly!.title, /100 ms blocking in 2 long frames/);
});

test('blocking time is the sum over the transaction’s long frames only', () => {
  const frames = [frame('a', 1, 30), frame('a', 2, 12.5), frame('b', 3, 100), frame(undefined, 4, 7)];
  assert.equal(blockingMs(transactionLongFrames(frames, 'a')), 42.5);
  assert.equal(blockingMs(transactionLongFrames(frames, 'b')), 100);
  assert.equal(blockingMs(transactionLongFrames(frames, 'none')), 0);
  assert.deepEqual(transactionLongFrames(frames, undefined), [], 'a frame without a transaction is nobody’s');
  assert.deepEqual(transactionLongFrames(undefined, 'a'), []);
  assert.equal(transactionStats({}, 'a'), null);
  assert.equal(transactionStats({ a: stats('a') }, null), null);
  assert.equal(transactionStats({}, 'constructor'), null);
});

test('formatting: milliseconds, percent, counts with separators, bytes in KiB and MiB', () => {
  assert.deepEqual([formatMs(3.44), formatMs(120.4), formatMs(1250), formatMs(NaN)], ['3.4 ms', '120 ms', '1.25 s', '—']);
  assert.deepEqual([formatPercent(50), formatPercent(0.2), formatPercent(0), formatPercent(33.4)], ['50 %', '<1 %', '0 %', '33 %']);
  assert.deepEqual([formatCount(12480), formatCount(7), formatCount(1234567), formatCount(undefined)], ['12,480', '7', '1,234,567', '—']);
  assert.deepEqual([formatBytes(11.44 * 1048576), formatBytes(1048576), formatBytes(1048575), formatBytes(1536), formatBytes(1024), formatBytes(512), formatBytes(0), formatBytes(undefined)],
    ['11.4 MiB', '1.0 MiB', '1024.0 KiB', '1.5 KiB', '1.0 KiB', '512 B', '0 B', '—']);
});

test('a long frame’s cause: the longest script’s function, else its invoker, with its file', () => {
  assert.equal(longFrameCause({}), '');
  assert.equal(longFrameCause({ scripts: [] }), '');
  assert.equal(longFrameCause({ scripts: [{ function: 'hydrate', invoker: 'Window.onload', url: 'https://shop.test/assets/app.js?v=8f', durationMs: 71 }, { durationMs: 18 }] }), 'hydrate · app.js');
  assert.equal(longFrameCause({ scripts: [{ invoker: 'BUTTON#buy.onclick', url: 'https://shop.test/a/b/cart.js#x', durationMs: 40 }] }), 'BUTTON#buy.onclick · cart.js');
  assert.equal(longFrameCause({ scripts: [{ url: 'https://shop.test/vendor.js', durationMs: 5 }] }), 'vendor.js');
  assert.equal(longFrameCause({ scripts: [{ function: 'tick', durationMs: 5 }] }), 'tick');
  // Not the first when another is longer, whatever the order says.
  assert.equal(longFrameCause({ scripts: [{ function: 'small', durationMs: 5 }, { function: 'big', durationMs: 50 }] }), 'big');
  assert.equal(urlFile('https://shop.test'), '');
  assert.equal(urlFile('https://shop.test/'), '');
  assert.equal(urlFile('/assets/app.js'), 'app.js');
  assert.equal(urlFile(undefined), '');
});

test('the long frame table: in time order, from the transaction’s start, 50 rows and the rest counted', () => {
  const frames = [frame('a', 130, 20), frame('a', 110, 30, { scripts: [{ function: 'f', durationMs: 9 }] })];
  const { rows, more } = longFrameRows(frames, 100);
  assert.deepEqual(rows.map((r) => [r.at, r.blockingMs, r.cause]), [[10, 30, 'f'], [30, 20, '']]);
  assert.equal(more, 0);
  assert.deepEqual(longFrameRows(frames, null).rows.map((r) => r.at), [null, null]);
  assert.deepEqual(longFrameRows([frame('a', 90)], 100).rows.map((r) => r.at), [0], 'never before the start');
  const many = longFrameRows(Array.from({ length: MAX_LONG_FRAME_ROWS + 7 }, (_, n) => frame('a', n)), 0);
  assert.equal(many.rows.length, MAX_LONG_FRAME_ROWS);
  assert.equal(many.more, 7);
});

test('the DOM and memory rows: one value per page, a dash for elements that are missing', () => {
  const rows = pageRows([
    { page: '/a', elements: 1200, nodes: 12480, listeners: 3, documents: 2, frames: 1, heapUsed: 11.44 * 1048576, heapTotal: 18 * 1048576 },
    { page: '/b', nodes: 5, listeners: 0, documents: 1, frames: 1, heapUsed: 2048, heapTotal: 1048576 },
  ]);
  assert.deepEqual(rows.map((r) => r.label), ['Elements', 'Nodes', 'Event listeners', 'JS heap used / total']);
  assert.deepEqual(rows[0].values, ['1,200', '—']);
  assert.deepEqual(rows[1].values, ['12,480', '5']);
  assert.deepEqual(rows[3].values, ['11.4 MiB / 18.0 MiB', '2.0 KiB / 1.0 MiB']);
  assert.match(rows[1].title!, /text nodes included/);
  assert.deepEqual(pageRows([]).map((r) => r.values), [[], [], [], []]);
});

test('the page weight: wire requests by type, most bytes first, and what came from other hosts', () => {
  const request = (url: string | null, resourceType: string | null, received: number, startMs = 0): WeighedRequest => ({ kind: 'request', url, resourceType, received, startMs });
  const requests: WeighedRequest[] = [
    request('https://shop.test/assets/app.js', 'script', 3000, 5),
    request('https://shop.test/', 'document', 2000, 1),
    request('https://fonts.test/inter.woff2', 'font', 21000, 6),
    request('https://shop.test/hero.jpg', 'image', 40000, 7),
    request('https://cdn.test/a.jpg', 'image', 10000, 8),
    { kind: 'custom', url: null, resourceType: null, received: 999999, startMs: 9 },
  ];
  const weight = pageWeight(requests);
  assert.equal(weight.requests, 5);
  assert.equal(weight.bytes, 76000);
  assert.deepEqual(weight.byType.map((t) => [t.type, t.requests, t.bytes]), [['image', 2, 50000], ['font', 1, 21000], ['script', 1, 3000], ['document', 1, 2000]]);
  // Other than the host of the first document, even though the script came first in the list.
  assert.deepEqual(weight.otherHosts, { host: 'shop.test', requests: 2, bytes: 31000 });
  // No document: the first request’s host.
  const noDocument = pageWeight([request('https://a.test/x.js', 'script', 10, 1), request('https://b.test/y.js', 'script', 20, 2)]);
  assert.deepEqual(noDocument.otherHosts, { host: 'a.test', requests: 1, bytes: 20 });
  // A request without a URL (a light row of the detached window): no claim about hosts.
  assert.equal(pageWeight([request('https://a.test/', 'document', 1), request(null, 'image', 2)]).otherHosts, null);
  assert.equal(pageWeight([request('https://a.test/', null, 5)]).byType[0].type, 'other');
  const empty = pageWeight([]);
  assert.deepEqual([empty.requests, empty.bytes, empty.byType, empty.otherHosts], [0, 0, [], null]);
});
