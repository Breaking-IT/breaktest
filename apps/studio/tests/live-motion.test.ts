import assert from "node:assert/strict";
import test from "node:test";
import { standaloneMetricClock, liveSegment, liveViewport } from "../src/lib/live-chart.ts";

test("the newest segment advances every frame between one-second reports", () => {
  const times = [0, 1, 2];
  const frames = Array.from({ length: 61 }, (_, i) => liveSegment(times, 2 + i / 60));
  assert.equal(frames[0].fraction, 0);
  assert.deepEqual(frames[30], { time: 1.5, fraction: 0.5 });
  assert.equal(frames[60].fraction, 1);
  assert.ok(frames.every((f, i) => !i || f.fraction > frames[i - 1].fraction));
  assert.deepEqual(liveSegment([...times, 3], 3), { time: 2, fraction: 0 });
});

test("a later generator revising a bucket does not restart the segment", () => {
  const at = liveSegment([1, 2], 2.45);
  const revised = liveSegment([1, 2.07], 2.45);
  assert.equal(revised.time, at.time);
  assert.ok(revised.fraction > 0.4);
  assert.equal(liveSegment([1, 2.07], 3.2).time, 2.07);
});

test("a stalled stream stops at its last reading while the viewport advances", () => {
  const edges = Array.from({ length: 360 }, (_, i) => liveViewport(0.1 + i / 60, true));
  assert.ok(edges.every((edge, i) => !i || edge > edges[i - 1]));
  assert.deepEqual(liveSegment([1, 2], 6), { time: 2, fraction: 1 });
  assert.ok(liveViewport(6, true) > 5);
});

test("initial, static, zoomed and reduced-motion views use measured points", () => {
  assert.deepEqual(liveSegment([0.05], 0.05), { time: 0.05, fraction: 1 });
  assert.deepEqual(liveSegment([1, 2]), { time: 2, fraction: 1 });
  assert.equal(liveViewport(2, false), 2);
});

test("the startup viewport accelerates smoothly without an abrupt gear change", () => {
  const edges = Array.from({length: 181}, (_, i) => liveViewport(i / 60, true));
  assert.ok(edges[0] >= 1);
  const speeds = edges.slice(1).map((edge, i) => (edge - edges[i]) * 60);
  assert.ok(speeds.every((v, i) => v > 0 && (!i || Math.abs(v - speeds[i-1]) < 0.02)));
  assert.ok(edges.every((edge, i) => edge >= i / 60 - 0.9 - 1e-9));
});

test("standalone ticks catch up after a delayed first batch without rewinding", () => {
  const first = standaloneMetricClock(null, 4, 5000);
  const caughtUp = standaloneMetricClock(first, 6, 5010);
  assert.deepEqual(caughtUp, { engineSeconds: 4, zeroAt: 3010 });
  assert.equal(standaloneMetricClock(caughtUp, 7, 6500), caughtUp);
});
