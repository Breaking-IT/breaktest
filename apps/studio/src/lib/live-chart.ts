import type { Tick } from "./backend.ts";

export type Unit = "RPS" | "ms" | "VU";
export type Series = { name: string; unit: Unit; values: (number | null)[] };
type Count = { count: number; totalMs: number };
type Bucket = Count & { end: number; start: number; users: number; requests: Map<string, Count> };

export function niceStep(value: number) {
  if (value <= 0) return 1;
  const magnitude = 10 ** Math.floor(Math.log10(value));
  return ([1, 2, 5, 10].find(n => n * magnitude >= value) ?? 10) * magnitude;
}

export function timeStep(end: number) {
  return [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 21600, 43200, 86400].find(s => end <= 6 * s) ?? niceStep(end / 6);
}

export function runSeries(ticks: Tick[]) {
  const end = ticks.at(-1)?.seconds ?? 0;
  const width = end < 600 ? 1 : Math.max(2, niceStep(end / 600));
  const buckets: Bucket[] = [];
  const names = new Set<string>();
  let previous = 0, lastIndex = -1;
  for (const tick of ticks) {
    if (tick.seconds <= previous) continue;
    const index = Math.floor(previous / width);
    let b = buckets.at(-1);
    if (!b || index !== lastIndex) {
      b = { start: previous, end: tick.seconds, users: tick.users, requests: new Map(), count: 0, totalMs: 0 };
      buckets.push(b);
      lastIndex = index;
    }
    previous = b.end = tick.seconds;
    b.users = tick.users;
    for (const row of tick.rows) {
      if (row.kind !== "request") continue;
      names.add(row.name);
      const stat = b.requests.get(row.name) ?? { count: 0, totalMs: 0 };
      const time = row.avgMs * row.count;
      stat.count += row.count;
      stat.totalMs += time;
      b.requests.set(row.name, stat);
      b.count += row.count;
      b.totalMs += time;
    }
  }
  const rates = (name?: string): Series => ({
    name: name ?? "Requests per second", unit: "RPS",
    values: buckets.map(b => (name === undefined ? b.count : b.requests.get(name)?.count ?? 0) / (b.end - b.start)),
  });
  const times = (name?: string): Series => ({
    name: name ?? "Average response time", unit: "ms",
    values: buckets.map(b => {
      const s = name === undefined ? b : b.requests.get(name);
      return s?.count ? s.totalMs / s.count : null;
    }),
  });
  const requests = [...names].sort();
  const users: Series = { name: "Active virtual users", unit: "VU", values: buckets.map(b => b.users) };
  return { times: buckets.map(b => b.end), charts: [
    { title: "RPS vs response time", series: [rates(), times()] },
    { title: "Virtual users", series: [users] },
    { title: "Response time per request", series: requests.map(times) },
    { title: "RPS per request", series: requests.map(rates) },
  ] };
}
