import type { Tick } from "./backend.ts";
import { compactLiveTicks } from "./live-chart.ts";

// One clock for the run, one ordered stream per generator. A slow peer can
// contribute to an earlier reporting interval after another peer has advanced.
export class GeneratorTimeline {
  private latest = new Map<
    string,
    Pick<Tick, "seconds" | "users" | "requests" | "errors" | "droppedArrivals">
  >();
  private intervals: Tick[] = [];
  private slot(seconds: number) {
    // Keep barrier/first-request samples separate from the first timer
    // report so the line has a stable origin to animate from.
    return Math.max(0, Math.round(seconds));
  }

  add(id: string, capacity: number, sample: Tick) {
    const prior = this.latest.get(id);
    if (
      !Number.isFinite(sample.seconds) ||
      (prior && sample.seconds <= prior.seconds)
    )
      return;
    const { seconds, users, requests, errors, droppedArrivals } = sample;
    this.latest.set(id, { seconds, users, requests, errors, droppedArrivals });
    const slot = this.slot(seconds);
    let at = this.intervals.length;
    while (at && this.slot(this.intervals[at - 1].seconds) > slot) at--;
    const sameSlot = at > 0 && this.slot(this.intervals[at - 1].seconds) === slot;
    if (sameSlot) at--;
    const old = sameSlot ? this.intervals[at] : undefined;
    const resources = { ...old?.resources };
    for (const [name, value] of Object.entries(sample.resources ?? {})) {
      if (Number.isFinite(value)) resources[id + ":" + name] = value;
    }
    resources[id + ":cpu_capacity"] = capacity;
    const errorTypes = { ...old?.errorTypes };
    for (const [name, count] of Object.entries(sample.errorTypes ?? {}))
      errorTypes[name] = (errorTypes[name] ?? 0) + count;
    const merged: Tick = {
      type: "tick",
      generatorInterval: slot,
      seconds: Math.max(old?.seconds ?? 0, seconds),
      users: 0,
      requests: 0,
      errors: 0,
      droppedArrivals: 0,
      metricsPrecision: sample.metricsPrecision ?? old?.metricsPrecision,
      browserResources: sample.browserResources ?? old?.browserResources,
      sentBytes: (old?.sentBytes ?? 0) + (sample.sentBytes ?? 0),
      receivedBytes: (old?.receivedBytes ?? 0) + (sample.receivedBytes ?? 0),
      resources,
      errorTypes,
      // Per-worker cumulative percentiles cannot be combined. The sealed
      // dashboard computes global percentiles from the controller's data.
      rows: [
        ...(old?.rows ?? []),
        ...sample.rows.map(({ p50Ms, p95Ms, p99Ms, points, ...row }) => row),
      ],
    };
    this.intervals.splice(at, old ? 1 : 0, merged);
    // Counters are cumulative per worker. Carry only the delta into any
    // later slots when a lagging worker catches up.
    const before = this.intervals[at - 1];
    for (let i = at; i < this.intervals.length; i++) {
      const updated = { ...this.intervals[i] };
      const base = i === at ? (old ?? before) : updated;
      for (const field of [
        "users",
        "requests",
        "errors",
        "droppedArrivals",
      ] as const) {
        updated[field] =
          (base?.[field] ?? 0) + (sample[field] ?? 0) - (prior?.[field] ?? 0);
      }
      this.intervals[i] = updated;
    }
    this.intervals = compactLiveTicks(this.intervals);
  }
  snapshot() {
    return this.intervals.slice();
  }
}
