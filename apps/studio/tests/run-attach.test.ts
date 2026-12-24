import assert from "node:assert/strict";
import test from "node:test";
import type { Tick } from "../src/lib/backend.ts";
import { generatorTicks, monotonic, restoreCharts, RunFeed, runPlace } from "../src/lib/run-attach.ts";
import { standaloneMetricClock } from "../src/lib/live-chart.ts";

const tick = (seconds: number, at = Date.now()): Tick & { at: number } =>
  ({ type: "tick", at, seconds, users: 1, requests: 1, errors: 0, rows: [] });

test("a run in Results is followed here, written elsewhere, or ended", () => {
  const running = { id: "bt-1", status: "unfinalized" };
  assert.equal(runPlace(running, "bt-1"), "live");
  assert.equal(runPlace(running, "bt-2"), "elsewhere");
  assert.equal(runPlace(running, null), "elsewhere");
  for (const status of ["finished", "stopped", "failed", "interrupted", "unreadable"])
    assert.equal(runPlace({ id: "bt-1", status }, "bt-1"), "saved", status);
});

test("events that arrive while a run is looked up follow it once, in order", () => {
  const seen: string[] = [];
  const feed = new RunFeed();
  const receive = (name: string, seq?: number) => feed.receive(() => seen.push(name), seq);
  receive("restored", 7);
  receive("next", 8);
  receive("exit");
  assert.deepEqual(seen, []);
  feed.release(7);
  receive("live", 9);
  assert.deepEqual(seen, ["next", "exit", "live"]);
});

test("without a run under way its last events are dropped, others are not", () => {
  const seen: string[] = [];
  const feed = new RunFeed();
  feed.receive(() => seen.push("ended"), 3);
  feed.receive(() => seen.push("generators"));
  feed.release();
  assert.deepEqual(seen, ["generators"]);
});

test("events are held back again while another run is taken over", () => {
  const seen: string[] = [];
  const feed = new RunFeed();
  feed.release();
  feed.hold();
  feed.receive(() => seen.push("in the run so far"), 11);
  feed.receive(() => seen.push("next"), 12);
  assert.deepEqual(seen, []);
  feed.release(11);
  assert.deepEqual(seen, ["next"]);
});

test("restored charts keep the clock of the first measurement", () => {
  const now = Date.now();
  // The older ticks were merged, so the first one left ends well after the start.
  const { ticks, clock } = restoreCharts({ origin: 2, ticks: { "": [tick(32, now - 10_000), tick(42, now)] } });
  assert.deepEqual(ticks.map((t) => t.seconds), [30, 40]);
  assert.ok(!("at" in ticks[0]));
  assert.equal(clock!.engineSeconds, 2);
  assert.ok(Math.abs(clock!.zeroAt - (monotonic(now) - 40_000)) < 50);
  // The next live tick goes on from there.
  const next = standaloneMetricClock(clock, 43, performance.now() + 1000);
  assert.equal(43 - next.engineSeconds, 41);
});

test("a run without measurements has no clock yet", () => {
  assert.deepEqual(restoreCharts({ origin: null, ticks: {} }), { ticks: [], clock: null });
});

test("the generators' ticks are restored in the order they were measured", () => {
  const run = { ticks: { a: [tick(1), tick(3)], b: [tick(2)] } };
  assert.deepEqual(generatorTicks(run).map(({ id, tick }) => [id, tick.seconds]), [["a", 1], ["b", 2], ["a", 3]]);
});
