<script lang="ts">
  // The load of a test over time: one stacked band per flow entry, users for the closed model
  // and new users per second for the open one, cut at the test's duration.
  import { formatDuration, stack, type Series } from './load-model';
  let { series, duration, unit, colors }: { series: Series[]; duration: number; unit: string; colors: string[] } = $props();
  const W = 640, H = 170, left = 44, right = 12, top = 10, bottom = 24;
  const bands = $derived(stack(series));
  const end = $derived(duration || Math.max(60, ...series.flatMap(s => [...s.points, ...s.tail].map(([t]) => t))));
  const peak = $derived(Math.max(0, ...bands.flatMap(b => b.top.map(([, v]) => v)), ...series.flatMap(s => s.tail.map(([, v]) => v))));
  // A round top for the axis: 1, 2 or 5 times a power of ten.
  const ceiling = $derived.by(() => {
    if (peak <= 0) return 1;
    const power = 10 ** Math.floor(Math.log10(peak));
    return [1, 2, 2.5, 5, 10].map(f => f * power).find(v => v >= peak) ?? peak;
  });
  const x = (t: number) => left + (t / end) * (W - left - right);
  const y = (v: number) => H - bottom - (v / ceiling) * (H - top - bottom);
  const timeTicks = $derived.by(() => {
    const steps = [1, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 14400, 43200, 86400];
    const step = steps.find(s => end / s <= 6) ?? end / 6;
    return Array.from({ length: Math.floor(end / step) + 1 }, (_, i) => i * step);
  });
  const valueTicks = $derived([0, ceiling / 2, ceiling]);
  const number = (v: number) => Number.isInteger(v) ? String(v) : v < 1 ? v.toFixed(2).replace(/0$/, '') : v.toFixed(1);
  function area(band: { top: [number, number][]; bottom: [number, number][] }) {
    const upper = band.top.map(([t, v]) => `${x(t).toFixed(1)},${y(v).toFixed(1)}`);
    const lower = [...band.bottom].reverse().map(([t, v]) => `${x(t).toFixed(1)},${y(v).toFixed(1)}`);
    return `M${upper.join('L')}L${lower.join('L')}Z`;
  }
  const line = (points: [number, number][]) => 'M' + points.map(([t, v]) => `${x(t).toFixed(1)},${y(v).toFixed(1)}`).join('L');
</script>

<figure class="load-chart">
  <figcaption><strong>{unit}</strong>{#if duration}<span class="dim">over {formatDuration(duration)}</span>{:else}<span class="dim">set the test duration to see where it stops</span>{/if}</figcaption>
  <svg viewBox="0 0 {W} {H}" role="img" aria-label="{unit} over time, stacked per flow entry">
    {#each valueTicks as v}<line class="grid" x1={left} x2={W - right} y1={y(v)} y2={y(v)} /><text class="tick" x={left - 6} y={y(v) + 3} text-anchor="end">{number(v)}</text>{/each}
    {#each timeTicks as t}<text class="tick" x={x(t)} y={H - 8} text-anchor={t === 0 ? 'start' : t >= end ? 'end' : 'middle'}>{formatDuration(t)}</text>{/each}
    {#each bands as band, i}
      <path d={area(band)} fill={colors[i % colors.length]} fill-opacity={series[i].uncertain ? '.14' : '.28'} />
      <path d={line(band.top)} fill="none" stroke={colors[i % colors.length]} stroke-width="1.5" stroke-dasharray={series[i].uncertain ? '4 3' : undefined} />
    {/each}
    <!-- What an entry whose users end after their loops can still run at most: not stacked. -->
    {#each series as s, i}
      {#if s.tail.length > 1}<path class="tail" d={line(s.tail)} fill="none" stroke={colors[i % colors.length]} stroke-width="1.5" stroke-dasharray="2 3" />{/if}
    {/each}
    <line class="axis" x1={left} x2={W - right} y1={H - bottom} y2={H - bottom} />
  </svg>
  <ul class="legend">{#each series as s, i}<li><span class="swatch" style:background={colors[i % colors.length]}></span>{s.name}{#if s.note}<span class="note"> · {s.note}</span>{/if}</li>{/each}</ul>
</figure>

<style>
  .load-chart { margin: 0 0 14px; padding: 10px 12px; border: 1px solid var(--line); border-radius: 8px; background: var(--bg); }
  figcaption { display: flex; gap: 8px; align-items: baseline; font-size: 12px; margin-bottom: 4px; }
  svg { width: 100%; height: auto; display: block; }
  .grid { stroke: var(--line); stroke-width: 1; }
  .axis { stroke: var(--dim); stroke-width: 1; }
  .tick { fill: var(--dim); font-size: 10px; }
  .legend { display: flex; flex-wrap: wrap; gap: 4px 14px; list-style: none; margin: 4px 0 0; padding: 0; font-size: 11px; color: var(--dim); }
  .swatch { display: inline-block; width: 10px; height: 10px; border-radius: 2px; margin-right: 5px; vertical-align: -1px; }
  .note { font-style: italic; margin-left: 4px; }
  .dim { color: var(--dim); }
</style>
