// What the chat is told Studio shows on Run and Results (chat-view.ts): the dashboard's numbers
// as the user sees them, within what an agent's answer holds.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { analysisPrompt, comparableRun, dashboardDigest, errorGroups, liveRows, runLine, runLines, shownRows, timeline, viewHint, type DashboardShown, type ShownRow } from '../src/lib/chat-view.ts';
import type { RunError, RunRecord, Tick, TickRow } from '../src/lib/backend.ts';

const stats = (count: number, errors: number, avg: number, p95: number) => ({ count, errors, min: 1, avg, p50: avg, p75: avg, p90: p95, p95, p99: p95, max: p95 * 2 });
const record = (fields: Partial<RunRecord>): RunRecord => ({ id: 'r1', name: 'Peak', description: '', test: 'load', status: 'completed', startedMs: Date.UTC(2026, 11, 1, 10, 0, 0), seconds: 600, maxVus: 50, totals: { requests: stats(12000, 24, 81.456, 240.004), transactions: stats(3000, 6, 400, 900) }, ...fields });
const requests = (count: number, errors: number, avgMs: number, maxMs = avgMs * 3): TickRow => ({ kind: 'request', name: 'GET /cart', parent: 'Cart', count, errors, avgMs, maxMs });
const tick = (seconds: number, users: number, rows: TickRow[]): Tick => ({ type: 'tick', seconds, users, requests: 0, errors: 0, rows });
const shownRow = (fields: Partial<ShownRow>): ShownRow => ({ kind: 'request', name: 'GET /', parent: null, count: 10, errors: 0, avgMs: 12.3456, p50Ms: 11, p95Ms: 20, p99Ms: NaN, maxMs: 30, ...fields });
const failure = (fields: Partial<RunError>): RunError => ({ type: 'sample', kind: 'request', name: 'POST /pay', ok: false, status: 503, ms: 20, sent: 0, received: 0, transaction: 'Pay', error: 'HTTP 503\nbody…', url: 'https://shop.test/pay', requestHeaders: null, responseHeaders: null, responseBody: null, errorType: 'HTTP 5xx', endMs: Date.UTC(2026, 11, 1, 10, 5, 0), ...fields });

test('a saved run is listed with its id, rounded totals and what failed', () => {
  const line = runLine(record({ description: 'x'.repeat(300), thresholds: [{ passed: false }, { passed: true }] as RunRecord['thresholds'], scriptErrors: 2 }));
  assert.equal(line.id, 'r1');
  assert.equal(line.started, '2026-12-01T10:00:00.000Z');
  assert.deepEqual([line.requests, line.errors, line.avgMs, line.p95Ms, line.peakUsers], [12000, 24, 81.46, 240, 50]);
  assert.equal(line.failedThresholds, 1);
  assert.equal(line.scriptErrors, 2);
  assert.equal((line.description as string).length, 201);
  // An interrupted run has no totals: the fields say so and nothing throws.
  const interrupted = runLine(record({ status: 'interrupted', totals: undefined, seconds: undefined, endedMs: undefined }));
  assert.deepEqual([interrupted.requests, interrupted.avgMs, interrupted.seconds], [null, null, null]);
  assert.equal(comparableRun(record({ status: 'interrupted' })), false);
  assert.equal(comparableRun(record({})), true);
});

test('the list is cut and says by how many', () => {
  const runs = Array.from({ length: 45 }, (_, i) => record({ id: `r${i}` }));
  const listed = runLines(runs);
  assert.equal((listed.runs as unknown[]).length, 30);
  assert.equal(listed.runsOmitted, 15);
  assert.equal('runsOmitted' in runLines(runs.slice(0, 3)), false);
});

test('the table lists transactions, then requests in their order; cut, the worst requests stay', () => {
  const few = shownRows([shownRow({ name: 'b', parent: 'Open' }), shownRow({ name: 'a' }), shownRow({ kind: 'transaction', name: 'Open' })]);
  assert.deepEqual(few.columns, ['kind', 'name', 'parent', 'count', 'errors', 'avgMs', 'p50Ms', 'p95Ms', 'p99Ms', 'maxMs']);
  assert.deepEqual(few.rows.map((r) => r[1]), ['Open', 'b', 'a']);
  assert.deepEqual(few.rows[1], ['request', 'b', 'Open', 10, 0, 12.35, 11, 20, null, 30]);
  assert.equal('rowsOmitted' in few, false);
  const many = [...Array.from({ length: 100 }, (_, i) => shownRow({ name: `GET /${i}`, errors: i === 99 ? 5 : 0, count: i })), shownRow({ kind: 'transaction', name: 'Open' })];
  const cutRows = shownRows(many, 10);
  assert.equal(cutRows.rows.length, 10);
  assert.equal(cutRows.rowsOmitted, 91);
  assert.deepEqual(cutRows.rows.slice(0, 3).map((r) => r[1]), ['Open', 'GET /99', 'GET /98']);
});

test('the timeline has at most its steps, rates over each step, and the saved run\'s clock', () => {
  const ticks = Array.from({ length: 100 }, (_, i) => tick(i + 1, 10 + i, [requests(20, i === 99 ? 10 : 0, 50)]));
  const whole = timeline(ticks, null, 0, 40);
  assert.equal(whole.points.length, 34);
  assert.equal(whole.intervalSeconds, 3);
  assert.deepEqual(whole.columns, ['untilSeconds', 'users', 'requestsPerSecond', 'errorsPerSecond', 'avgMs', 'maxMs']);
  assert.deepEqual(whole.points[0], [3, 12, 20, 0, 50, 150]);
  assert.equal(whole.points.at(-1)![0], 100);
  // The last step holds the failures: ten of twenty requests in one second.
  assert.equal(whole.points.at(-1)![3], 10);
  // The zoomed range only, on the saved run's clock (the dashboard's started 2 s later).
  const zoomed = timeline(ticks, [10, 20], 2, 40);
  assert.equal(zoomed.points.length, 10);
  assert.equal(zoomed.points[0][0], 13);
  assert.equal(zoomed.points.at(-1)![0], 22);
  assert.deepEqual(timeline([], null).points, []);
  assert.equal(timeline([], null).intervalSeconds, null);
});

test('alike errors are counted together, the most frequent first', () => {
  const errors = [failure({}), failure({ endMs: Date.UTC(2026, 11, 1, 10, 6, 0) }), failure({ name: 'GET /cart', status: 0, error: 'timeout', errorType: 'Timeout', url: null })];
  const { groups } = errorGroups(errors);
  assert.equal(groups.length, 2);
  assert.deepEqual(groups[0], { name: 'POST /pay', type: 'HTTP 5xx', status: 503, error: 'HTTP 503', url: 'https://shop.test/pay', count: 2, lastAt: '2026-12-01T10:06:00.000Z' });
  assert.equal(groups[1].status, undefined);
  const many = errorGroups(Array.from({ length: 30 }, (_, i) => failure({ name: `GET /${i}` })), 20);
  assert.equal(many.groups.length, 20);
  assert.equal(many.groupsOmitted, 10);
});

test('a dashboard is answered as shown: tiles, the zoomed range, failing thresholds first', () => {
  const shown: DashboardShown = {
    range: [10, 20], offset: 2, seconds: 100.4, users: 40, peakUsers: null, requests: 2000, errors: 10,
    rows: [shownRow({})], ticks: Array.from({ length: 100 }, (_, i) => tick(i + 1, 40, [requests(20, 0, 50)])),
    errorList: [failure({})], errorTypes: ['HTTP 5xx'],
    summary: { type: 'summary', seconds: 100, requests: 2000, errors: 10, rows: [], startupMs: null, scriptErrors: 3, thresholds: [{ passed: true, observed: 1 }, { passed: false, observed: 9 }] as never },
  };
  const digest = dashboardDigest(shown) as Record<string, any>;
  assert.deepEqual([digest.seconds, digest.users, digest.requests, digest.errors, digest.errorPercent], [100.4, 40, 2000, 10, 0.5]);
  assert.equal('peakUsers' in digest, false);
  assert.deepEqual(digest.range, [12, 22]);
  assert.equal(digest.statistics.of, 'the zoomed range');
  assert.equal(digest.timeline.points.length, 10);
  assert.deepEqual(digest.latestErrors.types, ['HTTP 5xx']);
  assert.equal(digest.latestErrors.listed, 1);
  assert.equal(digest.thresholds[0].passed, false);
  assert.equal(digest.scriptErrors, 3);
  assert.ok(JSON.stringify(digest).length < 24_000);
  // A saved run's dashboard has its peak, not the users now.
  const saved = dashboardDigest({ ...shown, range: null, users: null, peakUsers: 55, summary: null }) as Record<string, any>;
  assert.equal(saved.peakUsers, 55);
  assert.equal('users' in saved, false);
  assert.equal('range' in saved, false);
  assert.equal(saved.statistics.of, 'the whole run');
});

test('a full dashboard stays within what an answer holds', () => {
  const rows = Array.from({ length: 400 }, (_, i) => shownRow({ name: `GET /a/rather/long/path/number/${i}`, parent: `Transaction ${i % 40}` }));
  const errorList = Array.from({ length: 100 }, (_, i) => failure({ name: `POST /pay/${i}`, error: 'x'.repeat(2000) }));
  const ticks = Array.from({ length: 3600 }, (_, i) => tick(i + 1, 100, [requests(100, 1, 80)]));
  const digest = dashboardDigest({ range: null, offset: 0, seconds: 3600, users: 100, peakUsers: null, requests: 360000, errors: 3600, rows, ticks, errorList, errorTypes: null, summary: null });
  assert.ok(JSON.stringify(digest).length < 24_000, String(JSON.stringify(digest).length));
});

test('the hint names the tools that read on', () => {
  assert.match(viewHint({ section: 'run', run: { state: 'running' } }), /studio_view \{wait\}.*studio_stop stops it/);
  // A run under way is told under the other tabs too.
  assert.match(viewHint({ section: 'design', run: { state: 'stopping' } }), /^The Design tab.*A load run is going as well/);
  assert.match(viewHint({ section: 'results', results: { shown: 'list' }, run: { state: 'running' } }), /studio_open \{run\}.*A load run is going as well/);
  assert.doesNotMatch(viewHint({ section: 'design' }), /load run/);
  // So is the last run once it has ended, with the id it was saved under.
  assert.match(viewHint({ section: 'design', run: { state: 'finished', id: 'r9' } }), /The last load run \(`run`\) has ended and is saved as r9 \(result_show\)\./);
  assert.match(viewHint({ section: 'run', run: { state: 'finished', id: 'r9' } }), /saved as r9: result_show/);
  assert.match(viewHint({ section: 'run', run: { state: 'setup' } }), /studio_run \{test\} starts a load test/);
  assert.match(viewHint({ section: 'results', results: { shown: 'run', run: { id: 'r1', name: 'Peak', test: 'load', status: 'completed' }, range: [12, 22] } }), /result_show \{id: "r1", from: 12, to: 22\}/);
  assert.match(viewHint({ section: 'results', results: { shown: 'list' } }), /studio_open \{run\}/);
});

test('a run that is going is summed from its ticks per transaction and request', () => {
  const ticks = [
    tick(1, 5, [requests(10, 1, 20, 90), { kind: 'transaction', name: 'Cart', count: 5, errors: 1, avgMs: 40, maxMs: 100, p95Ms: 80 }]),
    tick(2, 8, [{ ...requests(30, 2, 40, 70), p50Ms: 33, p95Ms: 60, p99Ms: 65 }]),
  ];
  const rows = liveRows(ticks);
  assert.deepEqual(rows.map((r) => [r.kind, r.name, r.parent, r.count, r.errors]), [['request', 'GET /cart', 'Cart', 40, 3], ['transaction', 'Cart', null, 5, 1]]);
  // The average weighs each tick by its samples; the percentiles are the engine's latest.
  assert.equal(rows[0].avgMs, 35);
  assert.deepEqual([rows[0].maxMs, rows[0].p50Ms, rows[0].p95Ms], [90, 33, 60]);
  assert.equal(rows[1].p95Ms, 80);
  assert.deepEqual(liveRows([]), []);
});

test("the Studio timeline combines custom samples with requests and ignores browser measurements", () => {
  const rows = [
    requests(2, 0, 10),
    { ...requests(3, 1, 20), kind: "custom", name: "Decode" },
    { ...requests(1, 0, 200), kind: "custom", name: "Page › LCP" },
  ];
  assert.deepEqual(timeline([tick(1, 1, rows)], null).points, [[1, 1, 5, 1, 16, 60]]);
});

test("AI Analysis targets the saved run and appends Markdown after reading its summary", () => {
  const prompt = analysisPrompt("bt-123");
  assert.match(prompt, /entire saved load run with ID "bt-123"/);
  assert.match(prompt, /result_summary\b.*result_show.*result_summary_append.*Markdown/s);
});
