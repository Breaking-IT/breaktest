import { test } from "node:test";
import assert from "node:assert/strict";
import { GeneratorTimeline } from "../src/lib/generator-timeline.ts";
import { runSeries } from "../src/lib/live-chart.ts";
import type { Tick } from "../src/lib/backend.ts";

function sample(seconds: number, requests: number, users = 2): Tick {
  return {
    type: "tick",
    seconds,
    requests,
    errors: 0,
    users,
    sentBytes: 64,
    receivedBytes: 128,
    resources: {
      generator_cpu_percent: 70,
      generator_rss_bytes: 1024 ** 2,
      generator_sent_bytes_per_second: 2048,
      generator_received_bytes_per_second: 4096,
    },
    rows: [
      {
        kind: "request",
        name: "fetch",
        count: 2,
        errors: 0,
        avgMs: 10,
        minMs: 8,
        maxMs: 12,
        p95Ms: 12,
      },
    ],
  };
}
test("a late generator fills its original interval without rewinding the other generators", () => {
  const stream = new GeneratorTimeline();
  stream.add("west", 2, sample(1, 2));
  stream.add("west", 2, sample(2, 4));
  const before = stream.snapshot();
  stream.add("east", 4, sample(1.02, 2, 4));
  stream.add("east", 4, sample(1.02, 2, 4));
  const ticks = stream.snapshot();
  assert.deepEqual(
    ticks.map((t) => [t.seconds, t.requests, t.users]),
    [
      [1.02, 4, 6],
      [2, 6, 6],
    ],
  );
  assert.equal(before[0].requests, 2);
  assert.equal(ticks[0].rows.length, 2);
  assert.equal(ticks[0].rows[0].p95Ms, undefined);
  assert.equal(ticks[0].sentBytes, 128);
  stream.add("east", 4, sample(2.01, 4, 0));
  assert.equal(stream.snapshot().at(-1)?.users, 2);
});
test("the first live point follows the latest measurement while startup packets arrive", () => {
  const stream = new GeneratorTimeline();
  stream.add("west", 2, sample(0.08, 2));
  assert.deepEqual(runSeries(stream.snapshot()).times, [0.08]);
  stream.add("east", 4, sample(0.04, 2));
  assert.deepEqual(runSeries(stream.snapshot()).times, [0.08]);
  stream.add("west", 2, sample(1, 4));
  assert.deepEqual(runSeries(stream.snapshot()).times, [0.08, 1]);
  stream.add("east", 4, sample(1.01, 5));
  stream.add("west", 2, sample(2, 6));
  assert.deepEqual(runSeries(stream.snapshot()).times, [0.08, 1.01, 2]);
  assert.equal(stream.snapshot().at(-1)?.requests, 11);
});
test("timer jitter on either side of one second keeps consecutive points distinct", () => {
  const stream = new GeneratorTimeline();
  for (const second of [0.998, 2.003, 2.999, 4.001])
    stream.add("west", 2, sample(second, Math.round(second) * 2));
  assert.deepEqual(runSeries(stream.snapshot()).times, [0.998, 2.003, 2.999, 4.001]);
  assert.deepEqual(runSeries(stream.snapshot(), 2).times, [2.003, 4.001]);
});
test("charts separate CPU capacity, memory and throughput by generator ID", () => {
  const stream = new GeneratorTimeline();
  stream.add("a", 0.5, sample(1, 2));
  stream.add("b", 8, sample(1, 2));
  const charts = runSeries(stream.snapshot()).charts;
  const lines = (key: string) => charts.find((c) => c.key === key)!.series;
  assert.deepEqual(
    lines("cpu").map((s) => [s.name, s.cpuCapacity, s.values]),
    [
      ["a", 0.5, [70]],
      ["b", 8, [70]],
    ],
  );
  assert.deepEqual(
    lines("memory").map((s) => s.values),
    [[1], [1]],
  );
  assert.deepEqual(
    lines("network").map((s) => s.values),
    [[2], [4], [2], [4]],
  );
});
test("long runs preserve totals when earlier intervals are compacted", () => {
  const stream = new GeneratorTimeline();
  for (let second = 1; second <= 900; second++) {
    for (const id of ["a", "b"]) stream.add(id, 4, sample(second, second * 2));
  }
  const ticks = stream.snapshot();
  assert.ok(ticks.length <= 720);
  assert.equal(ticks.at(-1)?.requests, 3600);
  assert.equal(
    ticks.flatMap((t) => t.rows).reduce((n, r) => n + r.count, 0),
    3600,
  );
});
