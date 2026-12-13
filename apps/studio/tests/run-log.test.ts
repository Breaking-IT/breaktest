import assert from "node:assert/strict";
import { test } from "node:test";
import { eventLogLines, logLevel, timestampLog } from "../src/lib/run-log.ts";

test("script output, CLI warnings and structured diagnostics keep their severity", () => {
  const diagnostic = eventLogLines({ type: "diagnostic", severity: "error", name: "Login", message: "missing token" });
  assert.deepEqual(["starting", "  [info] error count", "  [warn] slow", "warning: slow", " [error] failed", ...diagnostic].map(logLevel),
    ["Info", "Info", "Warning", "Warning", "Error", "Error"]);
});

test("HTTP failures and failed checks stay out of the engine log, including at completion", () => {
  const request = {
    type: "sample", kind: "request", name: "/logo.svg", ok: false, status: 429, ms: 30,
    transaction: null, sent: 0, received: 0, url: null, requestHeaders: null, responseHeaders: null, responseBody: null,
  } as const;
  assert.deepEqual(eventLogLines({ ...request, error: "status 429" }), []);
  assert.deepEqual(eventLogLines({ ...request, status: 200, error: "expected status 201" }), []);
  const lines = eventLogLines({
    type: "summary", seconds: 1, requests: 30, errors: 30, droppedArrivals: 3, startupMs: null,
    rows: [{ kind: "request", name: request.name, count: 30, errors: 30, avgMs: 30, maxMs: 30,
      p50Ms: null, p95Ms: null, p99Ms: null, perSecond: 30, reasons: { "status 429": 29, "expected status 201": 1 } }],
  });
  assert.deepEqual(lines, ["[info] 30 requests completed, 30 failed", "[warn] 3 arrivals dropped at the user limit"]);
});

test("local timestamps retain milliseconds and preserve severity filtering", () => {
  const line = timestampLog("[warn] slow", new Date(2026, 10, 17, 3, 4, 5, 7));
  assert.equal(line, "03:04:05.007 [warn] slow");
  assert.equal(logLevel(line), "Warning");
});
