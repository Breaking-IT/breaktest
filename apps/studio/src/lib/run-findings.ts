import type { Summary, Tick } from "./backend.ts";

// CPU counters use one core as 100%. Never compare a multi-core process
// with an unscaled 90%, or attribute a whole host's CPU to a generator.
export function runWarnings(ticks: Tick[], summary?: Summary | null, status?: string) {
  const messages: string[] = [];
  if (status === "incomplete" || summary?.failure) messages.push("Incomplete run. Check generator and engine logs before using these results.");
  const drops = summary?.droppedArrivals ?? ticks.at(-1)?.droppedArrivals;
  if (drops) messages.push(`${drops.toLocaleString()} dropped arrivals. The user limit prevented the scheduled load.`);
  if (summary?.interrupted) messages.push(`${summary.interrupted.toLocaleString()} interrupted requests are excluded from timings.`);
  if (summary?.scriptErrors) messages.push(`${summary.scriptErrors.toLocaleString()} script errors. Check the run log.`);
  const peaks = new Map<string, number>();
  for (const tick of ticks) {
    if (!tick.resources || tick.startup) continue;
    for (const [key, cpu] of Object.entries(tick.resources)) {
      if (key !== "generator_cpu_percent" && !key.endsWith(":generator_cpu_percent")) continue;
      const prefix = key.slice(0, -"generator_cpu_percent".length);
      const cores = prefix ? tick.resources[prefix+"cpu_capacity"] : tick.logicalCpus ?? summary?.logicalCpus;
      if (!cores || cores <= 0) continue;
      const id = prefix.slice(0,-1) || "Load generator";
      const percent = cpu / cores;
      if (percent >= 90) peaks.set(id, Math.max(percent, peaks.get(id) ?? 0));
    }
  }
  for (const [id,peak] of peaks) messages.push(`${id} reached ${peak.toFixed(0)}% of available CPU. Check generator capacity.`);
  return messages;
}

export type RunScenario = {
  loadFormat?: number;
  profile?:string|null; durationSeconds:number; maxUsers?:number; sequence:boolean;
  workloads:{name:string; profile?:string; load:string; open:boolean; newUserEachIteration:boolean}[];
};
export type RunMetadata = {
  version:string; os:string; arch:string; cpus?:number; memoryBytes?:number;
  generators?:number; gitCommit?:string; httpVersion?:string; verifyTls?:string; connectionsPerHost?:number; keepAlive?:boolean;
};
export function runDetails(summary: Summary | null) {
  const m = summary?.runMetadata;
  if (!m) return [];
  return [
    ["BreakTest",m.version], ["Controller", [m.os,m.arch].join(" ")],
    ["Controller CPUs",m.cpus], ["Controller memory",m.memoryBytes ? (m.memoryBytes/2**30).toFixed(1)+" GiB" : null],
    ["Generators",m.generators], ["Git HEAD",m.gitCommit], ["Default HTTP version",m.httpVersion],
    ["TLS verification policy",m.verifyTls], ["Default connections per host",m.connectionsPerHost],
    ["Default HTTP keep-alive",m.keepAlive==null ? null : m.keepAlive ? "Enabled" : "Disabled"],
    ["Timing precision",summary.metricsPrecision],
    ["Profile",summary.scenario?.profile], ["Planned duration",summary.scenario && summary.scenario.durationSeconds+" s"],
    ["Maximum users", summary.scenario?.maxUsers],
    ...(Array.isArray(summary.scenario?.workloads) ? summary.scenario.workloads.map(w => [w.name,
      [w.load, w.open ? "Open arrivals" : w.newUserEachIteration ? "Fresh user per iteration" : "Returning users"].join(" · ")]) : []),
  ].filter(([,v])=>v!=null);
}
