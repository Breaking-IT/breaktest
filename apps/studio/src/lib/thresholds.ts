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
    if (limit !== undefined) return { scope: source.scope, ...(source.tags ? {tags:source.tags} : {}), aggregation: source.aggregation, ...(source.transaction ? {transaction:source.transaction} : {}), name: source.name, metric: source.metric, condition: comparisons[key], limit };
  }
  return source as Rule;
}

export function changeScope(rule: Rule, scope: Rule["scope"]): Partial<Rule> {
  const target = { scope, name: undefined, transaction: undefined };
  if (scope === "test") return {...target, aggregation: undefined, metric: "droppedArrivals", condition: "<=", limit: 0};
  if (rule.scope === "test") return {...target, aggregation: undefined, metric: "p95Ms", condition: "<=", limit: 500};
  return target;
}

export function writeRule(rule: Rule): SourceRule {
  const key = keys.find(k => comparisons[k] === (rule.condition ?? "<="))!;
  return { scope: rule.scope, ...(rule.tags && Object.keys(rule.tags).length ? {tags:rule.tags} : {}), ...(rule.transaction ? {transaction:rule.transaction} : {}), ...(rule.aggregation === "individual" ? {aggregation: "individual"} : {}), ...(rule.name ? {name: rule.name} : {}), metric: rule.metric, [key]: rule.limit } as SourceRule;
}

export type Observation = { tags?:Rule["tags"]; scope: Rule["scope"]; name: string | null; count: number; transaction?: string; individual?: boolean; values: Partial<Record<Metric, number>>; /** Samples behind each value, where the pool itself was not kept. */ samples?: Partial<Record<Metric, number>> };
export type RecentRun = { at: number; name?: string; stopped?: boolean; id?: string; observations: Observation[] };
export type RecentRuns = (test: string) => Promise<RecentRun[]>;
export const recentThresholdRuns = Symbol("recent threshold runs");
export const metricLabels: Record<Metric, string> = {
  minMs: "Minimum (ms)", avgMs: "Average (ms)", p50Ms: "p50 (ms)", p75Ms: "p75 (ms)",
  p90Ms: "p90 (ms)", p95Ms: "p95 (ms)", p99Ms: "p99 (ms)", maxMs: "Maximum (ms)",
  droppedArrivals: "Dropped arrivals", failedCount: "Failed count", errorPct: "Failed (%)", peakRpm: "Peak RPM",
};

export function suggestedLimit(metric: Metric, observed: number, headroom: number): number {
  if (metric === "peakRpm") return Math.ceil(observed * Math.max(0, 1 - headroom / 100));
  const adjusted = observed * (1 + headroom / 100);
  if (metric === "failedCount" || metric === "droppedArrivals") return Math.ceil(adjusted);
  return metric === "errorPct" ? Math.min(100, Math.ceil(adjusted * 100) / 100) : Math.ceil(adjusted);
}

export function scriptSampleNames(outline: OutlineNode[]) {
  const names = { test: new Set<string>(), request: new Set<string>(), transaction: new Set<string>() };
  const children = new Map<string, Set<string>>();
  const standalone = new Set<string>();
  function visit(nodes: OutlineNode[], parent?: string) {
    for (const node of nodes) {
      if (node.disabled) continue;
      const label = (node as TypeScriptNode).sampleName;
      if (node.kind === "transaction" && label !== null) names.transaction.add(label ?? node.label);
      if (label !== null && (node.kind === "request" || isStreamKind(node.kind) || ["udpSend", "udpReceive"].includes(node.kind))) {
        const request = label ?? node.label;
        names.request.add(request);
        if (parent) {
          const list = children.get(parent) ?? new Set<string>();
          list.add(request);
          children.set(parent, list);
        } else standalone.add(request);
      }
      visit(node.children, node.kind === "transaction" ? label ?? node.label : parent);
    }
  }
  visit(outline);
  return { ...names, children, standalone };
}

function legacyObservation(scope: Rule["scope"], name: string | null, rows: RunStats[], peak?: number): Observation {
  const count = rows.reduce((n, row) => n + row.count, 0);
  const errors = rows.reduce((n, row) => n + row.errors, 0);
  const values: Observation["values"] = { failedCount: errors, errorPct: 100 * errors / count };
  if (peak != null) values.peakRpm = peak;
  // Legacy averages and extrema exclude failures. Reuse those only for clean runs.
  if (errors === 0) {
    if (rows.every(r => r.avg != null)) values.avgMs = rows.reduce((n, r) => n + r.avg! * r.count, 0) / count;
    if (rows.every(r => r.min != null)) values.minMs = rows.reduce((n, r) => Math.min(n, r.min!), Infinity);
    if (rows.every(r => r.max != null)) values.maxMs = rows.reduce((n, r) => Math.max(n, r.max!), -Infinity);
  }
  if (rows.length === 1 && count > errors) {
      for (const p of ["p50","p75","p90","p95","p99"] as const) {
        const value = rows[0][p];
        if (value != null) values[`${p}Ms`] = value;
      }
  }
  return { scope, name, count, values };
}

/** Seconds of the load that the run's own measurements leave out. Final statistics, which
 * stand in for them after a trim, cover everything. */
export function leftOutSeconds(record: RunRecord, detail: RunDetail): number | undefined {
  return !record.trimOriginUs && Array.isArray(detail.summary.thresholdBaseline) ? record.thresholdWarmupSeconds : undefined;
}

function tagIdentity(tags: Rule["tags"]) {
  return JSON.stringify(Object.entries(tags ?? {}).sort(([a],[b]) => a < b ? -1 : a > b ? 1 : 0));
}

function target(rule: Rule | Observation) {
  return JSON.stringify([rule.scope,rule.name,rule.transaction,tagIdentity(rule.tags)]);
}

export function storedObservations(record: RunRecord, detail: RunDetail): Observation[] {
  const drops = leftOutSeconds(record, detail) ? detail.summary.thresholdDroppedArrivals
    : detail.summary.droppedArrivals ?? record.droppedArrivals;
  // Null: the run ended during its warm-up, so there is nothing to judge.
  const test: Observation[] = !record.trimOriginUs && drops !== undefined
    ? [{scope:"test", name:null, count:drops === null ? 0 : 1, values:drops === null ? {} : {droppedArrivals:drops}}] : [];
  const baseline = record.trimOriginUs ? undefined : detail.summary.thresholdBaseline;
  // Only reuse a tagged measurement for the identical pool. Dashboard averages
  // include custom samples, while engine threshold rules exclude them.
  const tagged = new Map<string, Observation>();
  if (!record.trimOriginUs) for (const rule of record.thresholds ?? []) {
    if (!Object.keys(rule.tags ?? {}).length || rule.observed == null) continue;
    const id = target(rule);
    const row: Observation = tagged.get(id) ?? {scope:rule.scope,name:rule.name ?? null,transaction:rule.transaction ?? undefined,
      tags:rule.tags,count:0,values:{}};
    row.values[rule.metric] = rule.observed;
    if (rule.sampleCount != null) (row.samples ??= {})[rule.metric] = rule.sampleCount;
    tagged.set(id,row);
  }
  // A sample missing here completed during the warm-up: the final statistics still have it.
  if (leftOutSeconds(record, detail)) return [...baseline!, ...test, ...tagged.values()];
  if (baseline?.length && (!detail.finalStatistics || baseline.some(row => row.transaction))) return [...baseline, ...test, ...tagged.values()];
  const result: Observation[] = [...test];
  for (const scope of ["request", "transaction"] as const) {
    const group = scope === "request" ? "requests" : "transactions";
    const custom = new Set(detail.summary.rows.filter(r => r.kind === "custom").map(r => JSON.stringify([r.name, r.parent ?? null])));
    const rows = detail.finalStatistics[group].filter(r => r.count && (scope !== "request" || !custom.has(JSON.stringify([r.name, r.parent ?? null]))));
    if (!rows.length) continue;
    const grouped = new Map<string, RunStats[]>();
    for (const row of rows) {
      if (scope === "request" && row.parent) result.push({...legacyObservation(scope, row.name, [row], row.maxRpm ?? undefined), transaction: row.parent});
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
    if (Object.keys(rule.tags ?? {}).length) continue;
    const row = result.find(r => r.scope === rule.scope && r.transaction === (rule.transaction ?? undefined) && r.name === (rule.name ?? null));
    if (row && rule.observed != null) row.values[rule.metric] = rule.observed;
  }
  if (baseline?.length) return [...baseline, ...test, ...tagged.values(), ...result.filter(row => row.transaction && !baseline.some(b => b.transaction === row.transaction && b.name === row.name))];
  return [...result, ...tagged.values()];
}

export function canEvaluate(run: RunRecord): boolean {
  if (run.error || run.scriptErrors || run.recovered) return false;
  return run.status === "finished" || run.status === "stopped" ||
    (run.status === "failed" && (!!run.serverLimits?.some(t => !t.passed) || !!run.thresholds?.some(t => !t.passed && (!t.reason || t.reason === "no matching samples" || t.reason === "no successful samples"))));
}

export async function savedThresholdRuns(api: Backend, project: string, test: string): Promise<RecentRun[]> {
  const records = (await api.history(project)).filter(canEvaluate);
  const chosen = [...records.filter(r => r.test === test).slice(0, 3), ...records.filter(r => r.test !== test).slice(0, 3)];
  const runs: RecentRun[] = [];
  let lastError;
  for (const record of chosen) {
    try {
      const observations = storedObservations(record, await api.runDetail(project, record.id));
      if (observations.length) runs.push({ id: record.id, at: record.startedMs, name: record.name || record.test, stopped: record.status === "stopped", observations });
    } catch (error) { lastError = error; }
  }
  if (!runs.length && lastError) throw lastError;
  return runs;
}

export function suggestionSamples(rows: Observation[], scope: Rule["scope"]): Observation[] {
  const matching = rows.filter(row => row.scope === scope && !row.transaction && !row.tags);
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

type Verdict = NonNullable<Summary["thresholds"]>[number];

function verdict(rule: Rule, observed: number | null): Verdict {
  if (observed == null) return {...rule, observed, passed:false, reason:"no matching samples"};
  const {limit} = rule;
  const passed = {"<=": observed <= limit, "<": observed < limit, ">=": observed >= limit,
    ">": observed > limit, "==": observed === limit, "!=": observed !== limit}[rule.condition ?? "<="];
  return {...rule, observed, passed, reason:undefined};
}

export function savedVerdict(rule: Verdict) {
  return rule.reason === "run stopped early" ? verdict(rule, rule.observed) : rule;
}

/** All Individual verdicts are stored once per matched name. Restore the original rule once. */
export function savedRules(results: Verdict[]): SourceRule[] {
  const individual = new Set<string>();
  const rules: SourceRule[] = [];
  for (const result of results) {
    const each = result.aggregation === "individual";
    const source = writeRule(each ? {...result, name:undefined} : result);
    if (each) {
      const key = JSON.stringify(source);
      if (individual.has(key)) continue;
      individual.add(key);
    }
    rules.push(source);
  }
  return rules;
}

// Match bt-engine's overrides. A named upper bound replaces only an individual upper bound.
function bound(rule: Rule) {
  switch (rule.condition ?? "<=") {
    case "<": case "<=": return "upper";
    case ">": case ">=": return "lower";
    default: return "exact";
  }
}

export const unavailableMetric = "metric unavailable in this run";

/** Evaluate the saved measurements without pooling percentiles or substituting zeros. */
export function evaluateThresholds(sources: SourceRule[], observations: Observation[]): Verdict[] {
  const rules = sources.map(comparisonOf);
  const measured = new Map(observations.filter(row => row.count > 0 || row.tags || row.scope === "test").map(row => [target(row), row]));
  const overrides = new Set(rules.filter(rule => rule.name && !rule.transaction && !Object.keys(rule.tags ?? {}).length)
    .map(rule => JSON.stringify([rule.scope, rule.name, rule.metric, bound(rule)])));
  const results: Verdict[] = [];
  function evaluate(rule: Rule, row?: Observation) {
    const value = row?.values[rule.metric];
    if (row?.scope === "test" && !row.count) {
      results.push(verdict(rule, null));
    } else if (!row && rule.scope === "test") {
      results.push({...rule, observed:null, passed:false, reason:unavailableMetric});
    } else if (row && value == null && /^p\d+Ms$/.test(rule.metric) && row.values.failedCount === row.count) {
      results.push({...rule, observed:null, passed:false, reason:"no successful samples"});
    } else if ((row || Object.keys(rule.tags ?? {}).length) && (value == null || !Number.isFinite(value))) {
      results.push({...rule, observed:null, passed:false, reason:unavailableMetric});
    } else results.push(verdict(rule, value ?? null));
    const result = results[results.length - 1];
    if (rule.scope === "test" || result.reason === unavailableMetric) return;
    const successes = /^p\d+Ms$/.test(rule.metric) || rule.metric === "peakRpm";
    if (!row?.tags && successes && row && row.values.failedCount == null) return;
    const count = row?.tags ? row.samples?.[rule.metric] : (row?.count ?? 0) - (successes ? row?.values.failedCount ?? 0 : 0);
    if (count == null || !Number.isSafeInteger(count) || count < 0) return;
    result.sampleCount = count;
    const minimum = rule.metric === "p90Ms" ? 10 : rule.metric === "p95Ms" ? 20 : rule.metric === "p99Ms" ? 100 : 0;
    if (count > 0 && count < minimum) result.limitedBelow = minimum;
  }
  for (const rule of rules) {
    if (rule.aggregation !== "individual") {
      evaluate(rule, measured.get(target(rule)));
      continue;
    }
    let matched = false;
    for (const row of measured.values()) {
      if (row.scope !== rule.scope || row.name == null || row.transaction || row.tags) continue;
      matched = true;
      if (!overrides.has(JSON.stringify([row.scope, row.name, rule.metric, bound(rule)]))) {
        evaluate({...rule, name:row.name}, row);
      }
    }
    if (!matched) evaluate(rule);
  }
  return results;
}

/** The thresholds and server limits of a run that did not hold. */
export function failedRules(run: Pick<Summary, "thresholds" | "serverLimits">): number {
  return [...run.thresholds ?? [], ...run.serverLimits ?? []].filter(rule => !rule.passed).length;
}

/** `bt run` exits 1 when a threshold or server limit fails. Tell that apart from an engine or result failure:
 * the run was saved, nothing else went wrong, and at least one verdict failed. */
export function failedOnlyThresholds(summary: Summary | null, exitCode: number | null | undefined, saved: boolean): boolean {
  return exitCode === 1 && saved && !!summary && !summary.scriptErrors && !summary.written?.error && !summary.csv?.error
    && failedRules(summary) > 0;
}
