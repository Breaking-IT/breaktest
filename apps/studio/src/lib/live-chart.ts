import type { Tick } from "./backend.ts";

export type Unit = "RPS" | "TPS" | "ms" | "VU" | "errors";
export type Series = { name: string; unit: Unit; values: (number | null)[] };
type Count = { count: number; totalMs: number };
type Bucket = Count & { errors:number; end: number; start: number; users: number; requests: Map<string, Count>; transactions: Map<string, Count> };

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

export function runSeries(ticks: Tick[], granularity = 0) {
  const end = ticks.at(-1)?.seconds ?? 0;
  const metricNames = new Set<string>();
  if (!granularity) for (const tick of ticks) for (const row of tick.rows) metricNames.add(row.kind+"\0"+row.name);
  const metrics=metricNames.size;
  const target = Math.min(600,Math.max(30,Math.floor(3600 / Math.max(1,metrics))));
  const width = granularity || granularities.find(s=>end/s<=target) || granularities.at(-1)!;
  const buckets: Bucket[] = [];
  const names = {requests:new Set<string>(), transactions:new Set<string>()};
  let previous = 0, lastIndex = -1;
  for (const tick of ticks) {
    if (tick.seconds <= previous) continue;
    const index = Math.floor(previous / width);
    let b = buckets.at(-1);
    if (!b || (index !== lastIndex && !shortFinal(tick,previous))) {
      b = { errors:0, start: previous, end: tick.seconds, users: tick.users, requests: new Map(), transactions:new Map(), count: 0, totalMs: 0 };
      buckets.push(b);
      lastIndex = index;
    }
    previous = b.end = tick.seconds;
    b.users = tick.users;
    for (const row of tick.rows) {
      if (row.kind !== "request" && row.kind !== "transaction") continue;
      const group = row.kind === "request" ? "requests" : "transactions";
      names[group].add(row.name);
      const stat = b[group].get(row.name) ?? { count: 0, totalMs: 0 };
      const time = row.avgMs * row.count;
      stat.count += row.count;
      stat.totalMs += time;
      b[group].set(row.name, stat);
      if (group === "transactions") continue;
      b.errors += row.errors;
      b.count += row.count;
      b.totalMs += time;
    }
  }
  type Group = keyof typeof names;
  const rates = (name?: string, group:Group="requests"): Series => ({
    name: name ?? "Requests per second", unit: group==="requests" ? "RPS" : "TPS",
    values: buckets.map(b => (name === undefined ? b.count : b[group].get(name)?.count ?? 0) / Math.max(1,b.end - b.start)),
  });
  const times = (name?: string, group:Group="requests"): Series => ({
    name: name ?? "Average response time", unit: "ms",
    values: buckets.map(b => {
      const s = name === undefined ? b : b[group].get(name);
      return s?.count ? s.totalMs / s.count : null;
    }),
  });
  const requests = [...names.requests].sort();
  const transactions = [...names.transactions].sort();
  const users: Series = { name: "Active virtual users", unit: "VU", values: buckets.map(b => b.users) };
  return { width, times: buckets.map(b => b.end), charts: [
    { title: "RPS vs response time", series: [rates(), times()] },
    { title: "Virtual users and errors", series: [users,{name:"Failed requests",unit:"errors" as Unit,values:buckets.map(b=>b.errors)}] },
    { title: "Response time per request", series: requests.map(n=>times(n)) },
    { title: "RPS per request", series: requests.map(n=>rates(n)) },
    { title: "Duration per transaction", series: transactions.map(n=>times(n,"transactions")) },
    { title: "TPS per transaction", series: transactions.map(n=>rates(n,"transactions")) },
  ] };
}
