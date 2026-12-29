import { comparisonColors } from "./run-comparison.ts";
type Field = { metric: string; column: string; kind: string; unit: string };
type Descriptor = {
  target: string;
  table: string;
  source: string;
  fields: Field[];
  labels: Record<string, string>;
  interval: number;
  instance: string;
};
type Cell = number | string | null;
type Sample = [number, string, ...Cell[]];
type Overview = [number, string, number, number, number, number, number];
type Event = [number, string, { message: string; available: boolean }];
export type Snapshot = {
  version: number;
  origin: number;
  tables: Record<string, [string, string, boolean][]>;
  data: Record<string, Sample[]> & {
    catalog?: [number, string, Descriptor][];
    events?: Event[];
    overview?: Overview[];
  };
};
export type Point = { time: number; value: number | null; weight?: number };
export type Calculation = "raw" | "rate" | "change" | "mean" | "cpu";
export type Line = {
  table: string;
  metric: string;
  labels: Record<string, string>;
  streams: string[];
  key: string;
  target: string;
  title: string;
  kind: string;
  unit: string;
  interval: number;
  points: Point[];
  mode: Calculation;
  paired: boolean;
  overviewPeak?: number;
};
function diff(a: Cell, b: Cell, allowDecrease = false) {
  if (a == null || b == null) return null;
  const n =
    typeof a === "string" && typeof b === "string"
      ? Number(BigInt(b) - BigInt(a))
      : Number(b) - Number(a);
  return (allowDecrease || n >= 0) && Number.isFinite(n) ? n : null;
}
// Larger selections use the existing paged reader after catalog discovery.
export function refreshStreams(streams: string[]) {
  return streams.length <= 256 ? streams : [];
}
export function series(
  snapshot: Snapshot | null,
  overrides: Record<string, Calculation> = {},
  wanted?: Set<string>,
) {
  const lines = new Map<string, Line>();
  if (!snapshot) return lines;
  const { data, origin, tables } = snapshot;
  const overview = new Map<string, Overview[]>();
  for (const row of data.overview ?? []) {
    if (!overview.has(row[1])) overview.set(row[1], []);
    overview.get(row[1])!.push(row);
  }
  const streams = new Map<string, Sample[]>();
  for (const [table, rows] of Object.entries(data)) {
    if (table === "catalog" || table === "events" || table === "overview" || wanted?.size === 0)
      continue;
    for (const row of rows) {
      const id = table + "/" + row[1];
      if (!streams.has(id)) streams.set(id, []);
      streams.get(id)!.push(row as Sample);
    }
  }
  const labels = (d: Descriptor) =>
    JSON.stringify(
      Object.entries(d.labels).sort(([a], [b]) => a.localeCompare(b)),
    );
  const countIds = new Map<string, string>();
  const counts = new Map<string, Map<number, Cell>>();
  const pair = (d: Descriptor, metric: string) =>
    JSON.stringify([d.target, d.instance, labels(d), metric]);
  for (const [, id, d] of data.catalog ?? []) {
    const name = d.fields[0].metric;
    if (name.endsWith("_count"))
      countIds.set(pair(d, name.slice(0, -6)), d.table + "/" + id);
    if (name.endsWith("_count"))
      counts.set(
        pair(d, name.slice(0, -6)),
        new Map(streams.get(d.table + "/" + id)?.map((r) => [r[0], r[2]])),
      );
  }
  for (const [, id, d] of data.catalog ?? []) {
    const samples = streams.get(d.table + "/" + id) ?? [];
    const cpu = d.table === "linux_cpu";
    for (const field of cpu
      ? [
          { metric: "utilization", column: "", kind: "cpu", unit: "%" },
          ...d.fields,
        ]
      : d.fields) {
      const column =
        tables[d.table]?.findIndex((c) => c[0] === field.column) ?? -1;
      if (column < 2 && field.kind !== "cpu") continue;
      const prefix =
        d.table === "prometheus" || d.table === "perfmon"
          ? ""
          : d.table.replace(/^(linux|windows)_/, "") + ".";
      const title =
        prefix +
        field.metric +
        " " +
        Object.entries(d.labels)
          .map(([k, v]) => k + "=" + v)
          .join(" ");
      const key = JSON.stringify([
        d.target,
        d.table,
        field.metric,
        labels(d),
        field.kind,
        field.unit,
        field.kind === "sum" &&
          countIds.has(pair(d, field.metric.slice(0, -4))),
      ]);
      if (wanted?.size && !wanted.has(key)) continue;
      const count =
        field.kind === "sum"
          ? counts.get(pair(d, field.metric.slice(0, -4)))
          : undefined;
      const mode =
        overrides[key] ??
        (field.kind === "cpu"
          ? "cpu"
          : count
            ? "mean"
            : field.kind === "counter" || field.kind === "sum"
              ? "rate"
              : "raw");
      // CPU milliseconds per second read as a percentage of one core.
      const processCpu = field.unit === "cpu_ms";
      const unit = processCpu
        ? mode === "rate" ? "%" : "ms"
        : mode === "rate" ? (field.unit || "count") + "/s" : field.unit;
      const line: Line = lines.get(key) ?? {
        table: d.table,
        metric: field.metric,
        labels: d.labels,
        streams: [],
        key,
        title: title.trim(),
        target: d.target,
        kind: field.kind,
        unit,
        interval: d.interval,
        points: [],
        mode,
        paired: !!count,
      };
      line.streams.push(d.table + "/" + id);
      if (count)
        line.streams.push(countIds.get(pair(d, field.metric.slice(0, -4)))!);
      if (d.table === "prometheus" && mode === "raw" && field.kind === "gauge") {
        for (const [, , last, avg, min, max] of overview.get(id) ?? []) {
          line.points.push({ time: (last - origin) / 1000, value: avg });
          // Byte units depend on the raw peak, including spikes hidden by averaging.
          line.overviewPeak = Math.max(line.overviewPeak ?? 0, Math.abs(min), Math.abs(max));
        }
      }
      if (line.points.length && samples.length)
        line.points.push({
          time: (samples[0][0] - origin) / 1000,
          value: null,
        });
      let prev: Sample | undefined;
      const errors = (data.events ?? []).filter(
        (e) => e[1] === d.target && !e[2].available,
      );
      for (const row of samples) {
        const time = (row[0] - origin) / 1000;
        const dt = prev ? (row[0] - prev[0]) / 1000 : 0;
        const gap =
          prev &&
          (dt <= 0 ||
            dt > d.interval * 1.6 ||
            errors.some((e) => e[0] > prev![0] && e[0] <= row[0]));
        if (gap) line.points.push({ time: time - dt / 2, value: null });
        let weight: number | undefined;
        let value: number | null = null;
        if (mode === "raw")
          value = row[column] == null ? null : Number(row[column]);
        else if (prev && !gap) {
          if (mode === "cpu") {
            const before = prev;
            const changes = row.slice(2).map((v, i) => diff(before[i + 2], v));
            const total = changes.reduce<number>((s, n) => s + (n ?? 0), 0);
            weight = total;
            if (total && changes.every((n) => n != null))
              value = (100 * (total - changes[3]! - changes[4]!)) / total;
          } else {
            const change = diff(
              prev[column],
              row[column],
              field.kind === "gauge",
            );
            if (change != null) {
              if (mode === "mean") {
                const delta = diff(
                  count?.get(prev[0]) ?? null,
                  count?.get(row[0]) ?? null,
                );
                if (delta) {
                  weight = delta;
                  value = change / delta;
                }
              } else if (mode === "rate") {
                weight = dt;
                value = change / dt / (processCpu ? 10 : 1);
              } else value = change;
            }
          }
        }
        line.points.push({ time, value, weight });
        prev = row;
      }
      lines.set(key, line);
    }
  }
  for (const line of lines.values())
    line.points.sort((a, b) => a.time - b.time);
  return lines;
}
// A merged line needs raw samples to retain the break between streams.
export function overviewWidth(lines: Line[], width: number) {
  return Number.isInteger(width) && width >= 5 && lines.length > 0 && lines.length <= 256 &&
    lines.every(l => l.table === "prometheus" && l.kind === "gauge" &&
      l.mode === "raw" && l.streams.length === 1 && width >= 5 * l.interval)
    ? width : undefined;
}

export function closest(line: Line | undefined, time: number) {
  if (!line) return null;
  let left = 0,
    right = line.points.length;
  while (left < right) {
    const mid = (left + right) >> 1;
    if (line.points[mid].time < time) left = mid + 1;
    else right = mid;
  }
  const a = line.points[left - 1],
    b = line.points[left];
  const p = !a ? b : !b || time - a.time < b.time - time ? a : b;
  return p && Math.abs(time - p.time) <= line.interval * 0.55 ? p.value : null;
}

import type { Series, Unit } from "./live-chart.ts";

export type Chart = { id: string; title: string; lines: Line[]; unit: string };
function category(l: Line) {
  const m = l.metric;
  switch (l.table) {
    case "linux_cpu":
      return l.kind === "cpu" ? "CPU utilization" : "CPU time";
    case "linux_memory":
      return "Memory";
    case "linux_disk":
      return m.includes("sectors")
        ? "Disk sectors"
        : m.endsWith("_ms")
          ? "Disk time"
          : "Disk operations";
    case "linux_network":
      return m.includes("bytes")
        ? "Network traffic"
        : m.includes("packets")
          ? "Network packets"
          : "Network errors & drops";
    case "linux_load":
      return /^(load|cores)/.test(m) ? "Load average" : "Tasks";
    case "linux_paging":
      return m.startsWith("swap")
        ? "Swap activity (pages)"
        : m === "oom_kills"
          ? "Out-of-memory kills"
          : "Major page faults";
    case "linux_filesystem":
      return m === "used_pct" ? "Disk space used" : "Disk space";
    case "linux_tcp":
      return m === "established" || m === "time_wait"
        ? "TCP connections"
        : m.startsWith("opened")
          ? "TCP connections opened"
          : m.startsWith("segments")
            ? "TCP segments"
            : "TCP retransmits & errors";
    case "linux_process":
      return m === "cpu"
        ? "Process CPU (100% = one core)"
        : m === "memory"
          ? "Process memory"
          : m === "threads"
            ? "Process threads"
            : "Process count";
    case "perfmon":
      return m.split("\\")[0];
    default:
      return m;
  }
}
// The most useful host charts come first, so they are on the first page.
const leading = [
  "CPU utilization",
  "Process CPU (100% = one core)",
  "Memory",
  "Process memory",
  "Network traffic",
  "Load average",
  "Disk operations",
  "Disk time",
  "Disk space used",
  "TCP connections",
  "TCP retransmits & errors",
  "Swap activity (pages)",
];
const trailing = [
  "Process count",
  "Process threads",
  "Out-of-memory kills",
  "TCP connections opened",
  "Network errors & drops",
  "Network packets",
  "Disk space",
  "Major page faults",
  "Tasks",
  "Disk sectors",
  "TCP segments",
  "CPU time",
];
// Other sources keep their own order between the two lists.
function rank(l: Line) {
  if (!l.table.startsWith("linux_")) return 0;
  const name = category(l);
  const first = leading.indexOf(name);
  return first >= 0 ? first - leading.length : trailing.indexOf(name) + 1;
}
export function charts(lines: Line[], units: Record<string, string> = {}) {
  const groups = new Map<string, Chart[]>();
  const order = new Map(lines.map((l) => [l, rank(l)]));
  const ordered = [...lines].sort((a, b) => order.get(a)! - order.get(b)!);
  for (const l of ordered) {
    const display = units[l.key];
    const unit = display
      ? display + (l.unit.endsWith("/s") ? "/s" : "")
      : l.unit;
    const name = category(l);
    const key = JSON.stringify([l.target, l.table, name, unit]);
    const pages = groups.get(key) ?? [];
    let chart = pages.at(-1);
    if (!chart || chart.lines.length >= 12) {
      chart = {
        id: key + pages.length,
        title: l.target + " · " + name,
        lines: [],
        unit,
      };
      pages.push(chart);
      groups.set(key, pages);
    }
    chart.lines.push(l);
  }
  // Show each family once before continuing through high-cardinality devices.
  const output: Chart[][] = [];
  for (const pages of groups.values())
    pages.forEach((c, i) => {
      if (pages.length > 1) c.title += " · " + (i + 1) + "/" + pages.length;
      (output[i] ??= []).push(c);
    });
  return output.flat();
}
// Intervals end on the run clock. Keep actual sample times and never
// combine observations across a missing reading or counter reset.
export function bucketPoints(
  points: Point[],
  width: number,
  aggregation: "average" | "sum" | "last" = "average",
): Point[] {
  if (width <= 0) return points;
  const result: Point[] = [];
  let bucket = NaN, total = 0, count = 0;
  for (const { time, value, weight = 1 } of points) {
    if (value === null) {
      result.push({ time, value });
      bucket = NaN;
      continue;
    }
    const index = Math.max(1, Math.ceil(time / width));
    if (index !== bucket) {
      bucket = index;
      total = count = 0;
      result.push({ time, value });
    }
    total += value * weight;
    count += weight;
    const point = result[result.length - 1];
    point.time = time;
    point.value = aggregation === "last" ? value : aggregation === "sum" ? total : total / count;
  }
  return result;
}

// One unit for the whole chart, so its lines share an axis. Like throughput, it
// moves up at 1,000 to keep axis labels short.
function byteUnit(peak: number) {
  const steps = ["B", "KiB", "MiB", "GiB", "TiB"];
  let factor = 1,
    step = 0;
  while (step < steps.length - 1 && peak * factor >= 1000) {
    factor /= 1024;
    step++;
  }
  return { unit: steps[step], factor };
}
export function plotSeries(
  chart: Chart,
  sets: Map<string, Line>[],
  units: Record<string, string> = {},
  width = 0,
): Series[] {
  const result: Series[] = [];
  let bytes: ReturnType<typeof byteUnit> | undefined;
  if (chart.unit === "B") {
    let peak = 0;
    for (const l of chart.lines)
      for (const set of sets) {
        const line = set.get(l.key);
        if (line?.overviewPeak !== undefined) peak = Math.max(peak, line.overviewPeak);
        else for (const p of line?.points ?? []) peak = Math.max(peak, Math.abs(p.value ?? 0));
      }
    bytes = byteUnit(peak);
  }
  for (const [index, l] of chart.lines.entries()) {
    const name = l.title
      .replace(/^(cpu|memory|network|disk|load|paging|filesystem|tcp|process)\./, "")
      .replace(/ (interface|device|mount|process)=/, " · ");
    const display = units[l.key];
    const scale =
      display === "MiB"
        ? 1 / 1048576
        : display === "ms"
          ? 1000
          : display === "%"
            ? 100
            : chart.unit === "B/s"
              ? 1 / 1024
              : (bytes?.factor ?? 1);
    // LiveChart scales KiB/s to a fitting unit and offers bytes or bits.
    const unit = (chart.unit === "B/s"
      ? "KiB/s"
      : (bytes?.unit ?? (chart.unit || "value"))) as Unit;
    sets.forEach((set, i) => {
      const line = set.get(l.key);
      if (!line) return;
      const cumulative = line.kind === "counter" || line.kind === "sum";
      const aggregation = line.mode === "change" ? "sum" :
        line.mode === "raw" && cumulative ? "last" : "average";
      const points = line.overviewPeak === undefined && width > line.interval ? bucketPoints(line.points, width, aggregation) : line.points;
      const values = points.map((p) =>
        p.value == null ? null : p.value * scale,
      );
      const times = points.map((p) => p.time);
      const comparison =
        sets.length > 1
          ? { side: i as 0 | 1, group: name, starts: [] }
          : undefined;
      result.push({
        name: comparison ? (i ? "B · " : "A · ") + name : name,
        comparison,
        // Both runs of a metric share a hue, as in the other comparison charts.
        color: comparison && comparisonColors[index % comparisonColors.length][i],
        unit,
        times,
        values,
        min: values.reduce<number | null>(
          (a, b) => (b == null ? a : Math.min(a ?? b, b)),
          null,
        ),
      });
    });
  }
  return result;
}
