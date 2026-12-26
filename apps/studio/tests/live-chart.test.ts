import assert from "node:assert/strict";
import test from "node:test";
import type { RunDetail, Tick } from "../src/lib/backend.ts";
import { axisStep, isGeneratorChart, applyObservedTimings, dashboardMessages, dashboardRequests, latestRequestValues, stackStats, stackedLines, isolatedPoints, metricLabel, timeSeries, needsChartWindow, chartIntervals, compactLiveTicks, formatChartMetric, inThroughputUnit, rangePercentiles, runSeries, selectTicks, throughputInBits, throughputPeak, throughputUnit, timingDigits } from "../src/lib/live-chart.ts";
import { comparisonGraphs, refineComparisonRun } from "../src/lib/run-comparison.ts";
const tick = (seconds:number, count:number, avgMs:number):Tick => ({
  type:"tick", seconds, users:4, requests:count, errors:0,
  rows:[{kind:"request", name:"Cart", count, avgMs, maxMs:avgMs, errors:0}],
});
test("RPS uses elapsed time and latency gaps differ from zero throughput", () => {
  const { times, charts } = runSeries([tick(2,4,100), tick(3,0,0)]);
  assert.deepEqual(charts.slice(0,2).map(chart=>chart.key),["load-overview","request-overview"]);
  assert.deepEqual(times,[0,3]);
  assert.deepEqual(charts[1].series.map(s=>s.values),[[2,0],[100,null]]);
  assert.deepEqual(charts[0].series[0].values,[4,4]);
  assert.deepEqual(charts[2].series[0].values,[100,null]);
  assert.deepEqual(charts[3].series[0].values,[2,0]);
});
test("a long run preserves its full range and weights latency by request count", () => {
  const ticks = Array.from({length:1200},(_,i)=>tick(i+1,i%2?3:1,i%2?100:20));
  const {times,charts,end} = runSeries(ticks);
  assert.equal(times.length,600);
  assert.equal(times.at(-1),1200);
  assert.equal(end,1200);
  assert.equal(charts[1].series[1].values[0],80);
});
test("partial startup reports fill the zero-second bucket once and later series keep their actual start", () => {
  const first = tick(0.08, 1, 12), full = tick(1.02, 3, 4), later = tick(2.02, 1, 30);
  later.rows[0].name = "Checkout";
  const graph = runSeries([first, full, later], 1);
  assert.deepEqual(graph.starts, [0, 1.02]);
  assert.deepEqual(graph.times, [0, 2.02]);
  assert.equal(graph.end, 2.02);
  assert.deepEqual(graph.charts[2].series.map(s => [s.name, s.values]), [
    ["Cart", [6, null]], ["Checkout", [null, 30]],
  ]);
});
test("the first VU starts the axis without adding a throughput or latency point", () => {
  const first = {...tick(0,0,0), startup:true, users:1, rows:[]};
  const waiting = runSeries([first]);
  assert.deepEqual(waiting.times,[0]);
  assert.deepEqual(waiting.charts[1].times,[]);
  assert.deepEqual(waiting.charts[0].series[0].values,[1]);
  const reports = [first,tick(1,4,5),tick(2,10,16)];
  const {times,charts} = runSeries(reports);
  assert.deepEqual(times,[0,1,2]);
  assert.deepEqual(charts[1].series.map(s=>s.values),[[null,4,10],[null,5,16]]);
  assert.deepEqual(charts[3].series[0].values,[null,4,10]);
  assert.equal(charts[1].series[1].avg,(20+160)/14);
});
test("transactions have their own throughput and weighted duration even with the same request name", () => {
  const first=tick(2,4,10);
  first.rows.push({kind:"transaction",name:"Cart",count:2,avgMs:75,maxMs:90,errors:0});
  const {charts}=runSeries([first,tick(3,0,0)]);
  assert.deepEqual(charts[1].series.map(s=>s.values),[[2,0],[10,null]]);
  assert.deepEqual(charts[4].series,[{name:"Cart",unit:"ms",avg:75,min:null,max:90,values:[75,null]}]);
  assert.deepEqual(charts[5].series,[{name:"Cart",unit:"TPS",avg:2/3,values:[1,0]}]);
});
test("a short final flush joins the preceding interval without a throughput spike",()=>{
  const a=tick(1,80,50), b=tick(1.01,20,100);
  a.rows[0].errors=2; b.rows[0].errors=3; b.finished=true;
  const graph=runSeries([a,b],1);
  assert.deepEqual(graph.times,[0]);
  assert.equal(graph.end,1.01);
  assert.deepEqual(graph.charts[1].series[0].values,[100/1.01]);
  assert.deepEqual(graph.charts[1].series[1].values,[60]);
  assert.deepEqual(graph.charts[0].series[1].values,[5]);
});
test("a 915-second run uses five-second buckets across many series and accepts manual intervals",()=>{
  const ticks=Array.from({length:915},(_,i)=>tick(i+1,1,5));
  for(const t of ticks)t.rows=Array.from({length:80},(_,i)=>({...t.rows[0],name:String(i)}));
  assert.equal(runSeries(ticks).width,5);
  assert.deepEqual(chartIntervals(915,5).slice(0,4),[1,2,3,5]);
  const manual = runSeries(ticks,60);
  assert.equal(manual.width,60);
  assert.equal(manual.autoWidth,5);
  assert.equal(manual.times.length,16);
});

test("elapsed and wall clock axes use readable intervals across minute boundaries",async()=>{
  const {timeAxis,timeLabel}=await import("../src/lib/chart-time.ts");
  const origin=new Date(2026,0,1,10,59,58,350).getTime();
  const relative=timeAxis([0,62],origin,false);
  assert.deepEqual(relative.map(t=>t.label),["0s","15s","30s","45s","1m"]);
  const wall=timeAxis([0,6],origin,true);
  assert.ok(wall.length>=5);
  assert.ok(wall.every(t=>(origin+Math.round(t.seconds*1000))%1000===0));
  assert.equal(timeLabel(331.29,origin,false),"5m 31s");
  assert.equal(timeLabel(59.99,origin,false),"1m");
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
  const millisecond = runSeries(ticks, 5, "milliseconds").charts[2].series[0];
  assert.equal(millisecond.avg, 2);
  assert.deepEqual(millisecond.values, [2]);
  const microsecond = runSeries(ticks, 5, "microseconds").charts[2].series[0];
  assert.ok(Math.abs(microsecond.avg! - (100 * 1.49 + 10 * 2.49) / 110) < 1e-9);
});

test("chart labels use the selected latency precision and one fixed RPS decimal", () => {
  const milliseconds = timingDigits("milliseconds"), microseconds = timingDigits("microseconds");
  const decimal = (1.1).toLocaleString().replace(/\p{Number}/gu, "");
  const digit = (value: number) => value.toLocaleString();
  assert.equal(formatChartMetric(2.035, "ms", milliseconds), digit(2));
  assert.equal(formatChartMetric(2.035, "ms", microseconds), `${digit(2)}${decimal}${digit(0)}${digit(3)}${digit(5)}`);
  assert.equal(formatChartMetric(2, "RPS", milliseconds), `${digit(2)}${decimal}${digit(0)}`);
  assert.equal(formatChartMetric(20, "TPS", milliseconds), (20).toLocaleString(undefined,{minimumFractionDigits:1}));
  assert.equal(formatChartMetric(11.04, "TPS", milliseconds), (11.04).toLocaleString());
  assert.equal(formatChartMetric(2.16, "RPS", microseconds), `${digit(2)}${decimal}${digit(2)}`);
});

test("zoom uses overlapping reporting intervals and recalculates weighted chart stats", () => {
  const samples = [tick(10, 10, 990), tick(11, 2, 20), tick(12, 8, 100), tick(13, 100, 500)];
  assert.equal(selectTicks(samples, [11.1, 11.9]).ticks.length, 1);
  const selected = selectTicks(samples, [10, 11.9]);
  assert.deepEqual(selected, { start: 10, ticks: samples.slice(1, 3) });
  const chart = runSeries(selected.ticks, 1, "milliseconds", selected.start).charts[1];
  assert.deepEqual(chart.series.map(s => s.avg), [5, 84]);
  assert.equal(selectTicks(samples, [14, 15]).ticks.length, 0);
});

test("zoom percentiles use the combined bucket counts and reject incomplete histograms", () => {
  const bins = new Map([[99, 1], [5, 10], [50, 9]]);
  const values = rangePercentiles(bins, 20);
  assert.equal(values.p50Ms, 27.5);
  assert.ok(Math.abs(values.p95Ms - 52.45) < 1e-10);
  assert.ok(Math.abs(values.p99Ms - 89.69) < 1e-10);
  assert.ok(Number.isNaN(rangePercentiles(new Map(), 0).p95Ms));
  assert.ok(Number.isNaN(rangePercentiles(bins, 21).p50Ms));
});

test("a run shorter than a second plots the final partial interval once", () => {
  const first = {...tick(0,0,0), startup:true, users:1, rows:[]};
  const graph = runSeries([first,{...tick(0.3,2,15), finished:true}]);
  assert.deepEqual(graph.times,[0,0.3]);
  assert.deepEqual(graph.charts[1].series[1].values,[null,15]);
  assert.equal(graph.charts[1].series[1].avg,15);
});

test("browser actions have a separate chart and leave request totals alone", () => {
  const first = tick(1, 1, 10);
  const name = "Action › click · flows/login.ts:7";
  first.rows.push({kind:"custom", name, count:2, avgMs:42, maxMs:50, errors:0});
  const view = runSeries([first]);
  assert.deepEqual(view.charts[1].series.map(s => s.values), [[1], [10]]);
  assert.deepEqual(timeSeries(view, "custom", name)?.values, [42]);
  assert.equal(view.charts.find(c => c.key === "action-duration")?.series[0].name, "click · flows/login.ts:7");
  assert.equal(metricLabel("custom", name), "click · flows/login.ts:7");
  assert.equal(metricLabel("request", name), name);
  assert.equal(metricLabel("transaction", name), name);
  assert.ok(!view.charts.some(c => c.key.startsWith("custom-")));
});

test("matching HTTP and custom timings share a weighted request line and preserve both raw series", () => {
  const first = tick(1, 1, 12);
  first.rows.push({kind:"custom", name:"Cart", count:2, avgMs:42, maxMs:50, errors:1});
  const view = runSeries([first]);
  assert.deepEqual(view.charts[1].series.map(s => s.values), [[3], [32]]);
  assert.deepEqual(view.charts[2].series.map(s => [s.name, s.values, s.max]), [["Cart", [32], 50]]);
  assert.deepEqual(view.charts[3].series.map(s => [s.name, s.values]), [["Cart", [3]]]);
  assert.equal(view.charts[0].series[1].values[0], 1);
  assert.deepEqual(latestRequestValues([first]), {rate:3,avgMs:32});
  assert.equal(dashboardRequests([first]), 3);
  assert.ok(!view.charts.some(c => c.key.startsWith("custom-")));
  const series = timeSeries(view, "custom", "Cart")!;
  assert.equal(series, timeSeries(view, "request", "Cart"));
  applyObservedTimings(view, [["custom","Cart",[[.1,34],[.6,50]]],["request","Cart",[[.2,12]]]]);
  assert.deepEqual(series.times,[.1,.2,.6]);
  assert.deepEqual(series.values,[34,12,50]);
});

test("custom-only runs contribute to live, saved and comparison charts, including zero durations", () => {
  const first = tick(2, 0, 0);
  first.rows = [
    {kind:"custom",name:"Decode",count:3,avgMs:40,maxMs:50,errors:0},
    {kind:"custom",name:"Event",count:1,avgMs:0,maxMs:0,errors:0},
    {kind:"transaction",name:"Checkout",count:1,avgMs:700,maxMs:700,errors:0},
  ];
  const run = savedRun([first]);
  run.summary.rows = first.rows.map(r => ({...r,perSecond:r.count/2,p50Ms:null,p95Ms:null,p99Ms:null,reasons:{}}));
  assert.equal(dashboardRequests(run.ticks, run.summary), 4);
  assert.deepEqual(latestRequestValues(run.ticks), {rate:2,avgMs:30});
  const view = runSeries(run.ticks, 2, "milliseconds", 0, 2, {alreadyBucketed:true});
  assert.equal(view.averageMs, 30);
  assert.deepEqual(view.charts[3].series.map(s => [s.name,s.avg]), [["Decode",1.5],["Event",.5]]);
  const compared = comparisonGraphs([run,savedRun([tick(2,2,10)])]);
  assert.deepEqual(compared.charts.find(c=>c.title==="Requests per second")?.series.map(s=>s.values),[[2],[1]]);
  assert.deepEqual(compared.charts.find(c=>c.title==="Average response time")?.series.map(s=>s.values),[[30],[10]]);
});

const savedRun = (ticks: Tick[], intervalSeconds = 1, startMs = 0): RunDetail => ({
  ticks, intervalSeconds, startMs, runErrors:[], finalStatistics:{requests:[],transactions:[]},
  summary:{type:"summary", seconds:ticks.at(-1)?.seconds ?? 0, requests:0, errors:0, rows:[], startupMs:null},
});

test("a missing finer history keeps the comparison available at the shared native interval", async () => {
  const saved = savedRun([tick(5, 10, 20)], 5);
  const fine = await refineComparisonRun(saved, 1, async end => {
    assert.equal(end, 5);
    return {ticks:[tick(1,4,10), tick(5,6,30)], width:1};
  });
  const fallback = await refineComparisonRun(saved, 1, async () => { throw new Error("Missing history"); });
  assert.equal(fallback, saved);
  assert.equal(fine.intervalSeconds, 1);
  assert.equal(comparisonGraphs([fine,fallback],1).width, 5);
  assert.equal(comparisonGraphs([fine,fine],1).width, 1);
  const partial = savedRun([tick(0.5,1,10), tick(1.5,2,20)]);
  assert.deepEqual(comparisonGraphs([partial,partial],1).charts.find(chart => chart.title === "Requests per second")?.series[0].values, [2,2]);
});

test("comparison pairs matching names by elapsed time and preserves one-sided metrics", () => {
  const first = tick(1, 4, 100), second = tick(1, 6, 70), later = tick(2, 5, 35);
  later.rows[0].name = "Checkout";
  const a = savedRun([first], 1, 1_000);
  const b = savedRun([second, later], 1, 60_000);
  const {charts, end} = comparisonGraphs([a, b]);
  assert.equal(end, 2);
  assert.deepEqual(charts.find(chart => chart.title === "Response time per request")?.series.map(s => [s.name, s.times, s.values]), [
    ["Cart (Test A)", [1], [100]],
    ["Cart (Test B)", [1, 2], [70, null]],
    ["Checkout (Test B)", [1, 2], [null, 35]],
  ]);
  const swapped = comparisonGraphs([b, a]);
  assert.deepEqual(swapped.charts.find(chart => chart.title === "Requests per second")?.series.map(s => s.values), [[6, 5], [4]]);
});

test("non-divisible saved intervals use exact buckets for both error charts", async () => {
  assert.equal(needsChartWindow(3, 2), true);
  assert.equal(needsChartWindow(1, 2), true);
  assert.equal(needsChartWindow(2, 2), false);
  assert.equal(needsChartWindow(6, 2), false);
  const errors = (seconds:number, count:number) => {
    const t = tick(seconds, count, 10);
    t.rows[0].errors = count;
    t.errorTypes = {"HTTP 404": count};
    return t;
  };
  const saved = savedRun(Array.from({length:6}, (_, i) => errors((i+1)*2, 2)), 2);
  const exact = await refineComparisonRun(saved, 3, async end => {
    assert.equal(end, 12);
    return {width:3, ticks:[3,6,9,12].map(t => errors(t, 3))};
  });
  const graph = runSeries(exact.ticks, 3, undefined, 0, exact.intervalSeconds, {alreadyBucketed:true});
  assert.deepEqual(graph.starts, [0,3,6,9]);
  for (const key of ["load-overview","error-types"]) {
    const series = graph.charts.find(c=>c.key===key)?.series.find(s=>s.unit==="errors");
    assert.deepEqual(series?.values, [3,3,3,3]);
  }
});

test("comparison uses a common interval and keeps each run's error bucket boundaries", () => {
  const first = tick(1, 4, 100), second = tick(2, 6, 50), coarse = tick(1.5, 9, 80);
  first.rows[0].errors = 1;
  second.rows[0].errors = 2;
  coarse.rows[0].errors = 4;
  const {charts, width} = comparisonGraphs([savedRun([first, second]), savedRun([coarse], 2)], 1);
  assert.equal(width, 2);
  assert.deepEqual(charts.find(chart => chart.title === "Requests per second")?.series.map(s => s.values), [[5], [6]]);
  assert.deepEqual(charts.find(chart => chart.title === "Failed samples")?.series.map(s => [s.comparison, s.times, s.values]), [
    [{side:0,starts:[0],group:"Failed samples"}, [2], [3]],
    [{side:1,starts:[0],group:"Failed samples"}, [1.5], [4]],
  ]);
});

test("compacting a long live run preserves totals and weighted latency while bounding history", async () => {
  const {compactLiveTicks} = await import("../src/lib/live-chart.ts");
  let ticks: import("../src/lib/backend.ts").Tick[] = [];
  for (let t=1; t<=10000; t++) {
    ticks.push({type:"tick",seconds:t,users:1,requests:t,errors:0,rows:[{kind:"request",name:"X",count:1,errors:0,minMs:t,maxMs:t,avgMs:t,p95Ms:t}]});
    if(ticks.length>720) ticks=compactLiveTicks(ticks);
  }
  assert.ok(ticks.length<=720);
  assert.equal(ticks.reduce((n,t)=>n+t.rows[0].count,0),10000);
  assert.equal(ticks.reduce((n,t)=>n+t.rows[0].avgMs*t.rows[0].count,0),50005000);
  assert.equal(ticks.at(-1)?.rows[0].count,1);
});

test("a DB backfill preserves live precision and repeated samples without counting overlaps twice", async () => {
  const {mergeScatterSamples} = await import("../src/lib/live-chart.ts");
  assert.deepEqual(mergeScatterSamples([[1,9000,true],[2,10000,true],[2,10000,true],[2,10000,false]], [[2,10980,true],[3,2000,true]]),
    [[1,9000,true],[2,10000,true],[2,10000,false],[2,10980,true],[3,2000,true]]);
});

test("the live scatter rolls past a full DB snapshot and keeps the newest 250k", async () => {
  const {LiveScatter, scatterLimit} = await import("../src/lib/live-chart.ts");
  assert.equal(scatterLimit, 250_000);
  const scatter = new LiveScatter();
  const history = Array.from({length: scatterLimit}, (_,i): [number, number, boolean] => [i, 1000, true]);
  scatter.snapshot(history);
  const first = scatter.append([[250001, 3000, true], [250000, 2000, true]]);
  assert.equal(first.length, scatterLimit);
  assert.equal(first[0][0], 2);
  assert.equal(first.at(-1)?.[0], 250001);
  const refreshed = scatter.snapshot(history);
  assert.equal(refreshed.length, scatterLimit);
  assert.equal(refreshed[0][0], 2);
  assert.equal(refreshed.at(-1)?.[0], 250001);
  const later = scatter.append([[249999, 1532, true], [1, 2000, false], [250001, 3000, true]]);
  assert.equal(later.length, scatterLimit);
  assert.equal(later[0][0], 3);
  assert.deepEqual(later.slice(-4), [[249999, 1532, true], [250000, 2000, true], [250001, 3000, true], [250001, 3000, true]]);
});


test("historical zoom follows the visible range and respects retained resolution", async () => {
  const {zoomWidth} = await import("../src/lib/live-chart.ts");
  assert.equal(zoomWidth([75, 77],true), .1);
  assert.equal(zoomWidth([75, 81],true), .1);
  assert.equal(zoomWidth([75, 155],true), .25);
  assert.equal(zoomWidth([75, 155],false), 1);
});

test("resource gauges, transferred bytes and failure counts survive changing chart resolution", () => {
  const ticks = Array.from({length: 725}, (_,i) => ({
    ...tick(i+1, 3, 10), sentBytes: 1024, receivedBytes: 3072,
    resources: {generator_cpu_percent: i, controller_rss_bytes: (i+1)*1048576},
    errorTypes: {"HTTP 503": 2, "Timeout": 1},
  }));
  for (const reports of [ticks, compactLiveTicks(ticks)]) {
    const charts = runSeries(reports, 600).charts;
    const values = (key:string) => charts.find(c => c.key === key)?.series.map(s => s.values);
    assert.deepEqual(values("network"), [[1,1],[3,3]]);
    assert.deepEqual(values("cpu")?.[0].at(-1),724);
    assert.deepEqual(values("memory")?.[0].at(-1),725);
    assert.deepEqual(values("error-types")?.map(row => row.reduce<number>((a,n)=>a+(n ?? 0),0)),[1450,725]);
  }
});

test("throughput unit switch scales measured rates and the duration-weighted average", () => {
  const ticks = [{...tick(1,1,1), sentBytes:1024}, tick(2,1,1), {...tick(4,1,1), sentBytes:8192}];
  const sent = runSeries(ticks,1).charts.find(c => c.key === "network")!.series[0];
  const bits = throughputInBits(sent);
  assert.equal(bits.unit, "Kibit/s");
  assert.deepEqual(bits.values, [8,null,32]);
  assert.equal(bits.avg, 24);
  assert.deepEqual(sent.values, [1,null,4]);
});

test("throughput switches to Mi and Gi once its peak reaches 1,000 of the smaller unit", () => {
  // 980,690 Kibit/s at the peak reads as Mibit/s: 957.7.
  const peak = 980_690 / 8;
  assert.deepEqual(throughputUnit(peak, true).unit, "Mibit/s");
  assert.equal(Math.round(peak * throughputUnit(peak, true).factor * 10) / 10, 957.7);
  assert.equal(throughputUnit(peak, false).unit, "MiB/s");
  // Below 1,000 Kibit/s it stays in Kibit/s; at 1,000 it switches.
  assert.equal(throughputUnit(999 / 8, true).unit, "Kibit/s");
  assert.equal(throughputUnit(1000 / 8, true).unit, "Mibit/s");
  assert.equal(throughputUnit(999, false).unit, "KiB/s");
  // Gi from 1,000 Mi; nothing past Gi.
  assert.equal(throughputUnit(1000 * 1024, false).unit, "GiB/s");
  assert.equal(throughputUnit(1e12, true).unit, "Gibit/s");
  assert.equal(throughputUnit(0, true).unit, "Kibit/s");
});

test("throughput series take the unit of their joint peak, maximums included", () => {
  const received = { name: "Received", unit: "KiB/s" as const, values: [100, null, 2048], avg: 1024, max: 4096 };
  const sent = { name: "Sent", unit: "KiB/s" as const, values: [1, 2], avg: 1.5, max: 2 };
  assert.equal(throughputPeak([received, sent, { name: "VUs", unit: "VU" as const, values: [1e9] }]), 4096);
  const unit = throughputUnit(throughputPeak([received, sent]), false);
  assert.equal(unit.unit, "MiB/s");
  const shown = inThroughputUnit(received, unit);
  assert.deepEqual(shown.values, [100 / 1024, null, 2]);
  assert.equal(shown.avg, 1);
  assert.equal(shown.max, 4);
  // Sent shares the unit, small as it is.
  assert.equal(inThroughputUnit(sent, unit).unit, "MiB/s");
  // and keeps three significant digits rather than reading 0.
  assert.equal(formatChartMetric(0.001934, "Gibit/s", 0), (0.00193).toLocaleString(undefined, { maximumSignificantDigits: 3 }));
  assert.equal(formatChartMetric(0, "Gibit/s", 0), "0");
  assert.equal(formatChartMetric(957.71, "Mibit/s", 0), (957.71).toLocaleString(undefined, { maximumFractionDigits: 2 }));
});

test("resource comparisons preserve process, side, units and missing measurements", () => {
  const a = savedRun([{...tick(1, 2, 4), resources:{generator_cpu_percent:0, controller_rss_bytes:2*1048576}}]);
  const b = savedRun([{...tick(1, 2, 4), resources:{generator_cpu_percent:24}}]);
  const {charts, resourceCharts} = comparisonGraphs([a,b]);
  assert.ok(charts.every(chart => chart.title !== "Process CPU usage" && chart.title !== "Process memory"));
  assert.deepEqual(resourceCharts.map(chart => chart.series.map(s => [s.name, s.unit, s.values])), [
    [["Load generator (Test A)", "%", [0]], ["Load generator (Test B)", "%", [24]]],
    [["BreakTest Studio (Test A)", "MiB", [2]]],
  ]);
  assert.deepEqual(comparisonGraphs([savedRun([]),savedRun([])]).resourceCharts, []);
});

test("network throughput is compared per direction and side, without lines for a run that recorded no bytes", () => {
  const a = savedRun([{...tick(1, 2, 4), sentBytes: 1024, receivedBytes: 4096}, {...tick(2, 2, 4), sentBytes: 2048, receivedBytes: 8192}]);
  const b = savedRun([{...tick(1, 2, 4), sentBytes: 3072, receivedBytes: 1024}]);
  const network = comparisonGraphs([a, b]).charts.find(chart => chart.key === "network");
  assert.equal(network?.title, "Network throughput");
  assert.deepEqual(network?.series.map(s => [s.name, s.unit, s.values, s.comparison?.side]), [
    ["Received (Test A)", "KiB/s", [4, 8], 0], ["Received (Test B)", "KiB/s", [1], 1],
    ["Sent (Test A)", "KiB/s", [1, 2], 0], ["Sent (Test B)", "KiB/s", [3], 1],
  ]);
  const unmeasured = savedRun([tick(1, 2, 4)]);
  assert.deepEqual(comparisonGraphs([a, unmeasured]).charts.find(chart => chart.key === "network")?.series.map(s => s.name),
    ["Received (Test A)", "Sent (Test A)"]);
  assert.equal(comparisonGraphs([unmeasured, unmeasured]).charts.find(chart => chart.key === "network"), undefined);
});

test("browser processes bt started appear as their own CPU and memory series, labelled by measure", async () => {
  const {BROWSER_MEMORY, BROWSER_NOT_MEASURED, browserNote} = await import("../src/lib/live-chart.ts");
  const mib = 1048576;
  const ticks = [1, 2].map(s => ({...tick(s, 2, 4), browserResources: "measured" as const,
    resources: {generator_cpu_percent: 5, generator_rss_bytes: 100*mib, browser_cpu_percent: 40*s, browser_footprint_bytes: 600*mib, browser_processes: 8}}));
  const charts = runSeries(ticks).charts;
  const cpu = charts.find(c => c.key === "cpu")!.series, memory = charts.find(c => c.key === "memory")!;
  assert.deepEqual(cpu.map(s => [s.name, s.values]), [["Load generator", [5, 5]], ["Browsers", [40, 80]]]);
  assert.match(cpu[1].description!, /All browser processes bt started/);
  assert.match(cpu[1].description!, /8 at the last sample/);
  assert.equal(memory.title, "Process memory");
  assert.deepEqual(memory.series.map(s => [s.name, s.values]), [["Load generator", [100, 100]], ["Browsers (footprint)", [600, 600]]]);
  assert.match(memory.series[1].description!, /Physical footprint \(macOS\)/);
  // Each platform's figure has its own name, and summed RSS says it overstates.
  for (const [key, name] of BROWSER_MEMORY) {
    const series = runSeries([{...tick(1, 1, 1), resources: {[key]: 2*mib}}]).charts.find(c => c.key === "memory")!.series;
    assert.deepEqual(series.map(s => [s.name, s.values]), [[name, [2]]]);
  }
  assert.match(BROWSER_MEMORY.find(m => m[0] === "browser_rss_bytes")![2], /overstates/);
  assert.equal(browserNote(ticks), undefined);
  // A browser behind --browser-endpoint: no series, and a note, from the live ticks or a saved run's summary.
  const external = [{...tick(1, 1, 1), browserResources: "external" as const, resources: {generator_cpu_percent: 3}}];
  assert.deepEqual(runSeries(external).charts.find(c => c.key === "cpu")!.series.map(s => s.name), ["Load generator"]);
  assert.equal(browserNote(external), BROWSER_NOT_MEASURED);
  assert.equal(browserNote([tick(1, 1, 1)], {browserResources: "external"}), BROWSER_NOT_MEASURED);
  // A run without a browser flow shows nothing new.
  const plain = runSeries([{...tick(1, 1, 1), resources: {generator_cpu_percent: 3}}]).charts;
  assert.equal(browserNote([tick(1, 1, 1)], {}), undefined);
  assert.ok(plain.flatMap(c => c.series).every(s => !s.name.startsWith("Browsers") && s.description === undefined));
});

test("a comparison notes the side whose browser ran elsewhere", async () => {
  const {comparisonBrowserNote} = await import("../src/lib/run-comparison.ts");
  const a = savedRun([tick(1, 1, 1)]), b = savedRun([tick(1, 1, 1)]);
  assert.equal(comparisonBrowserNote([a, b]), undefined);
  b.summary.browserResources = "external";
  assert.match(comparisonBrowserNote([a, b])!, /^Test B: browser ran elsewhere/);
});

test("action titles hide the site but raw timings retain distinct keys for duplicate selectors", () => {
  const title = 'click · Button "Login"';
  const names = [7, 12].map(line => `Action › ${title} · flows/login.ts:${line}`);
  const first = tick(1, 1, 10);
  names.forEach((name, i) => first.rows.push({kind:"custom", name, count:1, avgMs:20+i, maxMs:20+i, errors:0}));
  const view = runSeries([first]);
  for (const [i, name] of names.entries()) {
    const series = timeSeries(view, "custom", name);
    assert.equal(series?.displayName, title);
    assert.equal(metricLabel("custom", name), title);
    assert.deepEqual(series?.values, [20+i]);
    assert.ok(series?.name.endsWith(i ? "login.ts:12" : "login.ts:7"));
  }
  assert.equal(metricLabel("custom", "Action › click · Add product to cart · flows/shop.ts:42"), "click · Add product to cart");
});

test("six isolated durations get markers even when the last bucket is empty", () => {
  const times = Array.from({length: 151}, (_, i) => i);
  const values = times.map(t => t % 25 === 24 ? 24000 + t : null);
  const series = {name: "01_open_form", unit: "ms" as const, values};
  assert.deepEqual(isolatedPoints(series, times),
    [24, 49, 74, 99, 124, 149].map(time => ({time, value: 24000 + time})));
});

test("markers skip connected samples and the moving endpoint, retaining comparison times", () => {
  const series = {name: "Cart", unit: "ms" as const, values: [0, null, 2, 3, null, 4]};
  assert.deepEqual(isolatedPoints(series, [0,1,2,3,4,5]), [{time: 0, value: 0}]);
  assert.deepEqual(isolatedPoints({...series, times: [1,2,3,4,5,6]}, []),
    [{time: 1, value: 0}, {time: 6, value: 4}]);
});

test("stacked resource lines keep missing readings, hidden lines and comparison runs separate", () => {
  const line = (group:string,side:0|1,values:(number|null)[]) => ({
    name:group+side,unit:"%" as const,values,comparison:{group,side,starts:[]},
  });
  const inputs = [line("Studio",0,[1,2]),line("Studio",1,[10]),line("Generator",0,[3,null]),
    line("Generator",1,[4]),line("Browsers",0,[5,6])];
  assert.deepEqual(stackedLines(inputs,()=>true).lines.map(s=>s.values),[[1,2],[10],[4,null],[14],[9,8]]);
  assert.deepEqual(stackedLines(inputs,name=>name!=="Studio").lines[4].values,[8,6]);
  assert.deepEqual(inputs[4].values,[5,6]);
});

test("stack statistics use simultaneous totals and actual interval lengths", () => {
  const {sums}=stackedLines([
    {name:"Studio",unit:"MiB",values:[10,1,null,0]},
    {name:"Browser",unit:"MiB",values:[2,15,null,0]},
  ],()=>true);
  assert.deepEqual(stackStats(sums[0],[0,1,3,4],5), {mean:11,max:16});
  assert.deepEqual(stackStats(sums[0],[0,1,3,4],5,0.5), {mean:5.5,max:8});
  assert.deepEqual(stackStats(sums[1],[],5),{mean:null,max:null});
});

test("imported NeoLoad gauges preserve fractional values and leave RPS unchanged", () => {
  const first = tick(1, 3, 10);
  first.resources = { "neoload/Queue depth": -2.75 };
  const { charts } = runSeries([first, tick(2, 4, 20)], 1);
  assert.deepEqual(charts.find(c => c.key === "neoload/Queue depth")?.series[0].values, [-2.75, null]);
  assert.deepEqual(charts.find(c => c.key === "request-overview")?.series[0].values, [3, 4]);
});

test("NeoLoad resources keep per-host percentages and use the recorded rate period", () => {
  const first = tick(1, 3, 10);
  first.resources = {
    "neoload-monitor/cpu/Controller": 39, "neoload-monitor/cpu/Load generator localhost:7100": 20,
    "neoload-monitor/jvm/Controller": 0, "neoload-monitor/os/Controller": 82,
  };
  const { charts } = runSeries([first, tick(2, 4, 20)], 1, undefined, 0, 1, {rateSeconds:1.75});
  assert.deepEqual(charts.filter(c => c.key.startsWith("neoload-")).flatMap(c => c.series), [
    {name:"Controller", unit:"%", connectSamples:true, values:[39,null]},
    {name:"Load generator localhost:7100", unit:"%", connectSamples:true, values:[20,null]},
    {name:"Controller", unit:"%", connectSamples:true, values:[0,null]},
    {name:"Controller", unit:"%", connectSamples:true, values:[82,null]},
  ]);
  assert.equal(charts.find(c => c.key === "request-overview")?.series[0].avg, 4);
});

test("host CPU is whole-machine usage, independent of generator CPU capacity", () => {
  const t = tick(1, 1, 1);
  const host = (resources: Record<string, number>) =>
    runSeries([{...t, resources}]).charts.find(c => c.key === "host-cpu");
  assert.equal(host({generator_cpu_percent: 200}), undefined);
  assert.deepEqual(host({host_cpu_percent: 99, host_user_cpu_percent: 61, host_system_cpu_percent: 38})
    ?.series.map(s => [s.name, s.values[0]]), [["Total",99], ["User",61], ["System (kernel)",38]]);
  assert.deepEqual(host({"a:cpu_capacity": 14, "a:host_cpu_percent": 99,
    "b:cpu_capacity": 2, "b:host_cpu_percent": 99})
    ?.series.map(s => [s.name, s.values[0], s.cpuCapacity]), [["a · Total",99,undefined], ["b · Total",99,undefined]]);
});

test("live generator resources stay separate from request, load and error charts", () => {
  const sample = {...tick(1, 2, 20), resources: {
    "worker:cpu_capacity": 4, "worker:host_cpu_percent": 42,
    "worker:generator_cpu_percent": 25, "worker:generator_rss_bytes": 1000,
    "worker:generator_received_bytes_per_second": 2048,
  }};
  const keys = runSeries([sample]).charts.map(c => c.key);
  assert.deepEqual(keys.filter(isGeneratorChart), ["network", "cpu", "host-cpu", "memory"]);
  const live = keys.filter(key => !isGeneratorChart(key));
  for (const key of ["load-overview", "request-overview", "transaction-duration", "error-types"])
    assert.ok(live.includes(key));
});

test("SSE and WebSocket deliveries have their own totals and rate even when named like a request", () => {
  const first = tick(2, 100, 500);
  first.rows.push(
    {kind:"message", name:"Cart", count:600, errors:0, avgMs:0, maxMs:0},
    {kind:"message", name:"Prices / message", count:300, errors:0, avgMs:0, maxMs:0},
  );
  const run = savedRun([first], 2);
  run.summary.rows = first.rows.map(r => ({...r,perSecond:r.count/2,p50Ms:null,p95Ms:null,p99Ms:null,reasons:{}}));
  for (const summary of [null, run.summary]) {
    assert.equal(dashboardRequests(run.ticks, summary), 100);
    assert.deepEqual(dashboardMessages(run.ticks, summary), { total:900, rate:450 });
  }
  assert.deepEqual(latestRequestValues(run.ticks), { rate:50, avgMs:500 });
  const result = runSeries(run.ticks);
  assert.equal(result.averageMs, 500);
  assert.deepEqual(result.charts.find(c=>c.key==="message-rate")?.series.map(s=>[s.name,s.unit,s.values]),
    [["Cart","msg/s",[300]],["Prices / message","msg/s",[150]]]);
  assert.deepEqual(result.charts.find(c=>c.key==="request-rate")?.series.map(s=>s.values), [[50]]);
  const quiet = tick(3, 0, 0);
  assert.deepEqual(dashboardMessages([first,quiet]), {total:900,rate:0});
  assert.ok(!runSeries([quiet]).charts.some(c=>c.key==="message-rate"));
});

test("a percentage axis ends at 100 unless its values exceed it", () => {
  assert.equal(axisStep(99.1, "%"), 25);
  assert.equal(axisStep(100, "%"), 25);
  assert.ok(axisStep(3, "%") < 5);
  assert.ok(4 * axisStep(2586, "%") >= 2586);
});

test("points that arrive while no frame is drawn are all there at the next one", async () => {
  const {LiveScatter, scatterLimit} = await import("../src/lib/live-chart.ts");
  const scatter = new LiveScatter();
  scatter.queue([[0, 1000, true]]);
  assert.equal(scatter.flush().length, 1);
  for (let batch = 0; batch < 500; batch++) scatter.queue([[batch*10+1, 1000, true], [batch*10+2, 1000, true]]);
  assert.equal(scatter.flush().length, 1001);
  assert.equal(scatter.flush().length, 1001);
  scatter.queue(Array.from({length: scatterLimit*2+1}, (_,i): [number, number, boolean] => [10_000+i, 1000, true]));
  const full = scatter.flush();
  assert.equal(full.length, scatterLimit);
  assert.equal(full.at(-1)?.[0], 10_000+scatterLimit*2);
});
