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
