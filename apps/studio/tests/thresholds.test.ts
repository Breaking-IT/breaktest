import assert from "node:assert/strict";
import test from "node:test";
import { failedOnlyThresholds, savedThresholdRuns, storedObservations, suggestionSamples } from "../src/lib/thresholds.ts";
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
});

test("a completed run with a missing threshold target can suggest limits for the samples it recorded", async () => {
  const measured = { scope: "request", name: "Login", count: 2, values: { peakRpm: 2 } };
  const api = {
    history: async () => ["no matching samples", "run stopped early"].map(reason => ({
      id: reason, test: "load", status: "failed", thresholds: [{ passed: false, reason }],
    })),
    runDetail: async () => ({ summary: { thresholdBaseline: [measured] } }),
  } as unknown as Backend;
  const runs = await savedThresholdRuns(api, ".", "load");
  assert.deepEqual(runs.map(r => r.id), ["no matching samples"]);
  assert.deepEqual(runs[0].observations, [measured]);
});
