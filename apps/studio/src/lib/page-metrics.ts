// Page metrics of browser flows: the custom samples bt records for each page load (FCP, LCP,
// CLS, DOMContentLoaded, Load) and for a transaction's interactions (INP), named after the
// transaction they belong to, or outside any after the page's path: `Log in › LCP`,
// `/checkout › CLS`. Their times are milliseconds; CLS is a unitless score, which the results
// hold times 1000 (0.075 as 75 ms) so that it keeps their millisecond resolution. Everything
// that shows a custom sample's values goes through `isScore` to show CLS as the score it is.

/** Custom samples whose `…Ms` values hold a score times 1000. */
export const SCORE_SAMPLES: readonly string[] = ["CLS"];

/** Between a page metric's context and the metric in its sample's name (bt-sink's). */
export const PAGE_METRIC_SEPARATOR = " › ";
const METRIC_NAMES = ["FCP", "LCP", "CLS", "INP", "DOMContentLoaded", "Load"];

/** The context (transaction, or page path) and metric of a page metric's custom sample name;
 * null for any other name, the flow's own custom samples included. */
export function pageMetricOf(name: string): { context: string; metric: string } | null {
  const at = name.lastIndexOf(PAGE_METRIC_SEPARATOR);
  if (at < 0) return null;
  const metric = name.slice(at + PAGE_METRIC_SEPARATOR.length);
  return METRIC_NAMES.includes(metric) ? { context: name.slice(0, at), metric } : null;
}

/** Whether a row or sample of `kind` named `name` holds a score times 1000: a page metric's
 * CLS, or a bare `CLS` of a run recorded before page metrics were named after their context. */
export function isScore(kind: string | undefined, name: string): boolean {
  return kind === "custom" && SCORE_SAMPLES.includes(pageMetricOf(name)?.metric ?? name);
}

/** A score times 1000 (as the results hold it) as the score: `0.075`. */
export function scoreText(storedMs: number): string {
  return Number.isFinite(storedMs) ? (storedMs / 1000).toFixed(3) : "—";
}

/** A page metric of a validation: its value in its own unit, on the transaction it belongs to.
 * `startMs` is the navigation's start for a page-load time (else when it was recorded), on the
 * clock of the samples'. */
export type PageMetric = {
  transactionId: string | null;
  name: string;
  value: number;
  unit: "ms" | "score";
  startMs: number;
  url?: string | null;
  element?: string | null;
};

type Known = { label: string; short: string; explain: string };
/** What the validation says of each. FCP, LCP, DOMContentLoaded and Load are lines on the
 * waterfall (`result-timing.ts`'s MARKS); CLS and INP are values. */
export const PAGE_METRICS: Record<string, Known> = {
  FCP: { label: "First contentful paint", short: "FCP", explain: "When the page first painted text or an image." },
  LCP: { label: "Largest contentful paint", short: "LCP", explain: "When the largest text block or image in view was painted." },
  DOMContentLoaded: { label: "DOMContentLoaded", short: "DCL", explain: "When the HTML was parsed and its deferred scripts had run." },
  Load: { label: "Load", short: "Load", explain: "When the page and its subresources (images, styles, scripts) had loaded." },
  CLS: { label: "Cumulative layout shift", short: "CLS", explain: "How much visible content moved unexpectedly (the worst burst of shifts); a score, 0.1 or less is good." },
  INP: { label: "Interaction to next paint", short: "INP", explain: "How long the slowest interaction in this transaction took until the next paint." },
};
/** The order the inspector and the heading list them in. */
export const PAGE_METRIC_ORDER = ["FCP", "LCP", "DOMContentLoaded", "Load", "CLS", "INP"];

/** A page metric's value as shown: `412 ms`, `0.075`. */
export function pageMetricText(metric: Pick<PageMetric, "value" | "unit">): string {
  if (metric.unit === "score") return metric.value.toFixed(3);
  return metric.value >= 1000 ? `${(metric.value / 1000).toFixed(2)} s` : `${Math.round(metric.value)} ms`;
}

/** The metrics of one transaction in the order shown, the last of each name. */
export function transactionMetrics(metrics: readonly PageMetric[], transactionId: string | undefined): PageMetric[] {
  if (!transactionId) return [];
  const byName = new Map<string, PageMetric>();
  for (const metric of metrics) if (metric.transactionId === transactionId) byName.set(metric.name, metric);
  const known = PAGE_METRIC_ORDER.filter(name => byName.has(name)).map(name => byName.get(name)!);
  return [...known, ...[...byName.values()].filter(m => !PAGE_METRIC_ORDER.includes(m.name))];
}

/** A transaction's metrics in one line, for its heading's tooltip: `FCP 120 ms · LCP 480 ms · CLS 0.012`. */
export function metricsLine(metrics: readonly PageMetric[]): string {
  return metrics.map(m => `${PAGE_METRICS[m.name]?.short ?? m.name} ${pageMetricText(m)}`).join(" · ");
}
