import assert from "node:assert/strict";
import test from "node:test";
import type { Tick } from "../src/lib/backend.ts";
import { formatChartMetric, rangePercentiles, runSeries, selectTicks, timingDigits } from "../src/lib/live-chart.ts";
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
test("transactions have their own throughput and weighted duration even with the same request name", () => {
  const first=tick(2,4,10);
  first.rows.push({kind:"transaction",name:"Cart",count:2,avgMs:75,maxMs:90,errors:0});
  const {charts}=runSeries([first,tick(3,0,0)]);
  assert.deepEqual(charts[0].series.map(s=>s.values),[[2,0],[10,null]]);
  assert.deepEqual(charts[4].series,[{name:"Cart",unit:"ms",avg:75,min:null,max:90,values:[75,null]}]);
  assert.deepEqual(charts[5].series,[{name:"Cart",unit:"TPS",avg:2/3,values:[1,0]}]);
});
test("a short final flush joins the preceding interval without a throughput spike",()=>{
  const a=tick(1,80,50), b=tick(1.01,20,100);
  a.rows[0].errors=2; b.rows[0].errors=3; b.finished=true;
  const graph=runSeries([a,b],1);
  assert.deepEqual(graph.times,[1.01]);
  assert.deepEqual(graph.charts[0].series[0].values,[100/1.01]);
  assert.deepEqual(graph.charts[0].series[1].values,[60]);
  assert.deepEqual(graph.charts[1].series[1].values,[5]);
});
test("auto budgets points across many series and a manual interval overrides it",()=>{
  const ticks=Array.from({length:180},(_,i)=>tick(i+1,1,5));
  for(const t of ticks)t.rows=Array.from({length:80},(_,i)=>({...t.rows[0],name:String(i)}));
  assert.equal(runSeries(ticks).width,5);
  const manual = runSeries(ticks,60);
  assert.equal(manual.width,60);
  assert.equal(manual.autoWidth,5);
  assert.equal(manual.times.length,3);
});

test("elapsed and wall clock axes use readable intervals across minute boundaries",async()=>{
  const {timeAxis,timeLabel}=await import("../src/lib/chart-time.ts");
  const origin=new Date(2026,0,1,10,59,58,350).getTime();
  const relative=timeAxis([0,62],origin,false);
  assert.deepEqual(relative.map(t=>t.label),["0s","15s","30s","45s","1m"]);
  const wall=timeAxis([0,6],origin,true);
  assert.ok(wall.length>=5);
  assert.ok(wall.every(t=>(origin+Math.round(t.seconds*1000))%1000===0));
  assert.equal(timeLabel(60.5,origin,false,true),"1m 0.5s");
});

test("legend latency uses individual sample extrema and a count-weighted average", () => {
  const first = tick(1, 3, 1.234), second = tick(3, 1, 8);
  Object.assign(first.rows[0], {minMs: 0.112, maxMs: 2.59});
  second.rows[0].minMs = 8;
  for (const width of [1, 10]) {
    const {charts} = runSeries([first, second], width);
    const latency = charts[2].series[0];
    assert.deepEqual([latency.min, latency.avg, latency.max], [0.112, (3*1.234+8)/4, 8]);
    assert.equal(charts[3].series[0].avg, 4/3);
  }
});

test("millisecond charts round the weighted average after combining intervals", () => {
  const ticks = [tick(1, 100, 1.49), tick(2, 10, 2.49)];
  const millisecond = runSeries(ticks, 5, null, "milliseconds").charts[2].series[0];
  assert.equal(millisecond.avg, 2);
  assert.deepEqual(millisecond.values, [2]);
  const microsecond = runSeries(ticks, 5, null, "microseconds").charts[2].series[0];
  assert.ok(Math.abs(microsecond.avg! - (100 * 1.49 + 10 * 2.49) / 110) < 1e-9);
});

test("chart labels use the selected latency precision and one fixed RPS decimal", () => {
  const milliseconds = timingDigits("milliseconds"), microseconds = timingDigits("microseconds");
  const decimal = (1.1).toLocaleString().replace(/\p{Number}/gu, "");
  const digit = (value: number) => value.toLocaleString();
  assert.equal(formatChartMetric(2.035, "ms", milliseconds), digit(2));
  assert.equal(formatChartMetric(2.035, "ms", microseconds), `${digit(2)}${decimal}${digit(0)}${digit(3)}${digit(5)}`);
  assert.equal(formatChartMetric(2, "RPS", milliseconds), `${digit(2)}${decimal}${digit(0)}`);
  assert.equal(formatChartMetric(2.16, "RPS", microseconds), `${digit(2)}${decimal}${digit(2)}`);
});

test("zoom uses overlapping reporting intervals and recalculates weighted chart stats", () => {
  const samples = [tick(10, 10, 990), tick(11, 2, 20), tick(12, 8, 100), tick(13, 100, 500)];
  assert.equal(selectTicks(samples, [11.1, 11.9]).ticks.length, 1);
  const selected = selectTicks(samples, [10, 11.9]);
  assert.deepEqual(selected, { start: 10, ticks: samples.slice(1, 3) });
  const chart = runSeries(selected.ticks, 1, null, "milliseconds", selected.start).charts[0];
  assert.deepEqual(chart.series.map(s => s.avg), [5, 84]);
  assert.equal(selectTicks(samples, [14, 15]).ticks.length, 0);
});

test("zoom percentiles use the combined bucket counts and reject incomplete histograms", () => {
  const bins = new Map([[99, 1], [5, 10], [50, 9]]);
  assert.deepEqual(rangePercentiles(bins, 20), { p50Ms: 5, p95Ms: 50, p99Ms: 99 });
  assert.ok(Number.isNaN(rangePercentiles(bins, 21).p50Ms));
});

test("the first raw response previews latency until a request window replaces it", async () => {
  const { firstRawResponse } = await import("../src/lib/live-chart.ts");
  const preview = firstRawResponse([
    { kind: "transaction", name: "Group", points: [[1010, 9000]] },
    { kind: "request", name: "Later", points: [[1090, 60000]] },
    { kind: "request", name: "Cart", points: [[1050, 48001, false]] },
  ], 1000);
  assert.deepEqual(preview, { name: "Cart", seconds: 0.05, ms: 48.001 });
  for (const ticks of [[], [{ ...tick(1, 0, 0), rows: [] }]]) {
    const { charts } = runSeries(ticks, 1, preview);
    assert.deepEqual(charts[2].times, [0.05]);
    assert.deepEqual(charts[2].series[0].values, [48.001]);
    assert.deepEqual(charts[0].series.map(s => s.values), [[null], [48.001]]);
    assert.deepEqual(charts[3].series, []);
  }
  const ticks = [tick(1, 4, 25)];
  assert.deepEqual(runSeries(ticks, 1, preview), runSeries(ticks, 1));
});

test("custom timings have their own series even with the same request name", () => {
  const first = tick(1, 1, 10);
  first.rows.push({kind:"custom", name:"Cart", count:2, avgMs:42, maxMs:50, errors:0});
  const {charts} = runSeries([first]);
  assert.deepEqual(charts[0].series.map(s => s.values), [[1], [10]]);
  assert.deepEqual(charts.find(c => c.title === "Custom sample response time")?.series[0].values, [42]);
});
