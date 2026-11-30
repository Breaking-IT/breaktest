// What browser `block` and `ignore` patterns kept out of a validation: counts on the
// transaction, never rows.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { filteredLines, filteredSummary, filteredTotals } from '../src/lib/request-filter.ts';
import { lightSample } from '../src/lib/validation-state.ts';
import { waterfalls } from '../src/lib/result-timing.ts';
import { validationEvents } from '../src/lib/mock-validation.ts';
import type { Sample } from '../src/lib/backend.ts';

const counts = [
  { pattern: '*.doubleclick.net', blocked: 2, ignored: 0 },
  { pattern: '**/collect?*', blocked: 0, ignored: 1 },
];

test('the heading summarises the counts and the tooltip names each pattern', () => {
  assert.deepEqual(filteredTotals(counts), { blocked: 2, ignored: 1 });
  assert.equal(filteredSummary(counts), '2 blocked · 1 ignored');
  assert.equal(filteredSummary([{ pattern: 'a.test', blocked: 0, ignored: 3 }]), '3 ignored');
  assert.equal(filteredSummary(undefined), '');
  assert.equal(filteredSummary([]), '');
  assert.deepEqual(filteredLines(counts), ['Blocked 2 · *.doubleclick.net', 'Ignored 1 · **/collect?*']);
  assert.deepEqual(filteredLines(null), []);
});

test('a light row keeps its transaction’s counts for the detached window', () => {
  const tx: Sample = { type: 'sample', kind: 'transaction', name: 'Open', ok: true, status: 0, ms: 10, sent: 0, received: 0, transaction: null, transactionId: 't', error: null, url: null, requestHeaders: null, responseHeaders: null, responseBody: null, filtered: counts };
  assert.deepEqual(lightSample(tx).filtered, counts);
  assert.equal(lightSample({ ...tx, filtered: undefined }).filtered, undefined);
});

test('the mock browser validation counts blocked and ignored requests on its shop page, without rows', () => {
  const events = validationEvents({ requests: 20, stopOnError: false, thinkTime: false, browser: true });
  const samples = events.filter((e): e is Sample => e.type === 'sample');
  const shop = samples.find((s) => s.kind === 'transaction' && s.name === 'Open shop');
  assert.deepEqual(shop?.filtered, counts);
  const group = waterfalls(samples.filter((s) => !s.pageMetric)).find((g) => g.name === 'Open shop');
  assert.ok(group);
  assert.ok(!group.requests.some((r) => r.name.includes('collect') || r.name.includes('doubleclick')));
});
