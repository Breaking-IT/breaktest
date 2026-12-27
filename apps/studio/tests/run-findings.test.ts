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

test("entry profile changes only warn when both profiles were recorded", () => {
  const run = (profile?: string) => ({metadata:{},scenario:{loadFormat:1,profile:"base",workloads:[{name:"A",flow:"a",profile}]}});
  assert.deepEqual(comparisonWarnings(run("base"),run("big")), [["A · Profile","base","big"]]);
  assert.deepEqual(comparisonWarnings(run(),run("big")), []);
  assert.deepEqual(comparisonWarnings(run("base"),run()), []);
});

test("legacy workloads match by name first and then by normalized flow exactly once", () => {
  const id = "breaktest.config.ts#a";
  const old = {metadata:{},scenario:{sequence:true,workloads:[
    {name:id,flow:id,newUserEachIteration:false},
    {name:"Named",flow:id},
    {name:"Old B",flow:"b"}
  ]}};
  const current = {metadata:{},scenario:{sequence:true,loadFormat:1,workloads:[
    {name:"Named",flow:id,profile:"base"},
    {name:"A",flow:id,profile:"big",pacing:"2s",newUserEachIteration:true},
    {name:"B",flow:"b",profile:"base"}
  ]}};
  const format = ["Load cannot be compared exactly","Legacy summary","Schedule v1"];
  assert.deepEqual(comparisonWarnings(old,current), [format]);
  assert.deepEqual(comparisonWarnings(current,old), [[format[0],format[2],format[1]]]);
  const removed = structuredClone(current);
  removed.scenario.workloads.splice(1,1);
  assert.deepEqual(comparisonWarnings(old,removed), [format,[id,"Present","Absent"]]);
  assert.deepEqual(comparisonWarnings(removed,old).slice(1),[[id,"Absent","Present"]]);
  const fewer = structuredClone(current);
  fewer.scenario.workloads.pop();
  assert.deepEqual(comparisonWarnings(old,fewer), [format,["Old B","Present","Absent"]]);
  const local = structuredClone(old);
  local.scenario.workloads[0] = {name:"A",flow:id+"\nprofile other"};
  assert.deepEqual(comparisonWarnings(local,current),[format]);
  const renamed = structuredClone(current);
  renamed.scenario.workloads[1].name = "Different";
  assert.deepEqual(comparisonWarnings(current,renamed).slice(1), [["A","Present","Absent"],["Different","Absent","Present"]]);
});
