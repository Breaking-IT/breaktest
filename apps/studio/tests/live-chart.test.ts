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
test("transactions have their own throughput and weighted duration even with the same request name", () => {
  const first=tick(2,4,10);
  first.rows.push({kind:"transaction",name:"Cart",count:2,avgMs:75,maxMs:90,errors:0});
  const {charts}=runSeries([first,tick(3,0,0)]);
  assert.deepEqual(charts[0].series.map(s=>s.values),[[2,0],[10,null]]);
  assert.deepEqual(charts[4].series,[{name:"Cart",unit:"ms",values:[75,null]}]);
  assert.deepEqual(charts[5].series,[{name:"Cart",unit:"TPS",values:[1,0]}]);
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
  assert.equal(runSeries(ticks,60).times.length,3);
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
