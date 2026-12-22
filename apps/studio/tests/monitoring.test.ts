import test from "node:test";
import assert from "node:assert/strict";
import { series, closest, type Snapshot } from "../src/lib/monitoring.ts";

function fixture() {
  const meta = (metric: string, kind: string, instance = "one") => ({
    target: "app",
    source: "prometheus",
    table: "prometheus",
    instance,
    labels: { route: "/" },
    fields: [
      { metric, kind, unit: kind === "sum" ? "s" : "", column: "value" },
    ],
    interval: 5,
  });
  return {
    version: 1,
    origin: 1000,
    tables: {
      prometheus: [
        ["time", "timestamp_ms", false],
        ["stream", "text", false],
        ["value", "float64", true],
      ],
    },
    data: {
      catalog: [
        [1000, "a", meta("request_sum", "sum")],
        [1000, "b", meta("request_count", "counter")],
      ],
      prometheus: [
        [1000, "a", 200],
        [1000, "b", 1200],
        [6000, "a", 230],
        [6000, "b", 1350],
        [11000, "a", 230],
        [11000, "b", 1350],
        [16000, "b", 3],
        [31000, "b", 9],
      ],
    },
  } as unknown as Snapshot;
}
test("a duration mean uses matching count deltas, with a gap at zero count", () => {
  const [mean, count] = series(fixture()).values();
  assert.deepEqual(
    mean.points.map((p) => p.value),
    [null, 0.2, null],
  );
  assert.equal(closest(count, 5), 30);
  assert.equal(closest(count, 15), null);
  assert.equal(closest(count, 25), null);
  const raw = series(fixture(), { [count.key]: "raw" }).get(count.key)!;
  assert.equal(closest(raw, 15), 3);
});
test("a failed poll breaks rate continuity even within a normal interval", () => {
  const data = fixture();
  data.data.events = [[2000, "app", { available: false, message: "timeout" }]];
  const [mean, count] = series(data).values();
  assert.equal(closest(mean, 5), null);
  assert.equal(closest(count, 5), null);
});
test("an unsigned Linux counter is differenced before converting to Number", () => {
  const data = fixture();
  const d = data.data.catalog![1][2];
  d.table = "linux_network";
  d.fields[0].metric = "rx_bytes";
  data.tables.linux_network = data.tables.prometheus;
  data.data.linux_network = [
    [1000, "b", "9007199254740992"],
    [6000, "b", "9007199254740993"],
  ];
  const line = [...series(data).values()].find((l) =>
    l.title.includes("rx_bytes"),
  )!;
  assert.equal(closest(line, 5), 0.2);
});
test("PerfMon throughput already represents bytes per second", () => {
  const snapshot = fixture();
  snapshot.data.catalog = snapshot.data.catalog!.slice(0, 1);
  const d = snapshot.data.catalog[0][2];
  d.source = "perfmon";
  d.table = "perfmon";
  d.labels = {};
  d.fields = [
    {
      column: "value",
      metric: "Network Interface(Ethernet 1)\\Bytes Received/sec",
      kind: "gauge",
      unit: "B/s",
    },
  ];
  snapshot.tables.perfmon = [...snapshot.tables.prometheus];
  snapshot.tables.perfmon[2] = ["value", "float64", true];
  snapshot.data.perfmon = [
    [1000, "a", 220],
    [6000, "a", 55],
  ];
  const [line] = series(snapshot).values();
  assert.equal(line.title, "Network Interface(Ethernet 1)\\Bytes Received/sec");
  assert.equal(line.unit, "B/s");
  assert.deepEqual(
    line.points.map((p) => p.value),
    [220, 55],
  );
});
