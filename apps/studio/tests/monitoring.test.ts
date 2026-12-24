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

import { charts, plotSeries } from "../src/lib/monitoring.ts";
import {
  settings,
  machines,
  enabled,
  selectMachine,
  editMachine,
  machine,
  picked,
  selectDevices,
} from "../src/lib/monitoring-setup.ts";

test("machine selection is independent for tests sharing a legacy group", () => {
  const c = settings(
    JSON.stringify({
      configurations: { servers: [{ id: "app" }, { id: "db" }] },
      tests: { load: ["servers"], smoke: ["servers"] },
    }),
  );
  const [app, db] = machines(c);
  selectMachine(c, "smoke", app, false);
  assert.equal(enabled(c, "smoke", app), false);
  assert.equal(enabled(c, "smoke", db), true);
  assert.equal(enabled(c, "load", app), true);
  editMachine(c, "load", db, { ...db.target, id: "postgres" });
  assert.deepEqual(c.selectedMachines?.smoke.servers, ["postgres"]);
  editMachine(c, "load", machines(c)[1]);
  assert.deepEqual(c.tests.smoke, []);
  assert.deepEqual(c.tests.load, ["servers"]);
  editMachine(c, "load", undefined, { ...machine(), id: "cache" });
  assert.equal(enabled(c, "load", machines(c)[1]), true);
  assert.equal(enabled(c, "smoke", machines(c)[1]), false);
});
test("selecting a device persists, none excludes a default group and all follows new devices", () => {
  const t = machine();
  selectDevices(t, "linux_network", ["eth0"]);
  const c = settings(
    JSON.stringify({ configurations: { server: [t] }, tests: {} }),
  );
  const saved = machines(c)[0].target;
  assert.deepEqual(saved.devices.linux_network, ["eth0"]);
  selectDevices(saved, "linux_network", []);
  assert.equal(picked(saved, "linux_network"), false);
  assert.equal(picked(saved, "linux_memory"), true);
  selectDevices(saved, "linux_network", undefined);
  assert.equal(picked(saved, "linux_network"), true);
  assert.equal(saved.devices.linux_network, undefined);
});
test("dashboard covers every interface and keeps quantity types separate", () => {
  const line = [...series(fixture()).values()][0];
  const lines = Array.from({ length: 99 }, (_, i) => ({
    ...line,
    key: "net" + i,
    table: "linux_network",
    metric: "rx_bytes",
    unit: "B/s",
    title: "network.rx_bytes interface=eth" + i,
  }));
  const groups = charts([
    ...lines,
    {
      ...line,
      table: "linux_cpu",
      metric: "utilization",
      kind: "cpu",
      unit: "%",
    },
  ]);
  assert.equal(groups[1].title, "app · CPU utilization");
  assert.equal(
    new Set(groups.flatMap((g) => g.lines.map((l) => l.key))).size,
    100,
  );
  assert.ok(groups.every((g) => g.lines.length <= 12));
});
test("comparison aligns each side on its own sample times and preserves gaps", () => {
  const first = series(fixture()),
    second = series(fixture());
  const line = [...first.values()][0];
  second.get(line.key)!.points = [
    { time: 3, value: 1 },
    { time: 4, value: null },
  ];
  const plotted = plotSeries(charts([line])[0], [first, second]);
  assert.equal(plotted[0].comparison?.group, plotted[1].comparison?.group);
  assert.deepEqual(plotted[1].times, [3, 4]);
  assert.deepEqual(plotted[1].values, [1, null]);
});

test("monitoring granularity respects counter semantics and collection gaps", () => {
  const set = series(fixture());
  const line = [...set.values()][1];
  line.points = [
    { time: 2, value: 10, weight: 2 },
    { time: 10, value: 20, weight: 8 },
    { time: 12, value: 6 },
    { time: 14, value: null },
    { time: 16, value: 3 },
  ];
  const plot = (width: number) => plotSeries(charts([line])[0], [set], {}, width)[0];
  assert.deepEqual(plot(1).values, [10, 20, 6, null, 3]);
  assert.deepEqual(plot(10).times, [10, 12, 14, 16]);
  assert.deepEqual(plot(10).values, [18, 6, null, 3]);
  line.mode = "raw";
  assert.deepEqual(plot(10).values, [20, 6, null, 3]);
  line.mode = "change";
  line.points = line.points.map(({time,value}) => ({time,value}));
  assert.deepEqual(plot(10).values, [30, 6, null, 3]);
  line.kind = "gauge";
  line.mode = "raw";
  assert.deepEqual(plot(10).values, [15, 6, null, 3]);
});
