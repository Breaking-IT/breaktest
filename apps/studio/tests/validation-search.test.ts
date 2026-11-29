import test from 'node:test';
import assert from 'node:assert/strict';
import { CHUNK, HIT_CAP, countHits, excerpt, queryPattern, runSearch, searchSteps, stepMatch, tabOf, type SearchProgress } from '../src/lib/validation-search.ts';
import { isCommand, isSearchMessage, RemoteSearch } from '../src/lib/validation-state.ts';
import type { Sample } from '../src/lib/backend.ts';

const sample = (fields: Partial<Sample>): Sample => ({ type: 'sample', kind: 'request', name: 'GET /', ok: true, status: 200, ms: 1, sent: 0, received: 0, transaction: null, error: null, url: null, requestHeaders: null, responseHeaders: null, responseBody: null, ...fields });
const all = (text: string, query: string, caseSensitive = false) => {
  const steps = countHits(text, queryPattern({ text: query, caseSensitive }), query.length);
  let step = steps.next();
  while (!step.done) step = steps.next();
  return step.value;
};
/** Runs a search to its end, slice after slice, without waiting. */
function finish(samples: (Sample | { flow: string })[], text: string, caseSensitive = false): SearchProgress {
  let last: SearchProgress | null = null;
  const queue: (() => void)[] = [];
  runSearch(samples, { text, caseSensitive }, (p) => { last = p; }, { pause: (go) => queue.push(go) });
  while (queue.length) queue.shift()!();
  return last!;
}

test('hits are counted case-insensitively by default, as written with the case toggle', () => {
  assert.deepEqual(all('Token token TOKEN', 'token'), { first: 0, end: 5, hits: 3 });
  assert.deepEqual(all('Token token TOKEN', 'token', true), { first: 6, end: 11, hits: 1 });
  // The text is taken as written, not as an expression.
  assert.equal(all('a.b axb', 'a.b').hits, 1);
  assert.equal(all('aaaa', 'aa').hits, 2, 'hits do not overlap');
});

test('a hit across the end of a chunk counts once, and the count stops at the cap', () => {
  const text = 'x'.repeat(CHUNK - 2) + 'needle' + 'x'.repeat(10) + 'needle';
  assert.deepEqual(all(text, 'needle'), { first: CHUNK - 2, end: CHUNK + 4, hits: 2 });
  assert.equal(all('ab'.repeat(HIT_CAP + 5), 'ab').hits, HIT_CAP);
});

test('an excerpt is one line around the hit, cut at both ends', () => {
  const text = 'a'.repeat(100) + '\nfound\tit\n' + 'b'.repeat(100);
  const at = text.indexOf('found');
  const { before, match, after } = excerpt(text, at, at + 5);
  assert.equal(match, 'found');
  assert.ok(before.startsWith('…') && before.endsWith('a ') && before.length <= 42, before);
  assert.ok(after.startsWith(' it ') && after.endsWith('…'), after);
});

test('a search finds names, addresses, headers and bodies, the first hit deciding the tab', () => {
  const samples: (Sample | { flow: string })[] = [
    { flow: 'Shop' },
    sample({ name: 'Login', url: 'https://shop.example/login', requestBody: '{"user":"carla"}' }),
    sample({ name: 'Cart', responseHeaders: 'Set-Cookie: session=CARLA', responseBody: 'Carla, carla, carla' }),
    sample({ name: 'Other', responseBody: 'nothing here' }),
    sample({ kind: 'transaction', name: 'Checkout for carla' }),
  ];
  const found = finish(samples, 'carla');
  assert.equal(found.done, true);
  assert.equal(found.searched, 5);
  assert.deepEqual(found.matches.map((m) => [m.index, m.field, m.hits]), [[1, 'requestBody', 1], [2, 'responseHeaders', 4], [4, 'name', 1]]);
  assert.equal(found.matches[1].match, 'CARLA');
  assert.equal(tabOf(found.matches[0].field), 'request');
  assert.equal(tabOf(found.matches[1].field), 'response');
  assert.deepEqual(finish(samples, 'CARLA', true).matches.map((m) => m.index), [2]);
  assert.deepEqual(finish(samples, '').matches, []);
});

test('a search goes slice by slice and stops when it is cancelled', () => {
  const big = 'y'.repeat(CHUNK * 3) + 'hit';
  const samples = Array.from({ length: 4 }, () => sample({ responseBody: big }));
  const queue: (() => void)[] = [];
  const seen: SearchProgress[] = [];
  let clock = 0;
  // Every step takes a "millisecond": a slice of 8 ms ends after 8 steps.
  const stop = runSearch(samples, { text: 'hit', caseSensitive: false }, (p) => seen.push(p), { pause: (go) => queue.push(go), now: () => clock++, budgetMs: 8 });
  queue.shift()!();
  assert.equal(seen.length, 1);
  assert.equal(seen[0].done, false);
  stop();
  while (queue.length) queue.shift()!();
  assert.equal(seen.length, 1, 'nothing more after the stop');
});

test('the detached window searches through the main window, one search at a time', () => {
  const sent: unknown[] = [];
  const remote = new RemoteSearch((command) => sent.push(command));
  const seen: SearchProgress[] = [];
  const stopFirst = remote.start({ text: 'a', caseSensitive: false }, (p) => seen.push(p));
  remote.start({ text: 'ab', caseSensitive: true }, (p) => seen.push(p));
  // The first one was replaced: stopping it says nothing, and its answers are dropped.
  stopFirst();
  assert.deepEqual(sent, [{ type: 'search', id: 1, query: { text: 'a', caseSensitive: false } }, { type: 'search', id: 2, query: { text: 'ab', caseSensitive: true } }]);
  const progress = { matches: [], searched: 1, total: 1, done: true };
  remote.take({ kind: 'search', id: 1, progress });
  remote.take({ kind: 'search', id: 2, progress });
  assert.equal(seen.length, 1);
  for (const command of sent) assert.ok(isCommand({ ...(command as object), session: 3 }));
  assert.ok(isCommand({ type: 'search', id: 2, query: null, session: 3 }));
  assert.ok(isCommand({ type: 'focus', session: 3 }));
  assert.ok(!isCommand({ type: 'search', id: 2, query: { text: 1 }, session: 3 }));
  assert.ok(isSearchMessage({ kind: 'search', id: 2, progress }));
  assert.ok(!isSearchMessage({ kind: 'search', id: 2, progress: {} }));
});

test('stepping through the matches goes round the list', () => {
  assert.equal(stepMatch(3, -1, 1), 0);
  assert.equal(stepMatch(3, -1, -1), 2);
  assert.equal(stepMatch(3, 2, 1), 0);
  assert.equal(stepMatch(3, 0, -1), 2);
  assert.equal(stepMatch(0, 0, 1), -1);
});

test('measured: 2000 results with 20 MB of bodies are searched in slices of at most a few ms', () => {
  const body = ('{"id":12345,"name":"product","price":19.99,"tags":["a","b"]},').repeat(160); // ~10 KB
  const samples: Sample[] = Array.from({ length: 2000 }, (_, i) => sample({ name: `GET /api/item/${i}`, url: `https://shop.example/api/item/${i}`, responseHeaders: 'content-type: application/json', responseBody: `${i}`.padStart(6, '0') + (i % 500 === 7 ? body + 'NEEDLE' : body) }));
  const queue: (() => void)[] = [];
  let last: SearchProgress | null = null, slices = 0, longest = 0;
  const started = performance.now();
  runSearch(samples, { text: 'needle', caseSensitive: false }, (p) => { last = p; }, { pause: (go) => queue.push(go) });
  while (queue.length) { const t = performance.now(); queue.shift()!(); longest = Math.max(longest, performance.now() - t); slices++; }
  const total = performance.now() - started;
  const found = last as SearchProgress | null;
  assert.deepEqual(found?.matches.map((m) => m.index), [7, 507, 1007, 1507]);
  console.log(`# search of ${(samples.length * body.length / 1e6).toFixed(1)} MB in ${samples.length} results: ${total.toFixed(0)} ms in ${slices} slices, longest slice ${longest.toFixed(1)} ms`);
  assert.ok(longest < 50, `a slice took ${longest} ms`);
  // A text in every body, 160 times each: every hit is counted.
  let busy: SearchProgress | null = null;
  slices = 0; longest = 0;
  const again = performance.now();
  runSearch(samples, { text: 'price', caseSensitive: false }, (p) => { busy = p; }, { pause: (go) => queue.push(go) });
  while (queue.length) { const t = performance.now(); queue.shift()!(); longest = Math.max(longest, performance.now() - t); slices++; }
  const frequent = busy as SearchProgress | null;
  assert.equal(frequent?.matches.length, 2000);
  assert.equal(frequent?.matches[0].hits, 160);
  console.log(`# 320000 hits in the same results: ${(performance.now() - again).toFixed(0)} ms in ${slices} slices, longest slice ${longest.toFixed(1)} ms`);
  assert.ok(longest < 50, `a slice took ${longest} ms`);
});

test('measured: one 20 MB body on a single line is counted in chunks of bounded time', () => {
  const body = '{"k":"' + 'v'.repeat(20_000_000) + '"}';
  const re = queryPattern({ text: 'zz', caseSensitive: false });
  const steps = countHits(body, re, 2);
  let longest = 0, count = 0, step;
  const started = performance.now();
  for (;;) { const t = performance.now(); step = steps.next(); longest = Math.max(longest, performance.now() - t); count++; if (step.done) break; }
  console.log(`# 20 MB body without a hit: ${(performance.now() - started).toFixed(0)} ms in ${count} steps, longest ${longest.toFixed(1)} ms`);
  assert.equal(step.value.hits, 0);
  assert.ok(longest < 50, `a step took ${longest} ms`);
});
