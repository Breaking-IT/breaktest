<script lang="ts">
  // A chart of one value per report of a load run that moves smoothly while the run goes on
  // (see live-chart.ts). It draws in animation frames, straight into the SVG, and only while
  // the run goes on, the window is visible, the chart is on screen and the line still moves.
  import { onMount } from "svelte";
  import { easeTop, lineUntil, moving, polyline, shownTime, xDomain, yTarget, type Point } from "./live-chart";

  let { points, running, kind }: { points: Point[]; running: boolean; kind: "rate" | "time" } = $props();

  const WIDTH = 400, HEIGHT = 70;
  let line: SVGPolylineElement;
  let svg: SVGSVGElement;
  // When the newest report arrived, and the y axis top as drawn last.
  let arrived = 0, lastT = -1, top = 0, drawnAt = 0;
  let frame = 0, visible = true;

  /** Draws the chart as at `now`; whether it is still moving (the next frame draws more). */
  function draw(now: number): boolean {
    const time = running ? shownTime(points, arrived, now) : (points.at(-1)?.t ?? 0);
    const shown = lineUntil(points, time);
    const domain = xDomain(time, running);
    const target = yTarget(shown, domain[0]) * 1.1;
    top = running ? easeTop(top, target, now - drawnAt) : target;
    drawnAt = now;
    line?.setAttribute("points", polyline(shown, domain, top, WIDTH, HEIGHT));
    return moving(points, time, top, target);
  }
  // Frames only while something moves: when the line has reached the newest report (the
  // reports stall) the chart idles until the next one arrives.
  function loop(now: number) {
    frame = 0;
    if (draw(now) && running && visible && !document.hidden) frame = requestAnimationFrame(loop);
  }
  function start() { if (!frame) frame = requestAnimationFrame(loop); }
  function stop() { if (frame) cancelAnimationFrame(frame); frame = 0; }

  // A new report: the line grows toward it from now on.
  $effect(() => {
    const t = points.at(-1)?.t ?? -1;
    if (t !== lastT) { lastT = t; arrived = performance.now(); }
    if (running) start(); else { stop(); draw(performance.now()); }
  });

  onMount(() => {
    const onVisibility = () => { if (document.hidden) stop(); else if (running) start(); };
    document.addEventListener("visibilitychange", onVisibility);
    const observer = new IntersectionObserver(([entry]) => { visible = entry.isIntersecting; if (visible && running) start(); });
    observer.observe(svg);
    return () => { stop(); observer.disconnect(); document.removeEventListener("visibilitychange", onVisibility); };
  });
</script>

<svg bind:this={svg} viewBox="0 0 {WIDTH} {HEIGHT}" preserveAspectRatio="none" aria-hidden="true"><polyline bind:this={line} class={kind} /></svg>

<style>
  svg { width: 100%; height: 70px; display: block; }
  polyline { fill: none; stroke-width: 1.6; vector-effect: non-scaling-stroke; stroke-linejoin: round; }
  .rate { stroke: var(--accent); }
  .time { stroke: var(--warn); }
</style>
