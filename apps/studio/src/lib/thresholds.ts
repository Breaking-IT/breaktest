/// <reference path="../../../../packages/breaktest/native.d.ts" />
import type { Threshold, ThresholdMetric } from "breaktest/native";

export type Rule = Threshold;
export type Metric = ThresholdMetric;
export type Observation = { scope: Rule["scope"]; name: string | null; count: number; values: Record<Metric, number> };
export type RecentRun = { at: number; observations: Observation[] };
export type RecentRuns = (test: string) => RecentRun[];
export const recentThresholdRuns = Symbol("recent threshold runs");
export const metricLabels: Record<Metric, string> = {
  minMs: "Minimum (ms)", avgMs: "Average (ms)", p50Ms: "p50 (ms)", p75Ms: "p75 (ms)",
  p90Ms: "p90 (ms)", p95Ms: "p95 (ms)", p99Ms: "p99 (ms)", maxMs: "Maximum (ms)",
  failedCount: "Failed count", errorPct: "Failed (%)",
};

export function suggestedLimit(metric: Metric, observed: number, headroom: number): number {
  const adjusted = observed * (1 + headroom / 100);
  if (metric === "failedCount") return Math.ceil(adjusted);
  const rounded = Math.ceil(adjusted * 1000) / 1000;
  return metric === "errorPct" ? Math.min(100, rounded) : rounded;
}
