// What the chat's agent is told Studio shows: which tab, and on Run and Results what is on it.
// `ChatView` is the short form, part of the bridge's snapshot, which each turn's context names;
// the `view` action (the agent's studio_view) answers with the whole of it: the numbers of the
// dashboard as the user sees them (the table of the zoomed range, the errors listed), cut to
// what an agent's answer holds. A saved run is read further from disk by the agent's own tools
// (result_show and the like), by the run's id and the range given here.
import { failedRules } from "./thresholds.ts";
import type { RunError, RunRecord, Summary, Tick } from "./backend.ts";
import { isRequestTiming, selectTicks } from "./live-chart.ts";
import { errorSeries, reasonLine } from "./run-errors.ts";

export type Section = "design" | "run" | "results";
export const SECTIONS: readonly Section[] = ["design", "run", "results"];
export type TimeRange = [number, number];
export type RunBrief = { id: string; name: string; test: string; status: string };
/** The Results tab: the list (`choosing`: picking the runs to compare), one run or a comparison;
 * `range` is what the run's charts are zoomed to, in seconds from the run's start. */
export type ResultsBrief = { shown: "list" | "choosing" | "run" | "comparison"; run?: RunBrief; compare?: [RunBrief, RunBrief]; range?: TimeRange };
/** The Run tab: the form that starts a run, or the dashboard of the run going or just ended
 * (`id` once the engine has saved it under one). */
export type RunBriefState = { state: "setup" | "running" | "paused" | "stopping" | "finished"; name?: string; test?: string; id?: string; range?: TimeRange };
export type ChatView = { section: Section; run?: RunBriefState; results?: ResultsBrief };

export const briefOf = (run: RunRecord): RunBrief => ({ id: run.id, name: run.name, test: run.test, status: run.status });
/** A saved run that can be changed or exported: written to its end and readable. */
export const editableRun = (run: RunRecord) => run.status !== "unfinalized" && run.status !== "unreadable";
/** A saved run that can be one side of a comparison: finished, with its totals. */
export const comparableRun = (run: RunRecord) => editableRun(run) && run.status !== "interrupted" && !!run.totals;

/** A number as an answer carries it: `digits` decimals, null when there is none. */
function num(value: number | null | undefined, digits = 2): number | null {
  if (value == null || !Number.isFinite(value)) return null;
  const scale = 10 ** digits;
  return Math.round(value * scale) / scale;
}
const cut = (text: string, max: number) => (text.length > max ? `${text.slice(0, max)}…` : text);
const range2 = (range: TimeRange, offset = 0): TimeRange => [num(range[0] + offset)!, num(range[1] + offset)!];

/** A saved run as a line of a list: what the Results list shows of it, and its id. */
export function runLine(run: RunRecord): Record<string, unknown> {
  const seconds = run.seconds ?? (run.endedMs == null ? null : (run.endedMs - run.startedMs) / 1000);
  const failed = failedRules(run);
  return {
    id: run.id, name: run.name, test: run.test, status: run.status,
    ...(run.description ? { description: cut(run.description, 200) } : {}),
    started: Number.isFinite(run.startedMs) ? new Date(run.startedMs).toISOString() : null,
    seconds: num(seconds, 1), peakUsers: run.maxVus ?? null,
    requests: run.totals?.requests.count ?? null, errors: run.totals?.requests.errors ?? null,
    avgMs: num(run.totals?.requests.avg), p95Ms: num(run.totals?.requests.p95),
    ...(failed ? { failedThresholds: failed } : {}),
    ...(run.scriptErrors ? { scriptErrors: run.scriptErrors } : {}),
    ...(run.error ? { error: cut(run.error, 300) } : {}),
  };
}

/** The runs of the Results list as it shows them (filtered and sorted), the first `max`. */
export function runLines(runs: RunRecord[], max = 30): Record<string, unknown> {
  return { runs: runs.slice(0, max).map(runLine), ...(runs.length > max ? { runsOmitted: runs.length - max } : {}) };
}

/** A row of the dashboard's statistics table. */
export type ShownRow = { kind: string; name: string; parent: string | null; count: number; errors: number; avgMs: number; minMs?: number | null; p50Ms: number | null; p95Ms: number | null; p99Ms: number | null; maxMs: number };
/** What a run's dashboard shows (Results.svelte's `shown`). Times are seconds on the dashboard's
 * clock; `offset` is how far that clock starts after the saved run's, so `range` and the
 * timeline are given as the saved run counts them. */
export type DashboardShown = {
  range: TimeRange | null;
  offset: number;
  seconds: number;
  /** The users now (a run going or just ended), or a saved run's peak. */
  users: number | null;
  peakUsers: number | null;
  requests: number;
  errors: number;
  /** The table: of the zoomed range when there is one. */
  rows: ShownRow[];
  ticks: Tick[];
  /** The errors listed: the latest of the run, of the zoomed range and the picked types. */
  errorList: RunError[];
  errorTypes: string[] | null;
  summary: Summary | null;
};

/** The statistics of a run that is going, summed from its ticks per transaction and request:
 * what the dashboard's table shows of the whole run, for when the Run tab is not the one shown.
 * The percentiles are the engine's running ones, as of each sample's last tick. */
export function liveRows(ticks: Tick[]): ShownRow[] {
  const totals = new Map<string, ShownRow & { time: number }>();
  for (const tick of ticks) for (const r of tick.rows) {
    if (r.kind === "message") continue;
    const key = JSON.stringify([r.parent ?? null, r.kind, r.name]);
    const entry = totals.get(key) ?? { kind: r.kind, name: r.name, parent: r.parent ?? null, count: 0, errors: 0, avgMs: NaN, p50Ms: NaN, p95Ms: NaN, p99Ms: NaN, maxMs: 0, time: 0 };
    entry.count += r.count; entry.errors += r.errors; entry.time += r.avgMs * r.count;
    entry.maxMs = Math.max(entry.maxMs, r.maxMs);
    entry.p50Ms = r.p50Ms ?? entry.p50Ms; entry.p95Ms = r.p95Ms ?? entry.p95Ms; entry.p99Ms = r.p99Ms ?? entry.p99Ms;
    totals.set(key, entry);
  }
  return [...totals.values()].map(({ time, ...r }) => ({ ...r, avgMs: r.count ? time / r.count : NaN }));
}

const MAX_ROWS = 60, MAX_POINTS = 40, MAX_ERRORS = 20, MAX_THRESHOLDS = 30;

/** The columns of the statistics table, as the agent's result_show names them. */
export const ROW_COLUMNS = ["kind", "name", "parent", "count", "errors", "avgMs", "p50Ms", "p95Ms", "p99Ms", "maxMs"] as const;
const row = (r: ShownRow): unknown[] => [r.kind, r.name, r.parent, r.count, r.errors, num(r.avgMs), num(r.p50Ms), num(r.p95Ms), num(r.p99Ms), num(r.maxMs)];

/** The table's rows within `max`, one array per row in `columns`' order: the transactions, then
 * the requests and other samples (`parent`: their transaction); when they do not fit, the
 * requests with the most errors and samples are kept. */
export function shownRows(rows: ShownRow[], max = MAX_ROWS): { columns: readonly string[]; rows: unknown[][]; rowsOmitted?: number } {
  const transactions = rows.filter((r) => r.kind === "transaction");
  let rest = rows.filter((r) => r.kind !== "transaction");
  if (rows.length > max) rest = [...rest].sort((a, b) => b.errors - a.errors || b.count - a.count);
  const kept = [...transactions, ...rest].slice(0, max);
  return { columns: ROW_COLUMNS, rows: kept.map(row), ...(kept.length < rows.length ? { rowsOmitted: rows.length - kept.length } : {}) };
}

/** The columns of the timeline. */
export const TIMELINE_COLUMNS = ["untilSeconds", "users", "requestsPerSecond", "errorsPerSecond", "avgMs", "maxMs"] as const;

/** The run over time in at most `max` steps, one array per step in `columns`' order: when the
 * step ends (seconds from the run's start) and the users then, and over the step the requests
 * and failed requests per second and the requests' average and slowest time. */
export function timeline(ticks: Tick[], range: TimeRange | null, offset = 0, max = MAX_POINTS): { intervalSeconds: number | null; columns: readonly string[]; points: unknown[][] } {
  const picked = range ? selectTicks(ticks, range) : { start: 0, ticks };
  const size = Math.max(1, Math.ceil(picked.ticks.length / max));
  const points: unknown[][] = [];
  let previous = picked.start, widest = 0;
  for (let at = 0; at < picked.ticks.length; at += size) {
    const chunk = picked.ticks.slice(at, at + size), last = chunk.at(-1)!;
    let count = 0, errors = 0, time = 0, slowest = 0;
    for (const tick of chunk) for (const r of tick.rows) if (isRequestTiming(r)) {
      count += r.count; errors += r.errors; time += r.avgMs * r.count; slowest = Math.max(slowest, r.maxMs);
    }
    const span = Math.max(last.seconds - previous, 0);
    widest = Math.max(widest, span);
    points.push([num(last.seconds + offset, 1), last.users, span ? num(count / span) : null, span ? num(errors / span) : null, count ? num(time / count) : null, count ? num(slowest) : null]);
    previous = last.seconds;
  }
  return { intervalSeconds: points.length ? num(widest, 1) : null, columns: TIMELINE_COLUMNS, points };
}

/** The errors listed, alike ones together: the sample, its error type, status and reason, how
 * many of the listed errors are alike and when the last one ended. */
export function errorGroups(errors: RunError[], max = MAX_ERRORS): { groups: Record<string, unknown>[]; groupsOmitted?: number } {
  const groups = new Map<string, { name: string; kind: string; type: string; status: number; reason: string; url: string | null; count: number; last: number }>();
  for (const error of errors) {
    const reason = cut(reasonLine(error), 200), type = errorSeries(error);
    const key = JSON.stringify([error.kind, error.name, type, error.status, reason]);
    const group = groups.get(key) ?? { name: error.name, kind: error.kind, type, status: error.status, reason, url: error.url, count: 0, last: 0 };
    group.count++;
    group.last = Math.max(group.last, error.endMs ?? 0);
    groups.set(key, group);
  }
  const ordered = [...groups.values()].sort((a, b) => b.count - a.count || b.last - a.last);
  return {
    groups: ordered.slice(0, max).map((g) => ({
      name: g.name, ...(g.kind === "transaction" ? { kind: g.kind } : {}), type: g.type, ...(g.status ? { status: g.status } : {}),
      ...(g.reason ? { error: g.reason } : {}), ...(g.url ? { url: cut(g.url, 200) } : {}), count: g.count,
      ...(g.last ? { lastAt: new Date(g.last).toISOString() } : {}),
    })),
    ...(ordered.length > max ? { groupsOmitted: ordered.length - max } : {}),
  };
}

/** A run's dashboard as the `view` action answers it. */
export function dashboardDigest(shown: DashboardShown): Record<string, unknown> {
  const { summary } = shown;
  const listed = errorGroups(shown.errorList);
  const thresholds = [...(summary?.thresholds ?? []), ...(summary?.serverLimits ?? [])].sort((a, b) => Number(a.passed) - Number(b.passed));
  const series = timeline(shown.ticks, shown.range, shown.offset);
  return {
    seconds: num(shown.seconds, 1), ...(shown.users == null ? {} : { users: shown.users }), ...(shown.peakUsers == null ? {} : { peakUsers: shown.peakUsers }),
    requests: shown.requests, errors: shown.errors,
    errorPercent: shown.requests ? num((100 * shown.errors) / shown.requests) : null,
    ...(summary?.failure ? { failure: cut(summary.failure, 400) } : {}),
    ...(summary?.scriptErrors ? { scriptErrors: summary.scriptErrors } : {}),
    ...(summary?.droppedArrivals ? { droppedArrivals: summary.droppedArrivals } : {}),
    ...(shown.range ? { range: range2(shown.range, shown.offset) } : {}),
    statistics: { of: shown.range ? "the zoomed range" : "the whole run", ...shownRows(shown.rows) },
    timeline: { of: shown.range ? "the zoomed range" : "the whole run", ...series },
    latestErrors: {
      listed: shown.errorList.length, ...(shown.errorTypes ? { types: shown.errorTypes } : {}),
      ...listed,
    },
    ...(thresholds.length ? { thresholds: thresholds.slice(0, MAX_THRESHOLDS), ...(thresholds.length > MAX_THRESHOLDS ? { thresholdsOmitted: thresholds.length - MAX_THRESHOLDS } : {}) } : {}),
  };
}

const RUN_GOING = "The run is still going: these are its numbers now; studio_view {wait} answers when it ends or after that many seconds, studio_stop stops it. Once it has ended it is a saved run (results_list, result_show).";

/** How the agent reads on from what the view shows. */
export function viewHint(view: ChatView): string {
  const going = !!view.run && (view.run.state === "running" || view.run.state === "paused" || view.run.state === "stopping");
  if (view.section === "run") {
    if (!view.run || view.run.state === "setup") return "No run is shown: the Run tab has the form that starts one. studio_run {test} starts a load test when the user's request calls for one.";
    if (going) return RUN_GOING;
    return view.run.id ? `The run has ended and is saved as ${view.run.id}: result_show, result_chart, result_errors and result_log read it in full.` : "The run has ended.";
  }
  // Under another tab a load run under way is told too (`run`), and the last one that ended.
  const also = going ? ` A load run is going as well (\`run\`): ${RUN_GOING}`
    : view.run?.state === "finished" ? ` The last load run (\`run\`) has ended${view.run.id ? ` and is saved as ${view.run.id} (result_show)` : ""}.` : "";
  if (view.section === "results") {
    const shown = view.results;
    if (shown?.shown === "run" && shown.run) return `result_show {id: "${shown.run.id}"${shown.range ? `, from: ${shown.range[0]}, to: ${shown.range[1]}` : ""}} gives every row; result_chart, result_errors, result_log and result_notes read the rest of this saved run.${also}`;
    if (shown?.shown === "comparison") return `Read each side with result_show and result_chart; the first run is Test A, the baseline.${also}`;
    return `result_show {id} reads a run; studio_open {run} or {compare: [a, b]} shows one or a comparison to the user.${also}`;
  }
  return `The Design tab: the project's files, the element selected and the last validation (run_status).${also}`;
}

/** Waits until `ready` holds, looking every 25 ms for at most `ms`; whether it came to hold. */
export async function until(ready: () => boolean, ms = 2000): Promise<boolean> {
  const end = Date.now() + ms;
  while (!ready()) {
    if (Date.now() >= end) return false;
    await new Promise((done) => setTimeout(done, 25));
  }
  return true;
}

/** Pin the draft to the saved run even if the user switches views before sending. */
export function analysisPrompt(id: string) {
  return [
    `Analyze the entire saved load run with ID ${JSON.stringify(id)}, regardless of the current view or zoom.`,
    "Read its existing test summary with result_summary. Use result_show, result_chart and result_errors to check throughput, p95 and p99 latency, failures and threshold breaches. Identify bottlenecks supported by the data and suggest concrete next steps.",
    "Use result_summary_append on that same run to add a concise Markdown section headed ## AI Analysis. Include key measurements with units, distinguish observations from possible causes, and preserve existing notes without repeating them.",
  ].join("\n\n");
}
