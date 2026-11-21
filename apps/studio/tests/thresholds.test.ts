import assert from "node:assert/strict";
import test from "node:test";
import { storedObservations, suggestionSamples } from "../src/lib/thresholds.ts";
import type { RunDetail, RunRecord } from "../src/lib/backend.ts";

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
