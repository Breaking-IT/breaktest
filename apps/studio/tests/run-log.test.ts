import assert from "node:assert/strict";
import { test } from "node:test";
import { eventLogLines, logLevel } from "../src/lib/run-log.ts";

test("script output, CLI warnings and structured diagnostics keep their severity", () => {
  const diagnostic = eventLogLines({ type: "diagnostic", severity: "error", name: "Login", message: "missing token" });
  assert.deepEqual(["starting", "  [info] error count", "  [warn] slow", "warning: slow", " [error] failed", ...diagnostic].map(logLevel),
    ["Info", "Info", "Warning", "Warning", "Error", "Error"]);
});

test("the final summary logs dropped work and incomplete CSV output", () => {
  const lines = eventLogLines({ type: "summary", seconds: 1, requests: 2, errors: 0, droppedArrivals: 3, rows: [], startupMs: null, csv: { error: "disk full" } });
  assert.deepEqual(lines.map(logLevel), ["Info", "Warning", "Error"]);
  assert.match(lines[1], /3 arrivals/);
});
