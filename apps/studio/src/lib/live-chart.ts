import type { MetricsPrecision, RawPoint, Summary, Tick } from "./backend.ts";
import type { TimeRange } from "./chart-time.ts";
import { isScore, PAGE_METRIC_ORDER, pageMetricOf } from "./page-metrics.ts";

/** `score`: a unitless page metric (CLS). */
export type Unit = "RPS" | "TPS" | "samples/s" | "msg/s" | "ms" | "score" | "VU" | "errors" | ThroughputUnit | "%" | "B" | "KiB" | "MiB" | "GiB" | "TiB";
export type ThroughputUnit = "KiB/s" | "MiB/s" | "GiB/s" | "Kibit/s" | "Mibit/s" | "Gibit/s";
export const THROUGHPUT_UNITS: readonly ThroughputUnit[] = ["KiB/s", "MiB/s", "GiB/s", "Kibit/s", "Mibit/s", "Gibit/s"];
export const isThroughputUnit = (unit: Unit): unit is ThroughputUnit => (THROUGHPUT_UNITS as readonly Unit[]).includes(unit);
export type Series = { cpuCapacity?:number; connectSamples?:boolean; times?:number[]; name: string; displayName?: string; description?: string; unit: Unit; color?: string; avg?: number | null; min?: number | null; max?: number | null; values: (number | null)[]; comparison?: {side:0|1; starts:number[]; group:string} };

/** Cumulative plot coordinates only. Keep the original values for legends and
 * tooltips. Comparison runs each have their own time grid and running total. */
export function stackedLines(series: Series[], visible: (name:string)=>boolean) {
  const sums: number[][] = [[], []];
  const lines = series.map(s => {
    if (!visible(s.comparison?.group ?? s.name)) return s;
    const totals = sums[s.comparison?.side ?? 0];
    const values = s.values.map((value,i) => {
      if (value === null) return null;
      totals[i] = (totals[i] ?? 0) + value;
      return totals[i];
    });
    return {...s, values};
  });
  return {lines, sums};
}

// Sum first, then take the peak. Component peaks may be at different times.
// Sparse slots have no measurements and carry no weight.
export function stackStats(values:number[], starts:number[], end:number, factor=1) {
  let total=0, duration=0, max:number|null=null;
  values.forEach((value,i)=>{
    const span=(starts[i+1] ?? end)-starts[i];
    if (!(span>0)) return;
    total+=value*factor*span;
    duration+=span;
    max=Math.max(max ?? 0,value*factor);
  });
  return {mean:duration?total/duration:null,max};
}

/** Draw the newest segment over one reporting interval. The dashboard clock
 * drives every series, so a second generator revising the same interval
 * doesn't restart an animation. History never moves relative to its samples. */
export function liveSegment(times: number[], clock?: number) {
  const end = times.at(-1) ?? 0;
  const start = times.at(-2);
  if (clock == null || start == null || start >= end)
    return { time: end, fraction: 1 };
  const time = Math.min(end, Math.max(start, clock - 1));
  return { time, fraction: (time - start) / (end - start) };
}

/** Start with a full second in view so the first segment doesn't race
 * across a sub-second axis. Smoothly approach the playhead plus 100 ms. */
export function liveViewport(seconds: number, animate: boolean) {
  if (!animate) return Math.max(0.025, seconds);
  const initial = 1;
  const delta = seconds - 0.9 - initial;
  return initial + (delta + Math.hypot(delta, 0.6)) / 2;
}

/** Samples with no line on either side. The live endpoint has its own moving marker. */
export function isolatedPoints(series: Series, times: number[]) {
  const { values } = series;
  const points: { time: number; value: number }[] = [];
  const end = series.times ? values.length : values.length - 1;
  for (let i = 0; i < end; i++) {
    const value = values[i];
    if (value != null && values[i-1] == null && values[i+1] == null) {
      points.push({ time: (series.times ?? times)[i], value });
    }
  }
  return points;
}

/** The unit for throughput series measured in KiB/s whose highest value is `peakKiB`: in bytes
 *  or bits, the largest of Ki, Mi and Gi in which that value is at least 1, switching up once
 *  it reaches 1,000 of the smaller unit (so an axis never reads "1,000,000"). `factor` takes a
 *  KiB/s value into it. */
export function throughputUnit(peakKiB: number, bits: boolean): { unit: ThroughputUnit; factor: number } {
  const steps: ThroughputUnit[] = bits ? ["Kibit/s", "Mibit/s", "Gibit/s"] : ["KiB/s", "MiB/s", "GiB/s"];
  let factor = bits ? 8 : 1, step = 0;
  while (step < steps.length - 1 && peakKiB * factor >= 1000) { factor /= 1024; step++; }
  return { unit: steps[step], factor };
}
/** The highest value of throughput series measured in KiB/s, their maximums included. */
export function throughputPeak(series: readonly Series[]): number {
  let peak = 0;
  for (const s of series) {
    if (s.unit !== "KiB/s") continue;
    if (s.max != null && s.max > peak) peak = s.max;
    for (const value of s.values) if (value != null && value > peak) peak = value;
  }
  return peak;
}
/** A throughput series measured in KiB/s in another unit (`throughputUnit`); others as they are. */
export function inThroughputUnit(series: Series, { unit, factor }: { unit: ThroughputUnit; factor: number }): Series {
  if (series.unit !== "KiB/s") return series;
  const scale = (value: number | null | undefined) => value == null ? value : value * factor;
  return {
    ...series, unit,
    values: series.values.map(value => value === null ? null : value * factor),
    avg: scale(series.avg), min: scale(series.min), max: scale(series.max),
  };
}
export function throughputInBits(series: Series): Series {
  return inThroughputUnit(series, { unit: "Kibit/s", factor: 8 });
}
export const timingDigits = (precision: MetricsPrecision) => precision === "microseconds" ? 3 : 0;

const rateFormat = new Intl.NumberFormat(undefined, { minimumFractionDigits: 1, maximumFractionDigits: 1 });
const transactionRateFormat = new Intl.NumberFormat(undefined, { minimumFractionDigits: 1, maximumFractionDigits: 2 });
const metricFormats = new Map<number, Intl.NumberFormat>();
const smallThroughputFormat = new Intl.NumberFormat(undefined, { maximumSignificantDigits: 3 });

export function formatChartMetric(value: number | null | undefined, unit: Unit, timingDecimals: number) {
  if (value == null) return "—";
  if (unit === "RPS") return rateFormat.format(value);
  if (unit === "TPS" || unit === "samples/s" || unit === "msg/s") return transactionRateFormat.format(value);
  // A throughput far below its unit (Sent beside Received in Gibit/s) keeps three significant
  // digits instead of reading 0.
  if (isThroughputUnit(unit) && value !== 0 && Math.abs(value) < 1) return smallThroughputFormat.format(value);
  const digits = unit === "ms" ? timingDecimals : unit === "score" ? 3 : 2;
  let format = metricFormats.get(digits);
  if (!format) {
    format = new Intl.NumberFormat(undefined, { maximumFractionDigits: digits });
    metricFormats.set(digits, format);
  }
  return format.format(value);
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
type IntervalMetrics = Pick<Tick, "sentBytes"|"receivedBytes"|"resources"|"errorTypes">;
function addMetrics(target:IntervalMetrics, tick:IntervalMetrics) {
  if (tick.sentBytes != null) target.sentBytes = (target.sentBytes ?? 0) + tick.sentBytes;
  if (tick.receivedBytes != null) target.receivedBytes = (target.receivedBytes ?? 0) + tick.receivedBytes;
  if (tick.resources) Object.assign(target.resources ??= {}, tick.resources);
  for (const [name, count] of Object.entries(tick.errorTypes ?? {})) {
    const types = target.errorTypes ??= {};
    types[name] = (types[name] ?? 0) + count;
  }
}
type Bucket = Count & IntervalMetrics & { vuOnly:boolean; errors:number; end: number; start: number; users: number; requests: Map<string, Count>; transactions: Map<string, Count>; messages: Map<string, Count>; custom: Map<string, Count> };

export function niceStep(value: number) {
  if (value <= 0) return 1;
  const magnitude = 10 ** Math.floor(Math.log10(value));
  return ([1, 2, 5, 10].find(n => n * magnitude >= value) ?? 10) * magnitude;
}

/** The distance between an axis's four steps. A percentage that stays within 100% ends there. */
export function axisStep(max: number, unit: Unit) {
  const step = niceStep(max / 4);
  return unit === "%" && max <= 100 ? Math.min(step, 25) : step;
}

export function timeStep(end: number) {
  return [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 21600, 43200, 86400].find(s => end <= 6 * s) ?? niceStep(end / 6);
}

export const granularities = [1,2,3,5,10,20,30,60,120,300,600];
// Allow up to 600 points for sparse charts and retain at least 240 buckets of detail
// before rounding to a menu interval for runs with many series.
export function autoChartInterval(ticks: Tick[], start = 0) {
  const seconds = (ticks.at(-1)?.seconds ?? start) - start;
  const names = new Set<string>();
  for (const tick of ticks) {
    for (const row of tick.rows) names.add(row.kind+"\0"+row.name);
    if (names.size >= 15) break;
  }
  const target = Math.max(240, Math.min(600, 3600 / Math.max(1,names.size)));
  return granularities.find(step => seconds <= step * target) ?? Math.ceil(seconds / target);
}

// Grouping whole saved intervals only works for integer multiples. For example,
// combining 2s ticks into 3s alternates 4s and 2s bars and distorts error counts.
export function needsChartWindow(width: number, storedWidth: number) {
  return !Number.isInteger(width / storedWidth);
}

// Stored chart queries allow up to 4100 intervals. Coarser dashboard ticks are
// already available locally even when the complete run exceeds that query limit.
export function chartIntervals(seconds: number, overviewWidth: number) {
  return granularities.filter(step => step >= overviewWidth || seconds <= step * 4100);
}
// Enterprise targets 500 visible points. Deep windows read raw timings and
// keep the Enterprise 100 ms rate buckets alongside observed latency times.
export function zoomWidth([from,to]:TimeRange,raw:boolean) {
  const span=to-from;
  if(raw && span<=5) return .1;
  return [...(raw?[.1,.25,.5]:[]),...granularities].find(step=>step>=span/500) ?? Math.ceil(span/500);
}
export const intervalLabel = (s:number) => s < 60 ? s+"s" : s/60+"m";
function shortFinal(tick:Tick, previous:number) {
  return tick.finished && tick.seconds - previous < 1;
}

/** Select the reporting intervals that overlap the visible range. */
export function selectTicks(ticks: Tick[], [from, to]: TimeRange) {
  const first = ticks.findIndex((tick,i) => tick.seconds > from || (i === 0 && from === 0 && tick.seconds === 0));
  if (first < 0 || to <= from) return { start: from, ticks: [] };
  const last = ticks.findIndex((tick, i) => i >= first && tick.seconds >= to);
  return { start: ticks[first - 1]?.seconds ?? 0, ticks: ticks.slice(first, last < 0 ? undefined : last + 1) };
}

export function rangePercentiles(bins: Map<number, number>, count: number) {
  const ordered = [...bins].sort(([a], [b]) => a - b);
  if (!count || ordered.reduce((sum, [, n]) => sum + n, 0) !== count) return { p50Ms: NaN, p95Ms: NaN, p99Ms: NaN };
  const at = (rank: number) => {
    let seen = 0;
    for (const [ms, n] of ordered) {
      seen += n;
      if (seen > rank) return ms;
    }
    return NaN;
  };
  const [p50Ms, p95Ms, p99Ms] = [0.5, 0.95, 0.99].map(q => {
    const position = q * (count - 1);
    const low = at(Math.floor(position));
    return low + (at(Math.ceil(position)) - low) * (position % 1);
  });
  return { p50Ms, p95Ms, p99Ms };
}

/** Incoming SSE and WebSocket deliveries have a count but no request latency. */
export function dashboardMessages(ticks: Tick[], summary?: Summary | null) {
  const count = (rows: {kind: string; count: number}[]) => rows.reduce((n, row) => n + (row.kind === "message" ? row.count : 0), 0);
  if (summary) {
    const total = count(summary.rows);
    return { total, rate: total / Math.max(0.001, summary.rateSeconds ?? summary.seconds) };
  }
  const last = ticks.at(-1), previous = ticks.at(-2);
  const merge = last && previous && shortFinal(last, previous.seconds);
  const seconds = (last?.seconds ?? 0) - (ticks.at(merge ? -3 : -2)?.seconds ?? 0);
  const recent = (last ? count(last.rows) : 0) + (merge ? count(previous.rows) : 0);
  return { total: ticks.reduce((n, tick) => n + count(tick.rows), 0), rate: seconds > 0 ? recent / seconds : 0 };
}

export function latestRequestValues(ticks:Tick[]) {
  const last=ticks.at(-1);
  if(!last) return {rate:0,avgMs:0};
  const previous=ticks.at(-2);
  const merge=previous && shortFinal(last,previous.seconds);
  const start=ticks.at(merge ? -3 : -2)?.seconds ?? 0;
  let count=0,totalMs=0;
  for(const tick of merge ? [previous,last] : [last]) {
    for(const row of tick.rows) if(isRequestTiming(row)) {
      count+=row.count;
      totalMs+=row.count*row.avgMs;
    }
  }
  return {rate:count/Math.max(1,last.seconds-start),avgMs:count ? totalMs/count : 0};
}

const BROWSER_PROCESSES = "All browser processes bt started: the Node launchers, Chromium and its GPU, network, renderer and utility processes.";
/** The browsers' memory resource on each platform, as the engine names it, with its label and what it counts. */
export const BROWSER_MEMORY: [key: string, name: string, measure: string][] = [
  ["browser_pss_bytes", "Browsers (PSS)", "Proportional set size (Linux): a page the processes share is divided among them, so the sum counts it once."],
  ["browser_footprint_bytes", "Browsers (footprint)", "Physical footprint (macOS), as Activity Monitor's Memory column: private and compressed memory; shared pages are mostly not counted."],
  ["browser_rss_bytes", "Browsers (summed RSS)", "Resident memory summed over the processes: a page they share counts once per process, so this overstates the total."],
];
export const BROWSER_NOT_MEASURED = "Browser runs elsewhere (--browser-endpoint): its CPU and memory are not measured.";
/** The note of the resource charts: only when the run's browser ran elsewhere. */
export function browserNote(ticks: readonly Pick<Tick, "browserResources">[], summary?: Pick<Tick, "browserResources"> | null) {
  const state = summary?.browserResources ?? ticks.find(t => t.browserResources)?.browserResources;
  return state === "external" ? BROWSER_NOT_MEASURED : undefined;
}

/** The errors chart's series of the failures no error type counts. */
export const UNCLASSIFIED = "Unclassified";

/** Reserved custom sample prefix shared with the engine's Playwright call recorder. */
const ACTION_PREFIX = "Action › ";
export const isBrowserAction = (name: string) => name.startsWith(ACTION_PREFIX);
/** Browser telemetry has its own charts. Flow samples are timed like requests. */
export function isRequestTiming({kind,name}: {kind:string; name:string}) {
  return kind === "request" || (kind === "custom" && !isBrowserAction(name) && !pageMetricOf(name) && !isScore(kind,name));
}

/** The engine's live counter covers requests. Add each interval's custom
 * timings once. Saved and completed runs have cumulative per-series rows. */
export function dashboardRequests(ticks: Tick[], summary?: Summary | null) {
  if (summary?.rows.length) {
    return summary.rows.reduce((n,row) => n + (isRequestTiming(row) ? row.count : 0), 0);
  }
  let count = summary?.requests ?? ticks.at(-1)?.requests ?? 0;
  for (const tick of ticks) for (const row of tick.rows) {
    if (row.kind === "custom" && isRequestTiming(row)) count += row.count;
  }
  return count;
}

// Keep the full site in series keys, even when two steps have the same selector.
const seriesName = (kind: string, name: string) =>
  kind === "custom" && isBrowserAction(name) ? name.slice(ACTION_PREFIX.length) : name;
export function metricLabel(kind: string, name: string): string {
  const full = seriesName(kind, name);
  if (full === name) return name;
  const site = full.lastIndexOf(" · ");
  // Older runs and calls without a known target only have a method and site.
  return site > full.indexOf(" · ") && /\.[cm]?[jt]s:\d+$/.test(full)
    ? full.slice(0, site) : full;
}

/** The key of a chart of page-metric times: this, then the transaction (or page). */
export const PAGE_TIMES = "page-times:";

/** Resource charts move to Load Generators only while the test is live. */
export function isGeneratorChart(key: string) {
  return key === "network" || key === "cpu" || key === "host-cpu" || key === "memory";
}

type ChartView = { charts: { key: string; series: Series[] }[] };

/** The series of a chart of `view` that shows sample `name` of `kind` over time, in ms: where
 * raw points of it go. A page metric's time is in its transaction's page-metrics chart. */
export function timeSeries(view: ChartView, kind: string, name: string): Series | undefined {
  const page = kind === "custom" ? pageMetricOf(name) : null;
  const key = isRequestTiming({kind,name}) ? "request-duration" : kind === "transaction" ? "transaction-duration"
    : isBrowserAction(name) ? "action-duration" : page ? PAGE_TIMES + page.context : undefined;
  return view.charts.find(c => c.key === key)?.series.find(s => s.name === (page ? page.metric : seriesName(kind, name)));
}

/** Deep zoom can deliver HTTP and custom points separately for the same
 * plotted name. Preserve both sets in timestamp order. */
export function applyObservedTimings(view: ChartView, observed: [string,string,[number,number][]][]) {
  const merged = new Map<Series, [number,number][]>();
  for (const [kind,name,points] of observed) {
    const series = timeSeries(view,kind,name);
    if (!series) continue;
    const previous = merged.get(series);
    merged.set(series, previous ? previous.concat(points).sort((a,b) => a[0]-b[0]) : points);
  }
  for (const [series,points] of merged) {
    series.times = points.map(p => p[0]);
    series.values = points.map(p => p[1]);
  }
}

export function runSeries(ticks: Tick[], granularity = 0, precision = ticks.at(-1)?.metricsPrecision, start = 0, minimumWidth = 1,
  {alreadyBucketed = false, measuredIntervals = alreadyBucketed, rateSeconds}: {alreadyBucketed?:boolean; measuredIntervals?:boolean; rateSeconds?:number} = {}) {
  const timing = (ms: number) => precision === "milliseconds" ? Math.round(ms) : ms;
  const end = ticks.at(-1)?.seconds ?? 0;
  const autoWidth = Math.max(minimumWidth, autoChartInterval(ticks,start));
  const width = granularity || autoWidth;
  const buckets: Bucket[] = [];
  const names = {requests:new Set<string>(), transactions:new Set<string>(), messages:new Set<string>(), custom:new Set<string>()};
  let previous = start, lastIndex = -1;
  for (const tick of ticks) {
    if (tick.seconds < previous || (tick.seconds === previous && (buckets.length || previous !== 0))) continue;
    // Distributed ticks are already aligned. A slightly early first
    // measurement must not swallow the next interval.
    const index = Math.floor((tick.generatorInterval == null ? previous : tick.generatorInterval - 1) / width);
    let b = buckets.at(-1);
    const vuOnly = !b && !!tick.startup && tick.users > 0 && !tick.requests && !tick.rows.length;
    if (!b || b.vuOnly || alreadyBucketed || (index !== lastIndex && !shortFinal(tick,previous))) {
      b = { vuOnly, errors:0, start: previous, end: tick.seconds, users: tick.users, requests: new Map(), transactions:new Map(), messages:new Map(), custom:new Map(), ...empty() };
      buckets.push(b);
      lastIndex = index;
    }
    previous = b.end = tick.seconds;
    b.users = tick.users;
    addMetrics(b, tick);
    for (const row of tick.rows) {
      if (row.kind === "message") {
        names.messages.add(row.name);
        const stat = b.messages.get(row.name) ?? empty();
        stat.count += row.count;
        b.messages.set(row.name, stat);
        continue;
      }
      if (row.kind !== "request" && row.kind !== "transaction" && row.kind !== "custom") continue;
      const group = isRequestTiming(row) ? "requests" : row.kind === "custom" ? "custom" : "transactions";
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
  const rates = (name?: string, group:Group="requests"): Series => {
    return {
      name: name ?? "Requests per second", unit: group === "messages" ? "msg/s" : group === "custom" ? "samples/s" : group === "transactions" ? "TPS" : "RPS",
      avg: end > start ? buckets.reduce((sum,b) => sum + (name === undefined ? b.count : b[group].get(name)?.count ?? 0),0) / Math.max(measuredIntervals ? .000001 : 1,rateSeconds ?? (end-start)) : null,
      values: buckets.map(b => {
        const count = name === undefined ? b.count : b[group].get(name)?.count ?? 0;
        return b.vuOnly ? null : count / Math.max(measuredIntervals ? .000001 : 1,b.end - b.start);
      }),
    };
  };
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
  // Only browser actions, page metrics and legacy scores remain in the custom group.
  const actions = [...names.custom].filter(isBrowserAction).sort();
  const scores = [...names.custom].filter(n => !pageMetricOf(n) && isScore("custom", n)).sort();
  const score = (name: string): Series => {
    const t = times(name, "custom"), of = (v: number | null | undefined) => v == null ? v ?? null : v / 1000;
    return { ...t, unit: "score", min: of(t.min), avg: of(t.avg), max: of(t.max), values: t.values.map(v => of(v)) };
  };
  const pages = new Map<string, string[]>();
  for (const name of names.custom) {
    const metric = pageMetricOf(name);
    if (metric) pages.set(metric.context, [...pages.get(metric.context) ?? [], metric.metric]);
  }
  const contexts = [...pages.keys()].sort();
  const pageName = (context: string, metric: string) => context + " › " + metric;
  const pageTimes = contexts.flatMap((context): { key: string; legendLabel: string; title: string; series: Series[]; times?: number[] }[] => {
    const metrics = PAGE_METRIC_ORDER.filter(m => m !== "CLS" && pages.get(context)!.includes(m));
    return metrics.length ? [{ key: PAGE_TIMES + context, legendLabel: "Metric", title: `Page metrics · ${context}`,
      series: metrics.map(m => ({ ...times(pageName(context, m), "custom"), name: m })) }] : [];
  });
  const pageScores = contexts.filter(context => pages.get(context)!.includes("CLS"))
    .map(context => ({ ...score(pageName(context, "CLS")), name: context }));
  const users: Series = { name: "Active virtual users", unit: "VU", values: buckets.map(b => b.users) };
  const overviewRate = { ...rates(), color: "#41ae86" };
  const latency=times();
  const network = (["sentBytes", "receivedBytes"] as const).map((key): Series => {
    let bytes = 0, seconds = 0;
    const values = buckets.map(b => {
      const count = b[key], duration = b.end-b.start;
      if (count == null || duration <= 0) return null;
      bytes += count;
      seconds += duration;
      return count / 1024 / duration;
    });
    return {name: key === "sentBytes" ? "Sent" : "Received", unit: "KiB/s", values, avg: seconds ? bytes/1024/seconds : null};
  });
  // Distributed resource names are prefixed with the generator ID. IDs
  // cannot contain a colon. Keep the unprefixed standalone series intact.
  const capacities = new Map<string, number>();
  for (const b of buckets) for (const [key,value] of Object.entries(b.resources ?? {})) {
    if (key.endsWith(":cpu_capacity")) capacities.set(key.slice(0,-":cpu_capacity".length),value);
  }
  const sources = [...capacities.keys()].sort();
  const generatorNetwork = sources.flatMap(id=>["sent","received"].map((direction):Series=>({
    name: id + (direction==="sent" ? " · Sent" : " · Received"), unit:"KiB/s",
    values: buckets.map(b=>{
      const value=b.resources?.[id+":generator_"+direction+"_bytes_per_second"];
      return value == null ? null : value/1024;
    })
  })).filter(s=>s.values.some(v=>v!=null)));
  const resource = (unit: Unit, divisor: number) => (key: string, name: string, description?: string): Series[] => {
    const values = buckets.map(b => b.resources?.[key] == null ? null : b.resources[key]/divisor);
    return values.some(v => v != null) ? [{name, unit, values, ...(description ? {description} : {})}] : [];
  };
  const percent = resource("%", 1);
  // These are already shares of the whole machine, including other processes.
  const hostCpu = (sources.length ? sources : [""]).flatMap(id => {
    const prefix = id ? id + ":" : "";
    const label = id ? id + " · " : "";
    return [
      ...percent(prefix + "host_cpu_percent", label + "Total"),
      ...percent(prefix + "host_user_cpu_percent", label + "User"),
      ...percent(prefix + "host_system_cpu_percent", label + "System (kernel)"),
    ];
  });
  const gauges = (metric: string, unit: Unit, divisor: number): Series[] => {
    const series = resource(unit, divisor);
    const processes = [...buckets].reverse().find(b => b.resources?.browser_processes != null)?.resources?.browser_processes;
    const counted = processes == null ? "" : ` ${processes} at the last sample.`;
    const browser = metric === "cpu_percent"
      ? series("browser_cpu_percent", "Browsers", `${BROWSER_PROCESSES} 100% is one logical CPU.${counted}`)
      : BROWSER_MEMORY.flatMap(([key, name, measure]) => series(key, name, `${BROWSER_PROCESSES} ${measure}${counted}`));
    const distributed = sources.flatMap(id => [
      ...series(id+":generator_"+metric, id),
      ...(metric === "cpu_percent"
        ? series(id+":browser_cpu_percent", id+" · Browsers")
        : BROWSER_MEMORY.flatMap(([key,name,measure])=>series(id+":"+key,id+" · "+name,measure))),
    ].map(s=>({...s,cpuCapacity:capacities.get(id)})));
    return [...series("controller_"+metric, "BreakTest Studio"), ...series("generator_"+metric, "Load generator"), ...distributed, ...browser];
  };
  const monitors = new Set<string>();
  const imported = new Set<string>();
  for (const bucket of buckets) {
    for (const key of Object.keys(bucket.resources ?? {})) {
      if (key.startsWith("neoload-monitor/")) monitors.add(key);
      if (key.startsWith("neoload/")) imported.add(key);
    }
  }
  const monitorCharts = [
    ["cpu", "CPU load"], ["jvm", "JVM memory used"], ["os", "OS memory used"],
  ].flatMap(([metric, title]) => {
    const prefix = "neoload-monitor/" + metric + "/";
    const series = [...monitors].sort().filter(key => key.startsWith(prefix)).map((key): Series => ({
      name: key.slice(prefix.length), unit: "%", connectSamples: true, values: buckets.map(b => b.resources?.[key] ?? null),
    }));
    return series.length ? [{key: "neoload-" + metric, legendLabel: "Host", title, series, times: undefined}] : [];
  });
  const categories = new Set<string>();
  for (const b of buckets) {
    const types = b.errorTypes ??= {};
    const classified = Object.values(types).reduce((sum,n) => sum+n, 0);
    if (b.errors > classified) types[UNCLASSIFIED] = b.errors-classified;
    for (const name of Object.keys(types)) categories.add(name);
  }
  const errorSeries = [...categories].sort().map((name): Series => ({
    name, unit: "errors", values: buckets.map(b => b.errorTypes?.[name] ?? 0),
  }));
  return { width, autoWidth, end, averageMs:latency.avg, starts: buckets.map(b => b.start),
    // A distributed first interval fills incrementally. Its point moves
    // forward with each new measurement instead of staying pinned to zero.
    times: buckets.map((b,i) => i === 0 && ticks[0]?.generatorInterval == null ? b.start : b.end), charts: [
    { key: "load-overview", legendLabel: "Metric", title: "Virtual users and errors", series: [users,{name:"Failed samples",unit:"errors" as Unit,values:buckets.map(b=>b.errors)}] },
    { key: "request-overview", legendLabel: "Metric", title: "RPS vs response time", times: buckets.at(-1)?.vuOnly ? [] : undefined, series: [overviewRate, latency] },
    { key: "request-duration", legendLabel: "Request", title: "Response time per request", series: requests.map(n=>times(n)) },
    { key: "request-rate", legendLabel: "Request", title: "RPS per request", series: requests.map(n=>rates(n)) },
    ...(names.messages.size ? [
      { key: "message-rate", legendLabel: "Stream", title: "Messages received per second", series: [...names.messages].sort().map(n=>rates(n,"messages")) },
    ] : []),
    { key: "transaction-duration", legendLabel: "Transaction", title: "Duration per transaction", series: transactions.map(n=>times(n,"transactions")) },
    { key: "transaction-rate", legendLabel: "Transaction", title: "TPS per transaction", series: transactions.map(n=>rates(n,"transactions")) },
    ...(actions.length ? [
      { key: "action-duration", legendLabel: "Action", title: "Browser action timings", series: actions.map(n => ({ ...times(n, "custom"), name: seriesName("custom", n), displayName: metricLabel("custom", n) })) },
    ] : []),
    ...(scores.length ? [
      { key: "custom-score", legendLabel: "Sample", title: "Custom sample scores", series: scores.map(score) },
      { key: "score-rate", legendLabel: "Score", title: "Scores per second", series: scores.map(n => rates(n, "custom")) },
    ] : []),
    ...pageTimes,
    ...(pageScores.length ? [
      { key: "page-scores", legendLabel: "Transaction", title: "Page metrics · CLS", series: pageScores },
    ] : []),
    ...[...imported].sort().map((key): { key: string; legendLabel: string; title: string; series: Series[]; times?: number[] } => ({
      key, legendLabel: "Metric", title: "NeoLoad · " + key.slice(8),
      series: [{ name: key.slice(8), unit: "score" as Unit, values: buckets.map(b => b.resources?.[key] ?? null) }],
    })),
    { key: "network", legendLabel: "Direction", title: "Network throughput", series: generatorNetwork.length ? generatorNetwork : network },
    ...(monitorCharts.length ? monitorCharts : [
      { key: "cpu", legendLabel: "Process", title: "Process CPU usage", series: gauges("cpu_percent", "%", 1) },
      ...(hostCpu.length ? [{ key: "host-cpu", legendLabel: "Host", title: "Host CPU usage", series: hostCpu }] : []),
      { key: "memory", legendLabel: "Process", title: "Process memory", series: gauges("rss_bytes", "MiB", 1024*1024) },
    ]),
    { key: "error-types", legendLabel: "Error", title: "Errors by type", series: errorSeries },
  ] };
}

/** Preserve lifetime counts and weighted means while coarsening older chart intervals.
 * Keep the last minute at native resolution for the live view and scatter selection.
 * A merged interval has cumulative percentiles at its end but no zoom histogram. */
export function compactLiveTicks(ticks: Tick[]): Tick[] {
  if (ticks.length <= 720) return ticks;
  const recent = ticks.slice(-60);
  const width = Math.max(2, 2 ** Math.ceil(Math.log2(recent[0].seconds / 300)));
  const older: Tick[] = [];
  let bucket = -1;
  let rows = new Map<string, Tick["rows"][number]>();
  for (const tick of ticks.slice(0, -60)) {
    const index = Math.floor(tick.seconds / width);
    if (index !== bucket) {
      rows = new Map();
      older.push({...tick, sentBytes:undefined, receivedBytes:undefined, resources:undefined, errorTypes:undefined, startup:false, rows:[]});
      bucket = index;
    }
    const merged = older[older.length - 1];
    addMetrics(merged, tick);
    if (tick.generatorInterval != null) merged.generatorInterval = tick.generatorInterval;
    Object.assign(merged, {seconds:tick.seconds,users:tick.users,requests:tick.requests,errors:tick.errors,droppedArrivals:tick.droppedArrivals});
    for (const row of tick.rows) {
      const key = JSON.stringify([row.kind,row.name,row.parent]);
      const prev = rows.get(key);
      if (!prev) {
        const {latencyBins,points,...stat} = row;
        rows.set(key,stat);
        merged.rows.push(stat);
      } else {
        if (row.kind === "message") {
          prev.count += row.count;
          continue;
        }
        const count = prev.count + row.count;
        prev.avgMs = count ? (prev.avgMs * prev.count + row.avgMs * row.count) / count : 0;
        prev.count = count;
        prev.errors += row.errors;
        const min = Math.min(prev.minMs ?? Infinity,row.minMs ?? Infinity);
        if (Number.isFinite(min)) prev.minMs = min;
        prev.maxMs = Math.max(prev.maxMs,row.maxMs);
        prev.p50Ms = row.p50Ms ?? prev.p50Ms;
        prev.p95Ms = row.p95Ms ?? prev.p95Ms;
        prev.p99Ms = row.p99Ms ?? prev.p99Ms;
      }
    }
  }
  return [...older,...recent];
}

export const scatterLimit = 250_000;

/** Both inputs are chronological. A worker can report late, so merge the
 * overlapping tail only. New arrivals win ties at the retention boundary. */
function appendScatterSamples(previous: RawPoint[], incoming: RawPoint[]): RawPoint[] {
  if (!incoming.length) return previous;
  let split = previous.length;
  while (split && previous[split - 1][0] > incoming[0][0]) split--;
  const tail = split === previous.length ? incoming
    : previous.slice(split).concat(incoming).sort((a,b) => a[0] - b[0]);
  if (tail.length >= scatterLimit) return tail.slice(-scatterLimit);
  if (split === previous.length && split + tail.length <= scatterLimit) return previous.concat(tail);
  return previous.slice(Math.max(0, split + tail.length - scatterLimit), split).concat(tail);
}

/** Merge a refreshed DB snapshot with the live tail. Only the overlap
 * needs matching. Keep live microseconds and genuine same-millisecond twins. */
export function mergeScatterSamples(history: RawPoint[], live: RawPoint[]): RawPoint[] {
  if (!live.length) return history.slice(-scatterLimit);
  const last = history.at(-1)?.[0];
  if (last == null || last < live[0][0]) return appendScatterSamples(history, live);
  const identity = ([at, us, ok]: RawPoint) => at + "/" + Math.floor(us / 1000) + "/" + (ok !== false);
  const counts = new Map<string, number>();
  for (const sample of live) {
    if (sample[0] > last) break;
    const key = identity(sample);
    counts.set(key, (counts.get(key) ?? 0) + 1);
  }
  const previous = history.filter(sample => {
    if (sample[0] < live[0][0]) return true;
    const key = identity(sample), matches = counts.get(key) ?? 0;
    if (!matches) return true;
    counts.set(key, matches - 1);
    return false;
  });
  return appendScatterSamples(previous, live);
}

/** A live selection gets provisional and committed snapshots as the DB catches up.
 * Keep the stream separate so a refreshed snapshot never discards later points. */
export class LiveScatter {
  private history: RawPoint[] = [];
  private live: RawPoint[] = [];
  private shown: RawPoint[] = [];
  private queued: RawPoint[] = [];

  /** Holds points until the next `flush`. However long that takes, as while the window is
   * hidden, only points beyond what the scatter keeps are let go. */
  queue(points: RawPoint[]) {
    for (const point of points) this.queued.push(point);
    if (this.queued.length > scatterLimit * 2) this.queued = this.queued.slice(-scatterLimit);
  }

  flush() {
    const points = this.queued;
    this.queued = [];
    return this.append(points);
  }

  snapshot(points: RawPoint[]) {
    this.history = points;
    this.shown = mergeScatterSamples(points, this.live);
    return this.shown;
  }

  append(points: RawPoint[]) {
    if (!points.length) return this.shown;
    points.sort((a,b) => a[0] - b[0]);
    this.live = appendScatterSamples(this.live, points);
    const last = this.history.at(-1)?.[0];
    if (last == null || (this.live.length === scatterLimit && this.live[0][0] > last)) {
      this.history = [];
      this.shown = this.live;
    } else if (points[0][0] <= last) {
      this.shown = mergeScatterSamples(this.history, this.live);
    } else {
      this.shown = appendScatterSamples(this.shown, points);
    }
    return this.shown;
  }
}

// Standalone ticks may arrive together after startup. Catch up to engine
// time without ever moving the viewport back on delayed measurements.
export function standaloneMetricClock(
  clock: { engineSeconds: number; zeroAt: number } | null,
  engineSeconds: number,
  now: number,
) {
  const origin = clock?.engineSeconds ?? engineSeconds;
  const zeroAt = now - Math.max(0, engineSeconds - origin) * 1000;
  return !clock || zeroAt < clock.zeroAt ? { engineSeconds: origin, zeroAt } : clock;
}
