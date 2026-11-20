import type { MetricsPrecision, RawRows, Tick } from "./backend.ts";
import type { TimeRange } from "./chart-time.ts";

export type Unit = "RPS" | "TPS" | "ms" | "VU" | "errors";
export type Series = { name: string; unit: Unit; color?: string; avg?: number | null; min?: number | null; max?: number | null; values: (number | null)[] };
export const timingDigits = (precision: MetricsPrecision) => precision === "microseconds" ? 3 : 0;

export function formatChartMetric(value: number | null | undefined, unit: Unit, timingDecimals: number) {
  if (value == null) return "—";
  if (unit === "RPS") {
    return value.toLocaleString(undefined, { minimumFractionDigits: 1, maximumFractionDigits: 1 });
  }
  return value.toLocaleString(undefined, { maximumFractionDigits: unit === "ms" ? timingDecimals : 2 });
}

type Count = { count: number; totalMs: number; min: number; max: number };
const empty = (): Count => ({count: 0, totalMs: 0, min: Infinity, max: 0});
function include(stat: Count, row: Tick["rows"][number]) {
  if (!row.count) return;
  stat.count += row.count;
  stat.totalMs += row.count * row.avgMs;
  stat.min = Math.min(stat.min, row.minMs ?? NaN);
  stat.max = Math.max(stat.max, row.maxMs);
}
type Bucket = Count & { errors:number; end: number; start: number; users: number; requests: Map<string, Count>; transactions: Map<string, Count>; custom: Map<string, Count> };

export function niceStep(value: number) {
  if (value <= 0) return 1;
  const magnitude = 10 ** Math.floor(Math.log10(value));
  return ([1, 2, 5, 10].find(n => n * magnitude >= value) ?? 10) * magnitude;
}

export function timeStep(end: number) {
  return [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 21600, 43200, 86400].find(s => end <= 6 * s) ?? niceStep(end / 6);
}

export const granularities = [1,2,3,5,10,20,30,60,120,300,600];
export const intervalLabel = (s:number) => s < 60 ? s+"s" : s/60+"m";
function shortFinal(tick:Tick, previous:number) {
  return tick.finished && tick.seconds - previous < 1;
}

/** Select the reporting intervals that overlap the visible range. */
export function selectTicks(ticks: Tick[], [from, to]: TimeRange) {
  const first = ticks.findIndex(tick => tick.seconds > from);
  if (first < 0 || to <= from) return { start: from, ticks: [] };
  const last = ticks.findIndex((tick, i) => i >= first && tick.seconds >= to);
  return { start: ticks[first - 1]?.seconds ?? 0, ticks: ticks.slice(first, last < 0 ? undefined : last + 1) };
}

export function rangePercentiles(bins: Map<number, number>, count: number) {
  const ordered = [...bins].sort(([a], [b]) => a - b);
  if (!count || ordered.reduce((sum, [, n]) => sum + n, 0) !== count) return { p50Ms: NaN, p95Ms: NaN, p99Ms: NaN };
  const ranks = [0.5, 0.95, 0.99].map(q => Math.ceil(q * count));
  const values: number[] = [];
  let seen = 0;
  for (const [ms, n] of ordered) {
    seen += n;
    while (values.length < ranks.length && seen >= ranks[values.length]) values.push(ms);
    if (values.length === ranks.length) break;
  }
  const [p50Ms, p95Ms, p99Ms] = values;
  return { p50Ms, p95Ms, p99Ms };
}

export function latestRequestValues(ticks:Tick[]) {
  const last=ticks.at(-1);
  if(!last) return {rate:0,avgMs:0};
  const previous=ticks.at(-2);
  const merge=previous && shortFinal(last,previous.seconds);
  const start=ticks.at(merge ? -3 : -2)?.seconds ?? 0;
  let count=0,totalMs=0;
  for(const tick of merge ? [previous,last] : [last]) {
    for(const row of tick.rows) if(row.kind==="request") {
      count+=row.count;
      totalMs+=row.count*row.avgMs;
    }
  }
  return {rate:count/Math.max(1,last.seconds-start),avgMs:count ? totalMs/count : 0};
}

export type FirstResponse = { name: string; seconds: number; ms: number };

export function firstRawResponse(rows: RawRows, startMs: number): FirstResponse | null {
  let first: FirstResponse | null = null;
  for (const row of rows) {
    if (row.kind !== "request") continue;
    for (const [endMs, durationUs] of row.points ?? []) {
      const seconds = Math.max(0, (endMs - startMs) / 1000);
      if (!first || seconds < first.seconds) first = { name: row.name, seconds, ms: durationUs / 1000 };
    }
  }
  return first;
}

export function runSeries(ticks: Tick[], granularity = 0, firstResponse: FirstResponse | null = null, precision = ticks.at(-1)?.metricsPrecision, start = 0) {
  const timing = (ms: number) => precision === "milliseconds" ? Math.round(ms) : ms;
  const end = ticks.at(-1)?.seconds ?? 0;
  const metricNames = new Set<string>();
  for (const tick of ticks) for (const row of tick.rows) metricNames.add(row.kind+"\0"+row.name);
  const metrics=metricNames.size;
  const target = Math.min(600,Math.max(30,Math.floor(3600 / Math.max(1,metrics))));
  const autoWidth = granularities.find(s=>(end-start)/s<=target) ?? granularities.at(-1)!;
  const width = granularity || autoWidth;
  const buckets: Bucket[] = [];
  const names = {requests:new Set<string>(), transactions:new Set<string>(), custom:new Set<string>()};
  let previous = start, lastIndex = -1;
  for (const tick of ticks) {
    if (tick.seconds <= previous) continue;
    const index = Math.floor(previous / width);
    let b = buckets.at(-1);
    if (!b || (index !== lastIndex && !shortFinal(tick,previous))) {
      b = { errors:0, start: previous, end: tick.seconds, users: tick.users, requests: new Map(), transactions:new Map(), custom:new Map(), ...empty() };
      buckets.push(b);
      lastIndex = index;
    }
    previous = b.end = tick.seconds;
    b.users = tick.users;
    for (const row of tick.rows) {
      if (row.kind !== "request" && row.kind !== "transaction" && row.kind !== "custom") continue;
      const group = row.kind === "request" ? "requests" : row.kind === "custom" ? "custom" : "transactions";
      names[group].add(row.name);
      const stat = b[group].get(row.name) ?? empty();
      include(stat, row);
      b[group].set(row.name, stat);
      if (group !== "transactions") b.errors += row.errors;
      if (group !== "requests") continue;
      include(b, row);
    }
  }
  type Group = keyof typeof names;
  const rates = (name?: string, group:Group="requests"): Series => ({
    name: name ?? "Requests per second", unit: group==="requests" ? "RPS" : "TPS",
    avg: end > start ? buckets.reduce((sum,b) => sum + (name === undefined ? b.count : b[group].get(name)?.count ?? 0),0) / Math.max(1,end-start) : null,
    values: buckets.map(b => (name === undefined ? b.count : b[group].get(name)?.count ?? 0) / Math.max(1,b.end - b.start)),
  });
  const times = (name?: string, group:Group="requests"): Series => {
    const total = empty();
    for (const b of buckets) {
      const stat = name === undefined ? b : b[group].get(name);
      if (!stat?.count) continue;
      total.count += stat.count;
      total.totalMs += stat.totalMs;
      total.min = Math.min(total.min, stat.min);
      total.max = Math.max(total.max, stat.max);
    }
    return {
      min: Number.isFinite(total.min) ? timing(total.min) : null,
      avg: total.count ? timing(total.totalMs / total.count) : null,
      max: total.count ? timing(total.max) : null,
      name: name ?? "Average response time", unit: "ms",
      values: buckets.map(b => {
        const s = name === undefined ? b : b[group].get(name);
        return s?.count ? timing(s.totalMs / s.count) : null;
      }),
    };
  };
  const requests = [...names.requests].sort();
  const transactions = [...names.transactions].sort();
  const users: Series = { name: "Active virtual users", unit: "VU", values: buckets.map(b => b.users) };
  // A worker can deliver an empty interval before its first response window is ready.
  const preview = requests.length === 0 ? firstResponse : null;
  const previewTimes = preview ? [preview.seconds] : undefined;
  const response = (name?: string): Series => {
    if (!preview) return times(name);
    const value = timing(preview.ms);
    return { name: name ?? "Average response time", unit: "ms", min: value, avg: value, max: value, values: [value] };
  };
  const overviewRate = { ...rates(), color: "#41ae86" };
  return { width, autoWidth, times: buckets.map(b => b.end), charts: [
    { title: "RPS vs response time", times: previewTimes, series: [preview ? { ...overviewRate, values: [null], avg: null } : overviewRate, response()] },
    { title: "Virtual users and errors", series: [users,{name:"Failed samples",unit:"errors" as Unit,values:buckets.map(b=>b.errors)}] },
    { title: "Response time per request", times: previewTimes, series: preview ? [response(preview.name)] : requests.map(n=>times(n)) },
    { title: "RPS per request", series: requests.map(n=>rates(n)) },
    { title: "Duration per transaction", series: transactions.map(n=>times(n,"transactions")) },
    { title: "TPS per transaction", series: transactions.map(n=>rates(n,"transactions")) },
    ...(names.custom.size ? [{ title: "Custom sample response time", series: [...names.custom].sort().map(n => times(n, "custom")) }] : []),
  ] };
}
