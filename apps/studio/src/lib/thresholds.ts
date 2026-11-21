/// <reference path="../../../../packages/breaktest/index.d.ts" />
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
    if (limit !== undefined) return { scope: source.scope, name: source.name, metric: source.metric, condition: comparisons[key], limit };
  }
  return source as Rule;
}

export function writeRule(rule: Rule): SourceRule {
  const key = keys.find(k => comparisons[k] === (rule.condition ?? "<="))!;
  return { scope: rule.scope, ...(rule.name ? {name: rule.name} : {}), metric: rule.metric, [key]: rule.limit } as SourceRule;
}

export type Observation = { scope: Rule["scope"]; name: string | null; count: number; values: Record<Metric, number> };
export type RecentRun = { at: number; observations: Observation[] };
export type RecentRuns = (test: string) => RecentRun[];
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
