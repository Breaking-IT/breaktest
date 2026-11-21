/// <reference path="../../../../packages/breaktest/index.d.ts" />
import type { Backend, OutlineNode, RunRecord, RunDetail, RunStats, Summary } from "./backend.ts";
import type { TypeScriptNode } from "./typescript-plan.ts";
import { isStreamKind } from "./stream-steps.ts";
import type { Threshold as SourceRule } from "breaktest";
export type { SourceRule };
import type { Threshold, ThresholdMetric } from "breaktest/native";

export type Rule = Threshold;
export type Metric = ThresholdMetric;
export const comparisons = { lt: "<", lte: "<=", gt: ">", gte: ">=", eq: "==", neq: "!=" } as const;
type Comparison = keyof typeof comparisons;
const keys = Object.keys(comparisons) as Comparison[];

export function comparisonOf(source: SourceRule): Rule {
  for (const key of keys) {
    const limit = source[key];
    if (limit !== undefined) return { scope: source.scope, aggregation: source.aggregation, name: source.name, metric: source.metric, condition: comparisons[key], limit };
  }
  return source as Rule;
}

export function writeRule(rule: Rule): SourceRule {
  const key = keys.find(k => comparisons[k] === (rule.condition ?? "<="))!;
  return { scope: rule.scope, ...(rule.aggregation === "individual" ? {aggregation: "individual"} : {}), ...(rule.name ? {name: rule.name} : {}), metric: rule.metric, [key]: rule.limit } as SourceRule;
}

export type Observation = { scope: Rule["scope"]; name: string | null; count: number; individual?: boolean; values: Partial<Record<Metric, number>> };
export type RecentRun = { at: number; name?: string; id?: string; observations: Observation[] };
export type RecentRuns = (test: string) => Promise<RecentRun[]>;
export const recentThresholdRuns = Symbol("recent threshold runs");
export const metricLabels: Record<Metric, string> = {
  minMs: "Minimum (ms)", avgMs: "Average (ms)", p50Ms: "p50 (ms)", p75Ms: "p75 (ms)",
  p90Ms: "p90 (ms)", p95Ms: "p95 (ms)", p99Ms: "p99 (ms)", maxMs: "Maximum (ms)",
  failedCount: "Failed count", errorPct: "Failed (%)", peakRpm: "Peak RPM",
};

export function suggestedLimit(metric: Metric, observed: number, headroom: number): number {
  if (metric === "peakRpm") return Math.ceil(observed * Math.max(0, 1 - headroom / 100));
  const adjusted = observed * (1 + headroom / 100);
  if (metric === "failedCount") return Math.ceil(adjusted);
  const rounded = Math.ceil(adjusted * 1000) / 1000;
  return metric === "errorPct" ? Math.min(100, rounded) : rounded;
}

export function scriptSampleNames(outline: OutlineNode[]) {
  const names = { request: new Set<string>(), transaction: new Set<string>() };
  function visit(nodes: OutlineNode[]) {
    for (const node of nodes) {
      if (node.disabled) continue;
      const label = (node as TypeScriptNode).sampleName;
      if (node.kind === "transaction" && label !== null) names.transaction.add(label ?? node.label);
      if (label !== null && (node.kind === "request" || isStreamKind(node.kind) || ["udpSend", "udpReceive"].includes(node.kind))) names.request.add(label ?? node.label);
      visit(node.children);
    }
  }
  visit(outline);
  return names;
}

function legacyObservation(scope: Rule["scope"], name: string | null, rows: RunStats[], peak?: number): Observation {
  const count = rows.reduce((n, row) => n + row.count, 0);
  const errors = rows.reduce((n, row) => n + row.errors, 0);
  const values: Observation["values"] = { failedCount: errors, errorPct: 100 * errors / count };
  if (peak != null) values.peakRpm = peak;
  // Historic final timing statistics represent successful samples. Only reuse them
  // when that is the full population used by the threshold engine.
  if (errors === 0) {
    if (rows.every(r => r.avg != null)) values.avgMs = rows.reduce((n, r) => n + r.avg! * r.count, 0) / count;
    if (rows.every(r => r.min != null)) values.minMs = rows.reduce((n, r) => Math.min(n, r.min!), Infinity);
    if (rows.every(r => r.max != null)) values.maxMs = rows.reduce((n, r) => Math.max(n, r.max!), -Infinity);
    if (rows.length === 1) {
      for (const p of ["p50","p75","p90","p95","p99"] as const) {
        const value = rows[0][p];
        if (value != null) values[`${p}Ms`] = value;
      }
    }
  }
  return { scope, name, count, values };
}

export function storedObservations(record: RunRecord, detail: RunDetail): Observation[] {
  if (detail.summary.thresholdBaseline?.length && !record.trimOriginUs) return detail.summary.thresholdBaseline;
  const result: Observation[] = [];
  for (const scope of ["request", "transaction"] as const) {
    const group = scope === "request" ? "requests" : "transactions";
    const custom = new Set(detail.summary.rows.filter(r => r.kind === "custom").map(r => JSON.stringify([r.name, r.parent ?? null])));
    const rows = detail.finalStatistics[group].filter(r => r.count && (scope !== "request" || !custom.has(JSON.stringify([r.name, r.parent ?? null]))));
    if (!rows.length) continue;
    const grouped = new Map<string, RunStats[]>();
    for (const row of rows) {
      const list = grouped.get(row.name) ?? [];
      list.push(row);
      grouped.set(row.name, list);
    }
    const peak = record.totals?.[group].maxRpm;
    const overallPeak = scope === "transaction" || !custom.size ? peak : undefined;
    result.push(legacyObservation(scope, null, rows, overallPeak));
    for (const [name, samples] of grouped) {
      result.push(legacyObservation(scope, name, samples, grouped.size === 1 ? overallPeak : samples.length === 1 ? samples[0].maxRpm : undefined));
    }
  }
  // Saved verdicts carry exact engine observations even in older bundles.
  if (!record.trimOriginUs) for (const rule of record.thresholds ?? []) {
    const row = result.find(r => r.scope === rule.scope && r.name === (rule.name ?? null));
    if (row && rule.observed != null) row.values[rule.metric] = rule.observed;
  }
  return result;
}

export async function savedThresholdRuns(api: Backend, project: string, test: string): Promise<RecentRun[]> {
  const records = (await api.history(project)).filter(r => r.status === "finished" ||
    (r.status === "failed" && !r.error && !r.scriptErrors && r.thresholds?.some(t => !t.passed && (!t.reason || t.reason === "no matching samples"))));
  const chosen = [...records.filter(r => r.test === test).slice(0, 3), ...records.filter(r => r.test !== test).slice(0, 3)];
  const runs: RecentRun[] = [];
  let lastError;
  for (const record of chosen) {
    try {
      const observations = storedObservations(record, await api.runDetail(project, record.id));
      if (observations.length) runs.push({ id: record.id, at: record.startedMs, name: record.name, observations });
    } catch (error) { lastError = error; }
  }
  if (!runs.length && lastError) throw lastError;
  return runs;
}

export function suggestionSamples(rows: Observation[], scope: Rule["scope"]): Observation[] {
  const matching = rows.filter(row => row.scope === scope);
  const members = matching.filter(row => row.name !== null);
  const combined = matching.filter(row => row.name === null);
  if (!members.length) return combined;
  const values: Observation["values"] = {};
  for (const metric of Object.keys(metricLabels) as Metric[]) {
    const observations = members.map(row => row.values[metric]);
    if (observations.every((v): v is number => typeof v === "number")) {
      values[metric] = observations.reduce((worst, v) => metric === "peakRpm" ? Math.min(worst, v) : Math.max(worst, v));
    }
  }
  return [...combined, {scope, name: null, individual: true, count: members.length, values}, ...members];
}

/** `bt run` exits 1 when a threshold fails. Tell that apart from an engine or result failure:
 * the run was saved, nothing else went wrong, and at least one verdict failed. */
export function failedOnlyThresholds(summary: Summary | null, exitCode: number | null | undefined, saved: boolean): boolean {
  return exitCode === 1 && saved && !!summary && !summary.scriptErrors && !summary.written?.error && !summary.csv?.error
    && !!summary.thresholds?.some(rule => !rule.passed);
}
