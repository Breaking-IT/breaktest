import assert from "node:assert/strict";
import test from "node:test";
import type { Tick } from "../src/lib/backend.ts";
import { runSeries } from "../src/lib/live-chart.ts";
const tick = (seconds:number, count:number, avgMs:number):Tick => ({
  type:"tick", seconds, users:4, requests:count, errors:0,
  rows:[{kind:"request", name:"Cart", count, avgMs, maxMs:avgMs, errors:0}],
});
test("RPS uses elapsed time and latency gaps differ from zero throughput", () => {
  const { times, charts } = runSeries([tick(2,4,100), tick(3,0,0)]);
  assert.deepEqual(times,[2,3]);
  assert.deepEqual(charts[0].series.map(s=>s.values),[[2,0],[100,null]]);
  assert.deepEqual(charts[1].series[0].values,[4,4]);
  assert.deepEqual(charts[2].series[0].values,[100,null]);
  assert.deepEqual(charts[3].series[0].values,[2,0]);
});
test("a long run preserves its full range and weights latency by request count", () => {
  const ticks = Array.from({length:1200},(_,i)=>tick(i+1,i%2?3:1,i%2?100:20));
  const {times,charts} = runSeries(ticks);
  assert.equal(times.length,600);
  assert.equal(times.at(-1),1200);
  assert.equal(charts[0].series[1].values[0],80);
});
