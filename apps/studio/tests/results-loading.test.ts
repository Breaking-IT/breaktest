import { test } from 'node:test';
import assert from 'node:assert/strict';
import { ChartWindows, type WindowsState } from '../src/lib/chart-windows.ts';
import { LOADING_SAMPLES, NO_SAMPLES, ScatterLoader, type ScatterState } from '../src/lib/scatter-load.ts';
import { rawSamples, type RawSamples } from '../src/lib/raw-samples.ts';

/** A request the test answers when it wants to, in any order. */
function deferred<T>() {
  let resolve!: (value: T) => void, reject!: (error: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}
const settle = () => new Promise((done) => setTimeout(done, 0));

test('a zoomed chart is loading until its window comes, and an earlier zoom answering late changes nothing', async () => {
  const states: WindowsState<string>[] = [];
  const windows = new ChartWindows<string>((state) => states.push(state));
  const first = deferred<string>(), second = deferred<string>();
  let asked = 0;
  windows.show(new Map([['first', () => { asked++; return first.promise; }]]));
  assert.deepEqual([...windows.state.pending], ['first']);
  // Zoomed again before the first window came.
  windows.show(new Map([['second', () => { asked++; return second.promise; }]]));
  assert.deepEqual([...windows.state.pending], ['second']);
  second.resolve('newer');
  await settle();
  assert.deepEqual(windows.state.windows, { second: 'newer' });
  assert.equal(windows.state.pending.size, 0);
  const shown = states.length;
  first.resolve('older');
  await settle();
  assert.deepEqual(windows.state.windows, { second: 'newer' });
  assert.equal(states.length, shown, 'the late answer is not passed on');
  // Showing the same windows again asks nothing.
  windows.show(new Map([['second', () => { asked++; return second.promise; }]]));
  assert.equal(asked, 2);
});

test('a chart window that fails stops loading and shows its error until other windows are shown', async () => {
  const windows = new ChartWindows<string>(() => {});
  const failing = deferred<string>();
  windows.show(new Map([['a', () => failing.promise]]));
  failing.reject('Too many chart intervals');
  await settle();
  assert.equal(windows.state.pending.size, 0);
  assert.equal(windows.state.error, 'Too many chart intervals');
  windows.show(new Map([['a', () => failing.promise]]));
  assert.equal(windows.state.error, 'Too many chart intervals');
  windows.show(new Map([['b', () => new Promise<string>(() => {})]]));
  assert.equal(windows.state.error, '');
  assert.deepEqual([...windows.state.pending], ['b']);
});

test('a window shown again after being dropped is asked again', async () => {
  const windows = new ChartWindows<number>(() => {});
  let asked = 0;
  const load = () => { asked++; return Promise.resolve(asked); };
  windows.show(new Map([['a', load]]));
  await settle();
  windows.show(new Map());
  assert.deepEqual(windows.state.windows, {});
  windows.show(new Map([['a', load]]));
  await settle();
  assert.equal(asked, 2);
  assert.deepEqual(windows.state.windows, { a: 2 });
});

test('the raw scatter says it is loading, keeps the earlier period of its series meanwhile, and drops a stale answer', async () => {
  let state: ScatterState | null = null;
  const scatter = new ScatterLoader((next) => { state = next; });
  const points = (...at: number[]): RawSamples => rawSamples(at.map((ms) => [ms, 1000, true]));
  const wide = deferred<RawSamples>(), narrow = deferred<RawSamples>();
  scatter.select('INVITE', () => wide.promise);
  assert.equal(scatter.state.loading, true);
  assert.equal(scatter.state.message, LOADING_SAMPLES);
  wide.resolve(points(1, 2));
  await settle();
  assert.equal(scatter.state.loading, false);
  assert.equal(scatter.state.points.get('INVITE')?.length, 2);
  // Zoomed in: the period before stays shown while the new one loads.
  const stale = deferred<RawSamples>();
  scatter.select('INVITE', () => stale.promise);
  scatter.select('INVITE', () => narrow.promise);
  assert.equal(scatter.state.loading, true);
  assert.equal(scatter.state.points.get('INVITE')?.length, 2);
  narrow.resolve(points(2));
  await settle();
  stale.resolve(points(5, 6, 7));
  await settle();
  assert.deepEqual(scatter.state.points.get('INVITE'), points(2));
  assert.equal(state, scatter.state);
  // Another series starts empty; an empty answer says there are none.
  scatter.select('ACK', () => Promise.resolve(points()));
  assert.equal(scatter.state.points.size, 0);
  await settle();
  assert.equal(scatter.state.message, NO_SAMPLES);
  scatter.select('ACK', () => Promise.reject('store unavailable'));
  await settle();
  assert.deepEqual([scatter.state.loading, scatter.state.message], [false, 'store unavailable']);
  scatter.select(null, null);
  assert.deepEqual([scatter.state.loading, scatter.state.points.size], [false, 0]);
});
