import test from "node:test";
import assert from "node:assert/strict";
import { runWarnings, runDetails } from "../src/lib/run-findings.ts";
import type { Tick,Summary } from "../src/lib/backend.ts";

test("generator warnings normalize CPU by capacity and show load shortfalls",()=>{
  const tick = {droppedArrivals:7,logicalCpus:4,resources:{generator_cpu_percent:110,
    "worker:cpu_capacity":2,"worker:generator_cpu_percent":192}} as unknown as Tick;
  const messages = runWarnings([tick],{interrupted:2} as Summary);
  assert.equal(messages.length,3);
  assert.match(messages.join(" "),/7 dropped arrivals.*2 interrupted.*worker reached 96%/);
  assert.deepEqual(runWarnings([],null),[]);
  assert.deepEqual(runDetails(null),[]);
});

import { comparisonWarnings } from "../../../crates/bt-report/assets/compatibility.mjs";

test("comparison identifies settings by workload name and distinguishes missing snapshots", () => {
  const checkout = {name:"Checkout",open:false,load:"5 users",newUserEachIteration:false};
  const browse = {...checkout,name:"Browse"};
  const a = {metadata:{keepAlive:false,generators:1},scenario:{durationSeconds:30,workloads:[checkout,browse]}};
  const b = structuredClone(a);
  b.scenario.workloads.reverse();
  assert.deepEqual(comparisonWarnings(a,b),[]);
  b.metadata.keepAlive=true;
  b.metadata.generators=2;
  b.scenario.workloads[1].newUserEachIteration=true;
  b.scenario.durationSeconds=60;
  assert.deepEqual(comparisonWarnings(a,b),[
    ["Generators","1","2"],["HTTP keep-alive","Disabled","Enabled"],
    ["Duration limit (s)","30","60"],["Checkout · User lifecycle","Returning user","Fresh user"]
  ]);
  assert.deepEqual(comparisonWarnings({},a),[
    ["Execution settings","Unavailable","Recorded"],["Workload settings","Unavailable","Recorded"]
  ]);
  assert.equal(comparisonWarnings({},{}).length,2);
});

test("legacy load wording does not imply a schedule change, but two detailed ramps can differ", () => {
  const metadata = {version:"same"};
  const old = {metadata, scenario:{workloads:[
    {name:"A", open:false, load:"4 users, ramp-up 1s"},
    {name:"B", open:true, load:"arrivals up to 5/s"}
  ]}};
  const current = {metadata, scenario:{loadFormat:1, workloads:[
    {name:"A", open:false, load:"4 users, ramp 1s"},
    {name:"B", open:true, load:"5/s"}
  ]}};
  assert.deepEqual(comparisonWarnings(old,current), [
    ["Load cannot be compared exactly","Legacy summary","Schedule v1"]
  ]);
  assert.deepEqual(comparisonWarnings(current,old), [
    ["Load cannot be compared exactly","Schedule v1","Legacy summary"]
  ]);
  const changed = structuredClone(current);
  changed.scenario.workloads[0].load = "4 users, ramp 5s";
  assert.deepEqual(comparisonWarnings(current,changed), [
    ["A · Load","4 users, ramp 1s","4 users, ramp 5s"]
  ]);
});
