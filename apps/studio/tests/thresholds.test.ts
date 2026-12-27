import assert from "node:assert/strict";
import test from "node:test";
import { testThresholds } from "../src/lib/test-thresholds.ts";
import { changeScope, evaluateThresholds, savedRules, unavailableMetric, savedVerdict, failedOnlyThresholds, failedRules, savedThresholdRuns, leftOutSeconds, storedObservations, suggestionSamples } from "../src/lib/thresholds.ts";
import type { Backend, RunDetail, RunRecord, Summary } from "../src/lib/backend.ts";

test("older results retain per-name observations without guessing pooled percentiles", () => {
  const detail = {
    summary: { rows: [] },
    finalStatistics: { transactions: [], requests: [
      { name: "Fast", count: 9, errors: 0, p95: 10, maxRpm: 9 },
      { name: "Slow", count: 1, errors: 0, p95: 80, maxRpm: 1 },
    ] },
  } as unknown as RunDetail;
  const rows = storedObservations({} as RunRecord, detail);
  const [combined, individual, fast, slow] = suggestionSamples(rows, "request");
  assert.equal(combined.count, 10);
  assert.equal(combined.values.p95Ms, undefined);
  assert.equal(fast.values.p95Ms, 10);
  assert.equal(slow.values.p95Ms, 80);
  assert.equal(individual.values.p95Ms, 80);
  assert.equal(individual.values.peakRpm, 1);
});

test("a run that only failed thresholds is not reported as an engine failure", () => {
  const failed = { passed: false, observed: 900, scope: "request", metric: "p95Ms", condition: "<=", limit: 500 };
  const summary = { type: "summary", thresholds: [failed], scriptErrors: 0 } as unknown as Summary;
  assert.equal(failedOnlyThresholds(summary, 1, true), true);
  assert.equal(failedOnlyThresholds(summary, 1, false), false, "unsaved results are a real failure");
  assert.equal(failedOnlyThresholds({ ...summary, scriptErrors: 2 }, 1, true), false);
  assert.equal(failedOnlyThresholds({ ...summary, csv: { error: "disk full" } }, 1, true), false);
  assert.equal(failedOnlyThresholds({ ...summary, thresholds: [{ ...failed, passed: true }] } as Summary, 1, true), false);
  assert.equal(failedOnlyThresholds(summary, 0, true), false);
  const limit = { passed: false, observed: 91, scope: "server", name: "db", metric: "Average CPU (%)", condition: "<=", limit: 80 };
  const limited = { ...summary, thresholds: [], serverLimits: [limit] } as Summary;
  assert.equal(failedOnlyThresholds(limited, 1, true), true);
  assert.equal(failedRules({ ...summary, serverLimits: limited.serverLimits }), 2);
});

test("a completed run with a missing threshold target can suggest limits for the samples it recorded", async () => {
  const measured = { scope: "request", name: "Login", count: 2, values: { peakRpm: 2 } };
  const api = {
    history: async () => ["no matching samples", "no successful samples", "run stopped early"].map(reason => ({
      id: reason, test: "load", status: "failed", thresholds: [{ passed: false, reason }],
    })),
    runDetail: async () => ({ summary: { thresholdBaseline: [measured] } }),
  } as unknown as Backend;
  const runs = await savedThresholdRuns(api, ".", "load");
  assert.deepEqual(runs.map(r => r.id), ["no matching samples", "no successful samples"]);
  assert.deepEqual(runs[0].observations, [measured]);
});

test("both stopped runs with saved measurements appear with the selected test first", async () => {
  const api = {
    history: async () => ["stress","smoke"].map(test => ({id:test,test,status:"stopped"})),
    runDetail: async () => ({summary:{thresholdBaseline:[{scope:"request",name:"Home",count:4,values:{p95Ms:10}}]}}),
  } as unknown as Backend;
  assert.deepEqual((await savedThresholdRuns(api,".","smoke")).map(run=>run.id), ["smoke","stress"]);
});

test("older stopped runs compare available measurements using the saved operator", () => {
  const rule = {scope:"request", metric:"p95Ms", limit:500, observed:62, passed:false, reason:"run stopped early"} as const;
  for (const [condition,expected] of [["<=",true],["<",true],[">=",false],[">",false],["==",false],["!=",true]] as const) {
    assert.equal(savedVerdict({...rule, condition}).passed, expected);
  }
  assert.equal(savedVerdict({...rule, observed:null}).reason,"no matching samples");
  assert.equal(savedVerdict({...rule, reason:"a worker failed"}).passed,false);
});

test("evaluate a previously ungraded run with the matching test’s updated rules", () => {
  const config = `export default defineProject({tests:{other:{thresholds:[]}, load:{thresholds:[
    {scope:"request",metric:"p95Ms",lte:20},
    {scope:"request",metric:"failedCount",eq:0},
    {scope:"request",name:"Login",transaction:"Visit",metric:"avgMs",gt:10},
    {scope:"transaction",name:"Missing",metric:"peakRpm",gte:5}
  ]}}});`;
  const rules = testThresholds(config, "load")!;
  assert.equal(rules.length,4);
  assert.deepEqual(testThresholds(config,"other"),[]);
  assert.equal(testThresholds(config,"deleted"),null);
  assert.equal(testThresholds(config.replace("lte:20","lte:limit()"),"load"),null);
  const rows = [
    {scope:"request",name:null,count:10,values:{p95Ms:25,failedCount:0}},
    {scope:"request",name:"Login",transaction:"Visit",count:2,values:{avgMs:11}},
  ] as const;
  const results = evaluateThresholds(rules, [...rows]);
  assert.deepEqual(results.map(r=>[r.observed,r.passed]), [[25,false],[0,true],[11,true],[null,false]]);
  assert.equal(results[3].reason, "no matching samples");
  const changed = testThresholds(config.replace("lte:20","lte:25"),"load")!;
  assert.equal(evaluateThresholds(changed,[...rows])[0].passed,true);
  assert.equal(evaluateThresholds([{scope:"request",metric:"p99Ms",lt:1}],[...rows])[0].reason,unavailableMetric);
});

test("named rules override individual limits only for the same bound, and can be reopened", () => {
  const rules = [
    {scope:"request",aggregation:"individual",metric:"avgMs",lte:10},
    {scope:"request",name:"A",metric:"avgMs",lt:30},
    {scope:"request",name:"B",metric:"avgMs",gt:5},
  ] as const;
  const results = evaluateThresholds([...rules], [
    {scope:"request",name:"A",count:1,values:{avgMs:15}},
    {scope:"request",name:"B",count:1,values:{avgMs:12}},
    {scope:"request",name:"B",transaction:"T",count:1,values:{avgMs:13}},
    {scope:"request",name:"C",count:1,values:{avgMs:9}},
    {scope:"request",name:null,count:3,values:{avgMs:12}},
  ]);
  assert.deepEqual(results.map(r=>[r.name,r.passed]), [["B",false],["C",true],["A",true],["B",true]]);
  assert.deepEqual(savedRules(results),rules);
});

test("reevaluation keeps no-success verdicts distinct and includes whole-test drops", () => {
  const observations = storedObservations({} as RunRecord, {summary:{droppedArrivals:3, thresholdBaseline:[
    {scope:"request",name:null,count:2,values:{failedCount:2}}
  ]}} as unknown as RunDetail);
  const rules = testThresholds('export default defineProject({tests:{load:{thresholds:[{scope:"test",metric:"droppedArrivals",lte:0},{scope:"request",metric:"p95Ms",lte:100}]}}})',"load")!;
  const results = evaluateThresholds(rules, observations);
  assert.equal(results[0].observed,3);
  assert.equal(results[0].passed,false);
  assert.equal(results[1].reason,"no successful samples");
  assert.equal(evaluateThresholds(rules,[])[0].reason,unavailableMetric);
});

test("dropped arrivals are re-evaluated without the warm-up, like the run's own verdict", () => {
  const rules = [{scope:"test" as const,metric:"droppedArrivals" as const,lte:0}];
  const judge = (summary: object, run: object = {thresholdWarmupSeconds:60}) =>
    evaluateThresholds(rules, storedObservations(run as RunRecord, {summary:{rows:[],droppedArrivals:9,...summary},
      finalStatistics:{requests:[],transactions:[]}} as unknown as RunDetail))[0];
  assert.deepEqual([0,2].map(n => { const r = judge({thresholdBaseline:[],thresholdDroppedArrivals:n}); return [r.observed,r.passed]; }), [[0,true],[2,false]]);
  // The run ended during its warm-up: there is nothing to judge, so it cannot pass.
  const short = judge({thresholdBaseline:[],thresholdDroppedArrivals:null});
  assert.deepEqual([short.observed,short.passed,short.reason],[null,false,"no matching samples"]);
  assert.equal(judge({thresholdBaseline:[]}).reason,unavailableMetric);
  // Without the measurements that leave out the warm-up, everything covers the whole run.
  assert.equal(judge({thresholdDroppedArrivals:0}).observed,9);
  assert.equal(judge({thresholdBaseline:[]},{}).observed,9);
});

test("sample warnings use successful timings and leave verdicts unchanged", () => {
  for (const [metric, minimum] of [["p90Ms",10],["p95Ms",20],["p99Ms",100]] as const) {
    for (const n of [minimum-1, minimum]) {
      const [latency, errors] = evaluateThresholds([
        {scope:"request",metric,lte:50}, {scope:"request",metric:"errorPct",lt:1}
      ], [{scope:"request",name:null,count:n+5,values:{[metric]:50,failedCount:5,errorPct:500/(n+5)}}]);
      assert.equal(latency.sampleCount,n);
      assert.equal(latency.limitedBelow,n < minimum ? minimum : undefined);
      assert.equal(latency.passed,true);
      assert.equal(errors.sampleCount,n+5);
      assert.equal(errors.limitedBelow,undefined);
      assert.equal(errors.passed,false);
    }
  }
});

test("switching sample kinds preserves individual gates until crossing test scope", () => {
  const request = {scope:"request",metric:"p95Ms",limit:200,aggregation:"individual"} as const;
  const transaction = {...request,...changeScope(request,"transaction")};
  assert.equal(transaction.aggregation,"individual");
  assert.equal(({...transaction,...changeScope(transaction,"request")}).aggregation,"individual");
  const whole = {...transaction,...changeScope(transaction,"test")};
  assert.equal(whole.aggregation,undefined);
  assert.equal(whole.metric,"droppedArrivals");
  assert.equal(changeScope(whole,"request").metric,"p95Ms");
});

test("re-evaluated tag rules keep the sample count of their own selection", () => {
  const base = {scope:"request" as const, limit:30, passed:true, tags:{service:"shop"}};
  const record = {thresholds:[{...base,metric:"p95Ms",observed:20,sampleCount:7},{...base,metric:"avgMs",observed:12}]} as unknown as RunRecord;
  const observed = storedObservations(record,{summary:{rows:[],thresholdBaseline:[]}, finalStatistics:{requests:[],transactions:[]}} as unknown as RunDetail);
  const [p95,avg] = evaluateThresholds([{scope:"request",metric:"p95Ms",lte:10,tags:base.tags},{scope:"request",metric:"avgMs",lte:10,tags:base.tags}],observed);
  assert.deepEqual([p95.passed,p95.sampleCount,p95.limitedBelow],[false,7,20]);
  // Runs recorded without a count must not claim zero samples.
  assert.equal(avg.sampleCount,undefined);
});

test("a run's own measurements without its warm-up are never mixed with whole-run statistics", () => {
  const measured = { scope: "request", name: "Home", count: 5, values: { p95Ms: 20 } };
  const detail = {
    summary: { rows: [], thresholdBaseline: [measured] },
    finalStatistics: { transactions: [], requests: [{ name: "Cold", parent: "Start", count: 1, errors: 0, p95: 900 }] },
  } as unknown as RunDetail;
  const run = { thresholdWarmupSeconds: 60 } as RunRecord;
  assert.equal(leftOutSeconds(run, detail), 60);
  assert.deepEqual(storedObservations(run, detail), [measured]);
  const tagged = { ...run, thresholds: [{ scope: "request", metric: "p95Ms", lte: 30, tags: { service: "shop" }, observed: 10, passed: true }] } as unknown as RunRecord;
  assert.deepEqual(storedObservations(tagged, detail).map(row => [row.tags?.service, row.values.p95Ms]), [[undefined, 20], ["shop", 10]]);
  // Only whole statistics are left after a trim or when the baseline is missing.
  assert.equal(leftOutSeconds({ ...run, trimOriginUs: 1 }, detail), undefined);
  assert.equal(leftOutSeconds(run, { ...detail, summary: { ...detail.summary, thresholdBaseline: undefined } }), undefined);
});

test("re-evaluation keeps no matching samples when the entire load was warm-up", () => {
  const run = { thresholdWarmupSeconds: 60 } as RunRecord;
  const detail = {
    summary: { rows: [], thresholdBaseline: [] },
    finalStatistics: { transactions: [], requests: [{ name: "Cold", count: 1, errors: 0 }] },
  } as unknown as RunDetail;
  assert.equal(leftOutSeconds(run, detail), 60);
  const rows = storedObservations(run, detail);
  assert.deepEqual(rows, []);
  const [result] = evaluateThresholds([{ scope: "request", metric: "errorPct", lte: 0 }], rows);
  assert.equal(result.passed, false);
  assert.equal(result.reason, "no matching samples");
});

test("tag-specific verdicts survive edits without replacing pooled measurements", () => {
  const rule = {scope:"request" as const, metric:"p95Ms" as const, passed:true,limit:30,observed:20,
    tags:{service:"shop",device:"phone"}};
  const record={thresholds:[rule]} as RunRecord;
  const detail = {summary:{thresholdBaseline:[{scope:"request",name:null,count:10,values:{p95Ms:80}}]}} as unknown as RunDetail;
  const observed=storedObservations(record,detail);
  const saved=savedRules([rule]);
  assert.deepEqual(saved[0].tags,rule.tags);
  const results=evaluateThresholds([...saved,
    {scope:"request",metric:"p95Ms",lte:20,tags:{device:"phone",service:"shop"}},
    {scope:"request",metric:"p95Ms",lte:20,tags:{device:"unknown"}},
    {scope:"request",metric:"p95Ms",lte:20}],observed);
  assert.deepEqual(results.map(r=>r.observed),[20,20,null,80]);
  assert.equal(results[2].reason,unavailableMetric);
  assert.equal(suggestionSamples(observed,"request").length,1);
});
