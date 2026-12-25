/** Limits on the metrics of monitored servers: what the threshold grid suggests from a run. */
import {
  enabled,
  limitCondition,
  limitConditions,
  limitMetrics,
  machines,
  type Config,
  type Limit,
  type Statistic,
} from "./monitoring-setup.ts";

/** A server metric of a saved run, as `bt results show` lists it. */
export type ServerMetric = {
  machine: string;
  metric: string;
  device?: string;
  unit: string;
} & Partial<Record<Statistic, number>>;
/** A machine that limits can name, with the metrics its source has. */
export type LimitMachine = { id: string; metrics: string[] };
/** What the grid suggests upper limits for. */
export const upperStatistics: Statistic[] = ["avg", "p50", "p75", "p90", "p95", "p99", "max"];
export type LimitRow = {
  machine: string;
  metric: string;
  device?: string;
  label: string;
  unit: string;
  /** What the run measured. */
  values: Partial<Record<Statistic, number>>;
};
/** Where the components find the open project. */
export const monitoredProject = Symbol("monitored project");
export type MonitoredProject = () => string;
/** Sent when one component saved monitoring.json, so that others read it again. */
export const settingsSaved = "bt-monitoring-saved";

export function testMachines(c: Config, test: string): LimitMachine[] {
  return machines(c)
    .filter((m) => enabled(c, test, m))
    .map(({ target }) => ({
      id: target.id,
      metrics: Object.keys(limitMetrics).filter((name) =>
        limitMetrics[name].sources.includes(target.source),
      ),
    }));
}
export function measuredMachines(series: ServerMetric[]): LimitMachine[] {
  return [...new Set(series.map((s) => s.machine))].map((id) => ({
    id,
    metrics: Object.keys(limitMetrics).filter((name) =>
      series.some((s) => s.machine === id && s.metric === name),
    ),
  }));
}

/** One row per metric, and per device when there are several. A row without a device is a
 * limit on each of them, so it shows the highest. */
export function limitRows(list: LimitMachine[], series: ServerMetric[]): LimitRow[] {
  return list.flatMap(({ id, metrics }) =>
    metrics.flatMap((metric) => {
      const { label, unit, device } = limitMetrics[metric];
      const found = series.filter((s) => s.machine === id && s.metric === metric);
      const row = { machine: id, metric, unit };
      const values: LimitRow["values"] = {};
      for (const key of upperStatistics) {
        const list = found.map((s) => s[key]).filter((v) => v !== undefined);
        if (list.length) values[key] = Math.max(...list);
      }
      if (!device) return [{ ...row, label, values }];
      // Processes are chosen by name. Without one there is nothing to limit.
      if (!found.length && device === "process") return [];
      const each = found.map((s) => ({
        ...row,
        device: s.device,
        label: `${label} › ${s.device}`,
        values: s,
      }));
      // Different processes have little in common.
      if (found.length === 1 || device === "process") return each;
      const all = `${label} › every ${device}`;
      return [{ ...row, label: all, values }, ...each];
    }),
  );
}

/** Rounded up to what reads well. A share of a whole cannot exceed 100%, so above half of it the
 * headroom is part of what is left. A limit of 100% would never fail: then there is none. */
export function suggestedServerLimit(metric: string, observed: number, headroom: number) {
  if (!(observed > 0)) return undefined;
  const share = limitMetrics[metric]?.unit === "%" && metric !== "processCpu";
  const room = share ? Math.min(observed, 100 - observed) : observed;
  const raised = observed + (room * headroom) / 100;
  const digits = raised >= 10 ? 0 : raised >= 1 ? 1 : 2;
  // Without the correction, 1.1 × 10 rounds up to 12.
  const limit = Math.ceil(raised * 10 ** digits - 1e-9) / 10 ** digits;
  return share && limit >= 100 ? undefined : limit;
}

const isUpper = (l: Limit) => ["lt", "lte"].includes(limitCondition(l));
function sameTarget(l: Limit, row: Pick<LimitRow, "machine" | "metric" | "device">, statistic: Statistic) {
  return (
    l.machine === row.machine &&
    l.metric === row.metric &&
    (l.device ?? "") === (row.device ?? "") &&
    (l.statistic ?? "avg") === statistic
  );
}
/** The limits a row already has, in words. */
export function currentLimits(limits: Limit[], row: LimitRow) {
  return limits
    .flatMap((l) => {
      const statistic = l.statistic ?? "avg";
      if (!sameTarget(l, row, statistic)) return [];
      const condition = limitCondition(l);
      return [`${statistic} ${limitConditions[condition]} ${l[condition]}`];
    })
    .join(", ");
}
/** Sets an upper limit, in place of the one the same target has. */
export function putLimit(limits: Limit[], row: LimitRow, statistic: Statistic, value: number): Limit[] {
  const limit: Limit = {
    machine: row.machine,
    metric: row.metric,
    ...(row.device ? { device: row.device } : {}),
    statistic,
    lte: value,
  };
  const index = limits.findIndex((l) => sameTarget(l, row, statistic) && isUpper(l));
  return index < 0 ? [...limits, limit] : limits.map((l, i) => (i === index ? limit : l));
}
