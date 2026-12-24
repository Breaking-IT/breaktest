import type { EngineEvent, RunError, RunRecord, Tick } from "./backend.ts";
import type { Generator } from "./generators.svelte";
import { compactLiveTicks, standaloneMetricClock } from "./live-chart.ts";

/** A load run from its start: the one Studio's own engine or controller is on, for an interface
 * that lost its state, or one another process started (`bt-live`'s journal). */
export type AttachedRun<E = EngineEvent> = {
  path: string; test: string; name: string; description: string;
  /** The last event in here. */
  seq: number;
  /** What changed the run's state and its log, each with when it happened. */
  entries: { at: number; event?: E; line?: string }[];
  /** Engine time of the first measurement. */
  origin: number | null;
  /** By generator; an own engine's under "". */
  ticks: Record<string, (Tick & { at: number })[]>;
  items: Record<string, Generator>;
  errors: RunError[];
};

/** Holds a run's events back until the interface has looked for a run under way, then passes on
 * those that are not part of what it found. */
export class RunFeed {
  private held: { apply: () => void; seq?: number }[] | null = [];
  receive(apply: () => void, seq?: number) {
    if (this.held) this.held.push({ apply, seq });
    else apply();
  }
  /** Holds back again, before another run is looked for. */
  hold() { this.held ??= []; }
  /** `through`: the last event restored; without a run, numbered events are of one that ended. */
  release(through = Infinity) {
    const held = this.held ?? [];
    this.held = null;
    for (const { apply, seq } of held) if (seq === undefined || seq > through) apply();
  }
}

/** The time of an event on the page's monotonic clock (before 0 when the page is younger). */
export const monotonic = (at: number) => performance.now() - (Date.now() - at);

/** The charts of an own engine's run as they would be had the interface followed it. */
export function restoreCharts({ ticks, origin }: Pick<AttachedRun, "ticks" | "origin">) {
  let clock: ReturnType<typeof standaloneMetricClock> | null = null;
  const start = origin ?? 0;
  const restored = (ticks[""] ?? []).map(({ at, ...tick }) => {
    clock = standaloneMetricClock(clock ?? { engineSeconds: start, zeroAt: Infinity }, tick.seconds, monotonic(at));
    return { ...tick, seconds: Math.max(0, tick.seconds - start) };
  });
  return { ticks: compactLiveTicks(restored), clock: clock as ReturnType<typeof standaloneMetricClock> | null };
}

/** The ticks of every generator in the order they were measured. */
export function generatorTicks({ ticks }: Pick<AttachedRun, "ticks">) {
  return Object.entries(ticks)
    .flatMap(([id, list]) => list.map((tick) => ({ id, tick })))
    .sort((a, b) => a.tick.seconds - b.tick.seconds);
}

/** Where a listed run is: followed on this Studio's Run tab (`live`), written by another process
 * (`elsewhere`), or ended (`saved`). A run whose process died is listed as interrupted. */
export function runPlace(run: Pick<RunRecord, "id" | "status">, liveRunId: string | null): "live" | "elsewhere" | "saved" {
  if (run.status !== "unfinalized") return "saved";
  return run.id === liveRunId ? "live" : "elsewhere";
}
