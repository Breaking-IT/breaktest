import assert from "node:assert/strict";
import test from "node:test";
import { axisForClick, fromTimestamp, graphIdFor, noteKeys, roundValue, toTimestamp } from "../src/lib/annotation-graphs.ts";

test("chart keys map to enterprise graph ids, unknown keys stay as they are", () => {
  assert.equal(graphIdFor("load-overview"), "virtualUsers");
  assert.equal(graphIdFor("request-duration"), "responseTimesBySampler");
  assert.equal(graphIdFor("error-types"), "errorCountByType");
  assert.equal(graphIdFor("page-scores"), "pageScores");
  assert.equal(graphIdFor("page-lcp"), "page-lcp");
  assert.equal(graphIdFor("toString"), "toString");
});

test("timestamps are ISO UTC with milliseconds and round-trip", () => {
  const start = Date.UTC(2026,0,2,3,4,5,678);
  assert.equal(toTimestamp(start, 0), "2026-01-02T03:04:05.678Z");
  assert.equal(toTimestamp(start, 1.5), "2026-01-02T03:04:07.178Z");
  assert.equal(fromTimestamp(start, "2026-01-02T03:04:07.178Z"), 1.5);
  assert.equal(fromTimestamp(start, "2026-01-02T03:04:07Z"), (Date.UTC(2026,0,2,3,4,7)-start)/1000);
  assert.equal(fromTimestamp(start, "2026-01-02 03:04:05.678Z"), 0);
  assert.equal(fromTimestamp(start, "nope"), null);
});

test("a click picks the right axis only on a two-axis chart, right of the middle", () => {
  assert.equal(axisForClick(10, 0, 100, 1), 0);
  assert.equal(axisForClick(90, 0, 100, 1), 0);
  assert.equal(axisForClick(40, 0, 100, 2), 0);
  assert.equal(axisForClick(50, 0, 100, 2), 0);
  assert.equal(axisForClick(60, 0, 100, 2), 1);
});

test("values round to two decimals", () => {
  assert.equal(roundValue(1.23456), 1.23);
  assert.equal(roundValue(2), 2);
  assert.equal(roundValue(0.005), 0.01);
});

test("combined request charts also read notes from the former custom charts", () => {
  assert.deepEqual(noteKeys("request-duration").map(graphIdFor), ["responseTimesBySampler","customResponseTimes"]);
  assert.deepEqual(noteKeys("request-rate").map(graphIdFor), ["successfulRequestsBySampler","customRPS"]);
  assert.deepEqual(noteKeys("custom-score"), ["custom-score"]);
});
