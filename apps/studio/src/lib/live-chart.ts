// The live charts of a load run, drawn frame by frame: the engine reports once a second, and
// the chart shows time running smoothly in between. What is drawn runs one report behind real
// time, so the newest stretch of line grows from the previous report to the newest one over
// the second until the next report comes; the chart scrolls along with it.

export type Point = { t: number; v: number };

/** Seconds of run shown at a time while the run goes on; a finished run shows all of it. */
export const WINDOW_SECONDS = 120;

/** The run time drawn at `now` (ms, as `performance.now()`): from the report before the last
 * one at the moment the last one arrived (`arrived`), to the last one a report interval later. */
export function shownTime(points: Point[], arrived: number, now: number): number {
  const last = points.at(-1);
  if (!last) return 0;
  const before = points.at(-2)?.t ?? Math.max(0, last.t - 1);
  const interval = Math.max(0.001, last.t - before);
  const progress = Math.min(1, Math.max(0, (now - arrived) / (interval * 1000)));
  return before + (last.t - before) * progress;
}

const ease = (p: number) => 1 - (1 - p) ** 3;

/** The line up to run time `time`: the reports before it, and a point at `time` itself
 * between the two reports around it (its value eased in from the earlier one). */
export function lineUntil(points: Point[], time: number): Point[] {
  const out: Point[] = [];
  for (let i = 0; i < points.length; i++) {
    const point = points[i];
    if (point.t <= time) { out.push(point); continue; }
    const previous = points[i - 1] ?? { t: Math.max(0, point.t - 1), v: point.v };
    if (time > previous.t) {
      const progress = (time - previous.t) / (point.t - previous.t);
      out.push({ t: time, v: previous.v + (point.v - previous.v) * ease(progress) });
    }
    break;
  }
  return out;
}

/** The span of run time on the x axis: a window ending at `time` while running (starting at 0
 * until the run is longer than the window), the whole run once it ended. */
export function xDomain(time: number, running: boolean): [number, number] {
  if (!running) return [0, Math.max(time, 1)];
  return time <= WINDOW_SECONDS ? [0, WINDOW_SECONDS] : [time - WINDOW_SECONDS, time];
}

/** The highest value in view, for the y axis (at least 1). */
export function yTarget(line: Point[], from: number): number {
  let max = 1;
  for (let i = 0; i < line.length; i++) {
    // The point just left of the window still draws the line into view.
    if (line[i].t >= from || line[i + 1]?.t >= from) max = Math.max(max, line[i].v);
  }
  return max;
}

/** Moves the y axis top toward `target` over about a quarter second, frame by frame. */
export function easeTop(current: number, target: number, elapsedMs: number): number {
  if (!(current > 0)) return target;
  return current + (target - current) * (1 - Math.exp(-elapsedMs / 250));
}

/** Whether the next frame would draw anything new: the line has not reached the newest report,
 * or the y axis is still easing toward its top. Otherwise the chart waits for the next report
 * instead of drawing the same line every frame. */
export function moving(points: Point[], time: number, top: number, target: number): boolean {
  const last = points.at(-1);
  if (last && time < last.t) return true;
  return Math.abs(top - target) > Math.max(target, 1) * 0.002;
}

/** The SVG polyline points of `line` in a `width` × `height` box. */
export function polyline(line: Point[], [from, to]: [number, number], top: number, width: number, height: number): string {
  const span = Math.max(to - from, 0.001);
  let out = "";
  for (let i = 0; i < line.length; i++) {
    const point = line[i];
    // Only what is in view, and the one point on each side that the line comes from or goes to.
    if (point.t < from && line[i + 1] && line[i + 1].t < from) continue;
    const x = ((point.t - from) / span) * width;
    const y = height - 2 - (point.v / top) * (height - 6);
    out += `${x.toFixed(1)},${y.toFixed(1)} `;
    if (point.t > to) break;
  }
  return out.trimEnd();
}
