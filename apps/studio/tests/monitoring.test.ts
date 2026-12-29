import { comparisonColors } from "../src/lib/run-comparison.ts";
import test from "node:test";
import assert from "node:assert/strict";
import { refreshStreams, series, closest, overviewWidth, type Snapshot } from "../src/lib/monitoring.ts";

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
  setLimits,
  limitCondition,
  withCondition,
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
  assert.equal(groups[0].title, "app · CPU utilization");
  // LiveChart picks KiB/s to GiB/s, or bits, from KiB/s.
  const set = new Map([[lines[0].key, { ...lines[0], points: [{ time: 5, value: 2048 }] }]]);
  const [traffic] = plotSeries(groups[1], [set]);
  assert.equal(traffic.unit, "KiB/s");
  assert.deepEqual(traffic.values, [2]);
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
  assert.deepEqual(plotted.slice(0, 2).map((s) => s.color), comparisonColors[0]);
  assert.equal(plotSeries(charts([line])[0], [first])[0].color, undefined);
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

test("process CPU reads as a percentage of one core and restarts leave a gap", () => {
  const data = fixture();
  const d = data.data.catalog![0][2];
  data.data.catalog = [[1000, "p", d]];
  d.table = "linux_process";
  d.labels = { process: "java" };
  d.fields = [
    { metric: "cpu", column: "cpu_ms", kind: "counter", unit: "cpu_ms" },
    { metric: "memory", column: "memory", kind: "gauge", unit: "B" },
  ];
  data.tables.linux_process = [
    ...data.tables.prometheus.slice(0, 2),
    ["cpu_ms", "uint64", true],
    ["memory", "uint64", true],
  ];
  data.data.linux_process = [
    [1000, "p", 1000, 10],
    [6000, "p", 8500, 20],
    [11000, "p", null, 0],
    [16000, "p", 100, 5],
    [21000, "p", 600, 5],
  ];
  const set = series(data);
  const [cpu, memory] = set.values();
  assert.equal(cpu.unit, "%");
  assert.equal(closest(cpu, 5), 150);
  assert.equal(closest(cpu, 10), null);
  assert.equal(closest(cpu, 15), null);
  assert.equal(closest(cpu, 20), 10);
  assert.equal(closest(memory, 10), 0);
  const [first, second] = charts([cpu, memory]);
  assert.equal(first.title, "app · Process CPU (100% = one core)");
  assert.equal(second.title, "app · Process memory");
  assert.equal(plotSeries(first, [set])[0].name, "cpu · java");
});
test("processes are recorded only when chosen by name", () => {
  const t = machine();
  assert.equal(picked(t, "linux_filesystem"), true);
  assert.equal(picked(t, "linux_process"), false);
  t.preset = "all";
  assert.equal(picked(t, "linux_process"), false);
  selectDevices(t, "linux_process", ["java"]);
  assert.equal(picked(t, "linux_process"), true);
  selectDevices(t, "linux_process", []);
  assert.equal(picked(t, "linux_process"), false);
});
test("chosen processes and memory are on the first page of a full host", () => {
  const line = [...series(fixture()).values()][0];
  const make = (table: string, metric: string, unit = "", kind = "gauge") => ({
    ...line, key: table + metric, table: "linux_" + table, metric, unit, kind,
  });
  const lines = [
    make("cpu", "utilization", "%", "cpu"), make("cpu", "user"),
    make("network", "rx_bytes", "B/s"), make("network", "rx_packets"), make("network", "rx_errors"),
    make("disk", "reads"), make("disk", "sectors_read"), make("disk", "read_ms", "ms/s"),
    make("load", "load1"), make("load", "tasks"),
    make("filesystem", "used_pct", "%"), make("filesystem", "used", "B"),
    make("memory", "total", "B"),
    make("paging", "swap_in"), make("paging", "major_faults"), make("paging", "oom_kills"),
    make("tcp", "established"), make("tcp", "opened_in"), make("tcp", "segments_in"), make("tcp", "retransmits"),
    make("process", "cpu", "%"), make("process", "memory", "B"),
    make("process", "threads"), make("process", "processes"),
  ];
  const titles = charts(lines).map((c) => c.title.replace("app · ", ""));
  assert.equal(titles.length, 24);
  assert.deepEqual(titles.slice(0, 5), [
    "CPU utilization", "Process CPU (100% = one core)", "Memory", "Process memory", "Network traffic",
  ]);
  assert.equal(titles.at(-1), "CPU time");
});
test("byte charts use one unit that fits their highest value", () => {
  const line = [...series(fixture()).values()][0];
  const plot = (...values: number[]) => {
    const lines = values.map((value, i) => ({
      ...line, key: "m" + i, table: "linux_memory", metric: "m" + i, unit: "B", kind: "gauge",
      points: [{ time: 5, value }, { time: 10, value: null }],
    }));
    const set = new Map(lines.map((l) => [l.key, l]));
    return plotSeries(charts(lines)[0], [set]).map((s) => [s.unit, ...s.values]);
  };
  assert.deepEqual(plot(16 * 1024 ** 3, 512 * 1024 ** 2, 0), [
    ["GiB", 16, null], ["GiB", 0.5, null], ["GiB", 0, null],
  ]);
  assert.deepEqual(plot(300 * 1024 ** 2), [["MiB", 300, null]]);
  assert.deepEqual(plot(0), [["B", 0, null]]);
  assert.deepEqual(plot(3 * 1024 ** 4), [["TiB", 3, null]]);
});

test("limits follow a renamed machine and go with a removed one", () => {
  const limit = { machine: "db", metric: "cpu", lte: 80 };
  const c = settings(
    JSON.stringify({
      configurations: { servers: [{ id: "app" }, { id: "db" }] },
      tests: { load: ["servers"] },
      limits: { load: [limit, { ...limit, machine: "app" }], smoke: [limit] },
    }),
  );
  const db = machines(c)[1];
  editMachine(c, "load", db, { ...db.target, id: "postgres" });
  assert.deepEqual(c.limits?.load.map((l) => l.machine), ["postgres", "app"]);
  editMachine(c, "load", machines(c)[1]);
  assert.deepEqual(c.limits, { load: [{ ...limit, machine: "app" }] });
  setLimits(c, "load", []);
  assert.equal(c.limits, undefined);
  const changed = withCondition(limit, "gt", 5);
  assert.equal(limitCondition(changed), "gt");
  assert.deepEqual(changed, { machine: "db", metric: "cpu", gt: 5 });
});

import {
  currentLimits,
  limitRows,
  putLimit,
  suggestedServerLimit,
  testMachines,
} from "../src/lib/server-limits.ts";

test("server limits are suggested per metric and device, and replace the one a target has", () => {
  const c = settings(
    JSON.stringify({
      configurations: { g: [{ id: "db", source: "ssh" }, { id: "off", source: "ssh" }] },
      tests: { load: ["g"] },
      selectedMachines: { load: { g: ["db"] } },
    }),
  );
  const list = testMachines(c, "load");
  assert.deepEqual(list.map((m) => m.id), ["db"]);
  const disk = (device: string, avg: number) => ({
    machine: "db", metric: "diskSpace", device, unit: "%", avg, max: avg + 1,
  });
  const rows = limitRows(list, [
    { machine: "db", metric: "cpu", unit: "%", avg: 47.85, max: 99.13 },
    disk("/", 50),
    disk("/data", 88),
    { machine: "other", metric: "cpu", unit: "%", avg: 1, max: 1 },
  ]);
  const of = (metric: string) => rows.filter((r) => r.metric === metric);
  assert.deepEqual(of("cpu").map((r) => [r.device, r.values.avg, r.values.max]), [[undefined, 47.85, 99.13]]);
  assert.deepEqual(of("diskSpace").map((r) => [r.device, r.values.avg]), [[undefined, 88], ["/", 50], ["/data", 88]]);
  assert.equal(of("memory")[0].values.avg, undefined, "can be typed without a measurement");
  assert.equal(of("processCpu").length, 0);

  assert.equal(suggestedServerLimit("cpu", 47.85, 25), 60);
  assert.equal(suggestedServerLimit("diskSpace", 88.5, 25), 92);
  const rising = [40, 49, 51, 70, 79, 81, 95].map((v) => suggestedServerLimit("cpu", v, 25)!);
  assert.deepEqual(rising, rising.toSorted((a, b) => a - b), "a higher percentile gets a higher limit");
  assert.equal(suggestedServerLimit("cpu", 99.13, 25), undefined, "100% never fails");
  assert.equal(suggestedServerLimit("processCpu", 1084.4, 25), 1356);
  assert.equal(suggestedServerLimit("load", 10, 10), 11);
  assert.equal(suggestedServerLimit("networkSent", 0.021, 25), 0.03);
  assert.equal(suggestedServerLimit("load", 0, 25), undefined);

  const lower = { machine: "db", metric: "cpu", gt: 5 };
  let limits = putLimit([lower, { machine: "db", metric: "cpu", lt: 70 }], of("cpu")[0], "avg", 60);
  assert.deepEqual(limits, [lower, { machine: "db", metric: "cpu", statistic: "avg", lte: 60 }]);
  limits = putLimit(limits, of("diskSpace")[2], "max", 95);
  assert.equal(limits.length, 3);
  assert.equal(currentLimits(limits, of("cpu")[0]), "avg > 5, avg ≤ 60");
  assert.equal(currentLimits(limits, of("diskSpace")[0]), "");
  assert.equal(currentLimits(limits, of("diskSpace")[2]), "max ≤ 95");
});

test("live polls include a whole page or rediscover the catalog", () => {
  const page = Array.from({ length: 256 }, (_, i) => "prometheus/" + i);
  assert.deepEqual(refreshStreams(page), page);
  assert.deepEqual(refreshStreams([...page, "linux_cpu/a"]), []);
  assert.deepEqual(refreshStreams([]), []);
});

test("sealed gauge overview preserves a hidden byte peak and exact plot times", () => {
  const snapshot = fixture() as Snapshot;
  const descriptor = snapshot.data.catalog![0][2];
  descriptor.fields = [{metric: "bytes", kind: "gauge", unit: "B", column: "value"}];
  descriptor.interval = 1;
  snapshot.data.catalog = [[1000, "a", descriptor]];
  snapshot.data.prometheus = [
    [1000, "a", 0], [2000, "a", 1200], [3000, "a", 0],
    [4000, "a", 0], [5000, "a", 0], [6000, "a", 0], [6997, "a", 32],
  ];
  const raw = series(snapshot);
  const lines = [...raw.values()];
  assert.equal(overviewWidth(lines, 5), 5);
  assert.equal(overviewWidth(lines, 4), undefined);
  assert.equal(overviewWidth(lines, 5.2), undefined);
  assert.equal(overviewWidth([{...lines[0], streams: ["prometheus/a", "prometheus/b"]}], 5), undefined);
  assert.equal(overviewWidth([{...lines[0], mode: "rate"}], 5), undefined);
  assert.equal(overviewWidth([{...lines[0], kind: "counter"}], 5), undefined);
  delete snapshot.data.prometheus;
  snapshot.data.overview = [[1000,"a",6000,200,0,1200,6],[6001,"a",6997,32,32,32,1]];
  const chart = charts(lines)[0];
  const overview = plotSeries(chart, [series(snapshot)], {}, 5);
  assert.deepEqual(overview, plotSeries(chart, [raw], {}, 5));
  assert.equal(overview[0].unit, "KiB");
  assert.deepEqual(overview[0].times, [5, 5.997]);
});
