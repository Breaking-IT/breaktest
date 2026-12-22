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
type Event = [number, string, { message: string; available: boolean }];
export type Snapshot = {
  version: number;
  origin: number;
  tables: Record<string, [string, string, boolean][]>;
  data: Record<string, Sample[]> & {
    catalog?: [number, string, Descriptor][];
    events?: Event[];
  };
};
export type Point = { time: number; value: number | null };
export type Calculation = "raw" | "rate" | "change" | "mean" | "cpu";
export type Line = {
  streams: string[];
  key: string;
  target: string;
  title: string;
  kind: string;
  unit: string;
  interval: number;
  points: Point[];
  paired: boolean;
};
function diff(a: Cell, b: Cell, allowDecrease = false) {
  if (a == null || b == null) return null;
  const n =
    typeof a === "string" && typeof b === "string"
      ? Number(BigInt(b) - BigInt(a))
      : Number(b) - Number(a);
  return (allowDecrease || n >= 0) && Number.isFinite(n) ? n : null;
}
export function series(
  snapshot: Snapshot | null,
  overrides: Record<string, Calculation> = {},
) {
  const lines = new Map<string, Line>();
  if (!snapshot) return lines;
  const { data, origin, tables } = snapshot;
  const streams = new Map<string, Sample[]>();
  for (const [table, rows] of Object.entries(data)) {
    if (table === "catalog" || table === "events") continue;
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
      const unit =
        mode === "rate" ? (field.unit || "count") + "/s" : field.unit;
      const line: Line = lines.get(key) ?? {
        streams: [],
        key,
        title: title.trim(),
        target: d.target,
        kind: field.kind,
        unit,
        interval: d.interval,
        points: [],
        paired: !!count,
      };
      line.streams.push(d.table + "/" + id);
      if (count)
        line.streams.push(countIds.get(pair(d, field.metric.slice(0, -4)))!);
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
        let value: number | null = null;
        if (mode === "raw")
          value = row[column] == null ? null : Number(row[column]);
        else if (prev && !gap) {
          if (mode === "cpu") {
            const before = prev;
            const changes = row.slice(2).map((v, i) => diff(before[i + 2], v));
            const total = changes.reduce<number>((s, n) => s + (n ?? 0), 0);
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
                if (delta) value = change / delta;
              } else value = mode === "rate" ? change / dt : change;
            }
          }
        }
        line.points.push({ time, value });
        prev = row;
      }
      lines.set(key, line);
    }
  }
  for (const line of lines.values())
    line.points.sort((a, b) => a.time - b.time);
  return lines;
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
