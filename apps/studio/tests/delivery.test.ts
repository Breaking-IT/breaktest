import { test } from "node:test";
import assert from "node:assert/strict";
import { deliveryStatus } from "../src/lib/delivery.ts";

const source = (queuedBytes: number) => ({
  delivery: { queuedBytes, limitBytes: 100 },
});

test("one backed-up writer stands out even in a large fleet", () => {
  const sources = Array.from({ length: 19 }, () => source(1));
  assert.deepEqual(deliveryStatus([...sources, source(90)]), {
    remaining: 20,
    queued: 109,
    highest: 0.9,
    reporting: 20,
  });
});

test("shutdown excludes abandoned queues and waits for workers without telemetry", () => {
  assert.deepEqual(
    deliveryStatus([
      { ...source(100), lost: true },
      { ...source(50), settled: true },
      {},
      source(4),
    ]),
    { remaining: 2, queued: 4, highest: 0.04, reporting: 1 },
  );
});
