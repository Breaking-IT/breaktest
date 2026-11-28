// The validation window with a browser flow: late requests, a 304 revalidation, page-load marks,
// screenshots across the windows, and pausing.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { groupMarks, marksByTransaction, splitName, typeBadge, WaterfallBuilder, waterfalls } from '../src/lib/result-timing.ts';
import { applyAction, DetailsCache, emptyValidation, heldText, isLight, lightSample, lightState, pauseControl, statusText, type ValidationItem } from '../src/lib/validation-state.ts';
import { MOCK_SCREENSHOT, streamValidation, validationEvents } from '../src/lib/mock-validation.ts';
import type { EngineEvent, Sample } from '../src/lib/backend.ts';

const sample = (fields: Partial<Sample>): Sample => ({ type: 'sample', kind: 'request', name: 'GET /', ms: 10, startMs: 0, transaction: 'Open', transactionId: 'one', ok: true, status: 200, sent: 0, received: 0, error: null, url: null, requestHeaders: null, responseHeaders: null, responseBody: null, ...fields });
const transaction = (fields: Partial<Sample>): Sample => sample({ kind: 'transaction', name: 'Open', transaction: null, ...fields });
// As the validation keeps them: a page metric is a value of its transaction, not a row.
const items = (events: EngineEvent[]): ValidationItem[] => events.flatMap((e) => e.type === 'sample' ? (e.pageMetric ? [] : [e]) : e.type === 'flow' ? [{ flow: e.name }] : []);
const browser = (requests = 300) => validationEvents({ requests, stopOnError: false, thinkTime: false, browser: true });

test('a browser request that finishes after its transaction goes in that transaction’s group', () => {
  const list: ValidationItem[] = [
    sample({ name: 'GET /', startMs: 0, ms: 40 }),
    transaction({ startMs: 0, ms: 50 }),
    sample({ name: 'GET /late.jpg', startMs: 45, ms: 60 }),
    // Another transaction of the same name (a second iteration) is a group of its own.
    sample({ name: 'GET /', transactionId: 'two', startMs: 200, ms: 10 }),
    transaction({ transactionId: 'two', startMs: 200, ms: 12 }),
  ];
  const builder = new WaterfallBuilder();
  const grown: ValidationItem[] = [];
  for (const item of list) { grown.push(item); assert.deepEqual(builder.sync(grown), waterfalls(grown)); }
  const groups = builder.sync(grown);
  assert.equal(groups.length, 2);
  assert.deepEqual(groups[0].requests.map((r) => r.name), ['GET /', 'GET /late.jpg']);
  assert.equal(groups[0].transaction?.ms, 50, 'the transaction keeps its own duration');
  assert.equal(groups[0].span, 105, 'its axis reaches the late request’s end');
  // Without a transaction id (a protocol flow) a request after the transaction is a new group.
  const plain = waterfalls([sample({ transactionId: null }), transaction({ transactionId: null }), sample({ transactionId: null })]);
  assert.equal(plain.length, 2);
});

test('the mock browser flow’s late requests are in their page’s group, not a second one', () => {
  const groups = waterfalls(items(browser(20)));
  const names = groups.map((g) => g.name);
  assert.deepEqual(names, ['Open shop', 'Add to cart', 'Product gallery', 'Think', 'Checkout']);
  const shop = groups[0];
  assert.ok(shop.requests.some((r) => r.name === 'GET /img/lazy/product-teaser-2.jpg'));
  assert.ok(shop.span > shop.transaction!.ms);
});

test('every browser request in the list is counted, a 304 revalidation as a success', () => {
  const groups = waterfalls(items(browser(20)));
  const shop = groups[0];
  const revalidated = shop.requests.find((r) => r.status === 304)!;
  assert.equal(revalidated.ok, true);
  assert.equal(revalidated.responseBody, null, 'no body went over the wire');
  assert.match(revalidated.responseBodyUnavailable ?? '', /304 Not Modified/);
  assert.match(revalidated.responseHeaders ?? '', /^HTTP\/2 304\n/);
  // The window counts what a run would: every request it shows.
  const state = emptyValidation();
  applyAction(state, { type: 'reset', phase: '', agent: false });
  const events = browser(20);
  applyAction(state, { type: 'events', events });
  const requests = events.filter((e): e is Sample => e.type === 'sample' && e.kind === 'request');
  assert.equal(state.requests, requests.length);
  assert.equal(state.failed, requests.filter((e) => !e.ok).length);
  const summary = events.find((e) => e.type === 'summary');
  assert.equal(summary?.type === 'summary' && summary.requests, state.requests);
  const rows = state.samples.filter((s): s is Sample => 'kind' in s && s.kind === 'request');
  assert.equal(rows.length, state.requests, 'nothing in the list goes uncounted');
});

test('page-load marks belong to their transaction’s group and sit on its time axis', () => {
  const events = browser(20);
  const state = emptyValidation();
  applyAction(state, { type: 'reset', phase: '', agent: false });
  applyAction(state, { type: 'events', events });
  // DOMContentLoaded and Load of the engine, FCP and LCP of the page metrics; two page loads.
  assert.equal(state.marks.length, 8);
  const groups = waterfalls(state.samples);
  const byTx = marksByTransaction(state.marks);
  const shop = groupMarks(groups[0], byTx, state.metrics);
  assert.deepEqual(shop.map((m) => [m.name, m.short, Math.round(m.ms), m.value]), [['FCP', 'FCP', 62, 62], ['domContentLoaded', 'DCL', 84, 84], ['LCP', 'LCP', 96, 96], ['load', 'Load', 131, 131]]);
  for (const mark of shop) assert.ok(mark.at > 0 && mark.at < 100, String(mark.at));
  assert.ok(shop[0].at < shop[3].at);
  assert.equal(shop[0].title, 'First contentful paint: 62 ms after the navigation started', 'the line’s tooltip has its value');
  assert.deepEqual(groupMarks(groups[3], byTx), [], 'a transaction without a page load has none');
  assert.deepEqual(groupMarks(groups[1], byTx), [], 'nor one with only an interaction');
  // A new run forgets them; what crosses to the detached window carries them.
  assert.equal(lightState(state).marks.length, 8);
  assert.equal(lightState(state).metrics.length, state.metrics.length);
  applyAction(state, { type: 'reset', phase: '', agent: false });
  assert.deepEqual(state.marks, []);
});

test('a light row drops the screenshot’s image and says it has one; the details bring it back', () => {
  const events = browser(5);
  const state = emptyValidation();
  applyAction(state, { type: 'reset', phase: '', agent: false });
  applyAction(state, { type: 'events', events });
  const at = state.samples.findIndex((s) => 'kind' in s && s.kind === 'transaction' && s.name === 'Checkout');
  const full = state.samples[at] as Sample;
  assert.equal(full.screenshot?.mimeType, 'image/jpeg');
  assert.ok(full.screenshot!.base64!.length > 1000);
  const row = lightSample(full);
  assert.ok(isLight(row));
  assert.equal(JSON.stringify(row).includes(full.screenshot!.base64!), false);
  assert.equal((row as { shot?: boolean }).shot, true);
  assert.equal(row.screenshot, undefined);
  // The snapshot the detached window gets has no image at all.
  const light = JSON.stringify(lightState(state));
  assert.equal(light.includes(MOCK_SCREENSHOT.base64!.slice(0, 200)), false);
  assert.ok(light.length < 60_000, String(light.length));
  // Asked for, the details carry it whole.
  const cache = new DetailsCache();
  assert.deepEqual(cache.ask(state.run, at), { type: 'details', run: state.run, index: at });
  assert.equal(cache.take({ kind: 'details', run: state.run, index: at, sample: structuredClone(full) }), true);
  assert.equal(cache.get(state.run, at, row)?.screenshot?.base64, full.screenshot!.base64);
  // A browser request's resource type travels with its row.
  const image = state.samples.find((s): s is Sample => 'kind' in s && s.resourceType === 'image')!;
  assert.equal(lightSample(image).resourceType, 'image');
});

test('the screenshot of each transaction is kept once: as it came, not copied', () => {
  const events = browser(5);
  const state = emptyValidation();
  applyAction(state, { type: 'reset', phase: '', agent: false });
  applyAction(state, { type: 'events', events });
  const shots = state.samples.filter((s): s is Sample => 'kind' in s && !!s.screenshot);
  assert.equal(shots.length, 4, 'Open shop, Add to cart, Product gallery and Checkout; Think used no browser');
  const fromEvents = events.filter((e): e is Sample => e.type === 'sample' && !!e.screenshot);
  shots.forEach((shot, i) => assert.equal(shot, fromEvents[i], 'the same object'));
  const failed = shots.find((s) => !s.ok)!;
  assert.equal(failed.error, 'POST /checkout: status 500');
  assert.equal(failed.url, 'https://shop.example.com/checkout');
});

test('the pause button follows the engine: paused, held, resumed', () => {
  const state = emptyValidation();
  assert.equal(pauseControl(state), null, 'nothing runs');
  applyAction(state, { type: 'reset', phase: '', agent: false });
  assert.deepEqual(pauseControl(state), { label: 'Pause', command: { type: 'pause' }, disabled: false });
  applyAction(state, { type: 'events', events: [{ type: 'paused' }] });
  assert.equal(state.paused, true);
  assert.deepEqual(pauseControl(state), { label: 'Resume', command: { type: 'resume' }, disabled: false });
  assert.match(statusText(state), /^Paused · /);
  applyAction(state, { type: 'events', events: [{ type: 'held', at: 'transaction', name: 'Checkout', flowName: 'Shop' }] });
  assert.equal(state.held, 'Shop: before transaction “Checkout”');
  applyAction(state, { type: 'events', events: [{ type: 'resumed' }] });
  assert.deepEqual([state.paused, state.held], [false, '']);
  assert.match(statusText(state), /^Running · /);
  // A held event that comes after the resume is no longer true.
  applyAction(state, { type: 'events', events: [{ type: 'held', at: 'sleep' }] });
  assert.equal(state.held, '');
  // Stopping: the button is there, and does nothing.
  applyAction(state, { type: 'events', events: [{ type: 'paused' }] });
  applyAction(state, { type: 'patch', fields: { stopping: true } });
  assert.equal(pauseControl(state)?.disabled, true);
  // The end of the run ends the pause.
  applyAction(state, { type: 'exit', code: 0 });
  assert.equal(state.paused, false);
  assert.equal(pauseControl(state), null);
  // A validation the chat runs is not paused from here.
  applyAction(state, { type: 'replace', samples: [], logs: [], summary: null, running: true, phase: '', exitCode: null });
  assert.equal(pauseControl(state), null);
  assert.equal(heldText({ at: 'browser', name: 'goto' }), 'before browser call goto');
  assert.equal(heldText({ at: 'sleep' }), 'before a sleep');
});

test('the mock stream pauses, says where it holds, and plays on after the resume', async () => {
  const seen: EngineEvent[] = [];
  let exit: number | null | undefined;
  const stream = streamValidation((e) => seen.push(e), (code) => { exit = code; }, { requests: 10, stopOnError: false, thinkTime: false, browser: true });
  await new Promise((resolve) => setTimeout(resolve, 90));
  stream.pause(true);
  const at = seen.length;
  await new Promise((resolve) => setTimeout(resolve, 150));
  assert.equal(seen.length, at, 'nothing while paused');
  assert.deepEqual(seen.slice(-2).map((e) => e.type), ['paused', 'held']);
  stream.pause(false);
  await new Promise((resolve) => setTimeout(resolve, 600));
  stream.stop();
  assert.equal(exit, 1, 'Checkout fails');
  assert.ok(seen.some((e) => e.type === 'resumed'));
  // The whole stream reads back into the same state as its events at once.
  const played = emptyValidation(), whole = emptyValidation();
  for (const state of [played, whole]) applyAction(state, { type: 'reset', phase: '', agent: false });
  applyAction(played, { type: 'events', events: seen });
  applyAction(whole, { type: 'events', events: browser(10) });
  assert.deepEqual(waterfalls(played.samples).map((g) => [g.name, g.requests.length]), waterfalls(whole.samples).map((g) => [g.name, g.requests.length]));
  assert.equal(played.paused, false);
});

test('a group of 300 browser requests is built in a few milliseconds per batch', () => {
  const list = items(browser(300));
  const gallery = waterfalls(list).find((g) => g.name === 'Product gallery')!;
  assert.equal(gallery.requests.length, 301);
  const builder = new WaterfallBuilder();
  const grown: ValidationItem[] = [];
  const started = performance.now();
  // Five results at a time, as the preview's stream brings them.
  for (let i = 0; i < list.length; i += 5) { grown.push(...list.slice(i, i + 5)); builder.sync(grown); }
  const ms = performance.now() - started;
  assert.ok(ms < 500, `${ms} ms for ${list.length} results`);
});

test('long request names give way at the start of their path, and types get short badges', () => {
  assert.deepEqual(splitName('GET cdn.example.net/img/products/1004/thumbnail-400x400.jpg'), ['GET ', 'cdn.example.net/img/products/1004/', 'thumbnail-400x400.jpg']);
  assert.deepEqual(splitName('GET /'), ['GET ', '/', '']);
  assert.deepEqual(splitName('Login'), ['', 'Login', '']);
  assert.deepEqual(splitName('Open the shop/home'), ['', 'Open the shop/', 'home'], 'no method: no method part');
  assert.deepEqual(splitName('GET /a/' + 'x'.repeat(60)), ['GET ', '/a/' + 'x'.repeat(60), ''], 'a tail too long to keep whole is not split');
  assert.deepEqual(['document', 'stylesheet', 'script', 'image', 'font', 'xhr', 'fetch', 'texttrack'].map(typeBadge), ['doc', 'css', 'js', 'img', 'font', 'xhr', 'fetch', 'textt']);
});

test('page metrics are values of their transaction, CLS a score, and no rows of the list', async () => {
  const { isScore, metricsLine, pageMetricText, scoreText, transactionMetrics } = await import('../src/lib/page-metrics.ts');
  const events = browser(5);
  const state = emptyValidation();
  applyAction(state, { type: 'reset', phase: '', agent: false });
  applyAction(state, { type: 'events', events });
  assert.equal(state.samples.some((s) => 'kind' in s && s.kind === 'custom'), false, 'no page metric is a row');
  const shop = transactionMetrics(state.metrics, 'b-shop');
  assert.deepEqual(shop.map((m) => m.name), ['FCP', 'LCP', 'DOMContentLoaded', 'Load', 'CLS'], 'in the inspector’s order');
  assert.equal(metricsLine(shop), 'FCP 62 ms · LCP 96 ms · DCL 84 ms · Load 131 ms · CLS 0.042');
  assert.equal(shop.find((m) => m.name === 'LCP')?.element, 'img.hero');
  const cart = transactionMetrics(state.metrics, 'b-cart');
  assert.deepEqual(cart.map((m) => [m.name, pageMetricText(m)]), [['INP', '88 ms']], 'a click without a navigation has its INP only');
  // A CLS row of a run's results holds the score times 1000: shown as the score, never as ms.
  assert.equal(isScore('custom', 'CLS'), true);
  assert.equal(isScore('request', 'CLS'), false);
  assert.equal(isScore('custom', 'FCP'), false);
  assert.equal(scoreText(42), '0.042');
  assert.equal(pageMetricText({ value: 0.042, unit: 'score' }), '0.042');
  // The detached window gets them as page metrics too.
  const copy = emptyValidation();
  applyAction(copy, { type: 'reset', phase: '', agent: false });
  applyAction(copy, { type: 'events', events: events.map((e) => e.type === 'sample' ? lightSample(e) as unknown as EngineEvent : e) });
  assert.equal(copy.metrics.length, state.metrics.length);
  assert.equal(copy.samples.length, state.samples.length);
});

test('a run’s CLS is charted as a score, apart from custom response times', async () => {
  const { runSeries, formatChartMetric } = await import('../src/lib/live-chart.ts');
  const tick = (seconds: number) => ({ type: 'tick' as const, seconds, users: 1, requests: 0, errors: 0, rows: [
    { kind: 'custom', name: 'CLS', parent: 'Open', count: 2, errors: 0, avgMs: 75, minMs: 0, maxMs: 150, p50Ms: 75, p95Ms: 150, p99Ms: 150, points: [] },
    { kind: 'custom', name: 'FCP', parent: 'Open', count: 2, errors: 0, avgMs: 120, minMs: 100, maxMs: 140, p50Ms: 120, p95Ms: 140, p99Ms: 140, points: [] },
  ] });
  const graphs = runSeries([tick(1), tick(2)] as never, 1, 'milliseconds');
  const durations = graphs.charts.find((c) => c.key === 'custom-duration')!;
  assert.deepEqual(durations.series.map((s) => s.name), ['FCP']);
  const scores = graphs.charts.find((c) => c.key === 'custom-score')!;
  assert.deepEqual(scores.series.map((s) => [s.name, s.unit, s.avg]), [['CLS', 'score', 0.075]]);
  assert.equal(formatChartMetric(0.075, 'score', 0), '0.075');
  assert.deepEqual(graphs.charts.find((c) => c.key === 'custom-rate')!.series.map((s) => s.name), ['CLS', 'FCP']);
});
