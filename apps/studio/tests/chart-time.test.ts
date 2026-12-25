import assert from "node:assert/strict";
import test from "node:test";
import { showsMilliseconds, tickLabelWidth, timeAxis, type TimeRange } from "../src/lib/chart-time.ts";

/** Whether neighbouring tick labels, centred on their positions in a plot `width` wide, keep a gap. */
function fits(range:TimeRange, width:number, ticks:{seconds:number;label:string}[]) {
  const x = (s:number) => width*(s-range[0])/(range[1]-range[0]);
  return ticks.every((t,i) => i === 0 ||
    x(t.seconds)-tickLabelWidth(t.label)/2 >= x(ticks[i-1].seconds)+tickLabelWidth(ticks[i-1].label)/2);
}

test("without a width the time axis keeps its span-based ticks", () => {
  assert.deepEqual(timeAxis([0,90],0,false).map(t=>t.label), ["0s","15s","30s","45s","1m","1m 15s","1m 30s"]);
  assert.deepEqual(timeAxis([0,90],0,false,1000), timeAxis([0,90],0,false));
});

test("a narrow plot gets fewer time labels that do not overlap", () => {
  const range:TimeRange = [0,125];
  const wide = timeAxis(range,0,false);
  assert.equal(fits(range,100,wide), false, "the span-based ticks collide at 100px");
  for (const width of [60,120,200,320]) {
    const ticks = timeAxis(range,0,false,width);
    assert.ok(ticks.length >= 1 && ticks.length <= wide.length, `${width}px: ${ticks.length} ticks`);
    assert.ok(fits(range,width,ticks), `${width}px: ${ticks.map(t=>t.label).join(", ")}`);
  }
  assert.deepEqual(timeAxis(range,0,false,120).map(t=>t.label), ["0s","1m","2m"]);
});

test("clock labels and sub-second ranges thin out too", () => {
  const startMs = Date.UTC(2026,10,30,14,4,46);
  const clock = timeAxis([0,125],startMs,true,150);
  assert.ok(clock.length >= 1 && fits([0,125],150,clock), clock.map(t=>t.label).join(", "));
  const fine = timeAxis([0,2],0,false,80);
  assert.ok(fine.length >= 1 && fits([0,2],80,fine), fine.map(t=>t.label).join(", "));
});

test("a plot too narrow for two labels still ends with one tick", () => {
  assert.equal(timeAxis([0,3600],0,false,5).length, 1);
  assert.equal(timeAxis([10,10],0,false,5).length, 1);
});

test("moments are named to the millisecond once the points are closer than a second", () => {
  const every = (step:number, n:number) => Array.from({length:n},(_,i)=>i*step);
  assert.equal(showsMilliseconds([10,11],[]), true);
  assert.equal(showsMilliseconds([0,60],every(.1,1000)), true);
  assert.equal(showsMilliseconds([0,60],every(1,100)), false);
  // Servers polled once a second drift a little below it.
  assert.equal(showsMilliseconds([0,60],every(.98,100)), false);
  assert.equal(showsMilliseconds([0,60],[5]), false);
});
