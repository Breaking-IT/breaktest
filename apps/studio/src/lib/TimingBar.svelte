<script lang="ts">
  import type { Phase } from './result-timing';
  // `label` (compact rows) is the response time, written in the track beside its bar. `marks`
  // are thin lines across the track at a place in percent of it (page-load marks).
  let { segments, total, offset = 0, scale = total, compact = false, label = '', marks = [] }: { segments: Phase[]; total: number; offset?: number; scale?: number; compact?: boolean; label?: string; marks?: { at: number; color: string; title?: string }[] } = $props();
  const start = $derived(Math.min(100, Math.max(0, offset) / Math.max(1, scale) * 100));
  const width = $derived(Math.min(100 - start, total / Math.max(1, scale) * 100));
  const end = $derived(start + width);
  // After the bar when there is room, before it otherwise, on it when it fills the track.
  const side = $derived(end <= 72 ? 'after' : start >= 28 ? 'before' : 'on');
</script>
<div class="track" class:compact role="img" aria-label={segments.map(p => `${p.label}: ${p.ms.toFixed(2)} ms`).join(', ')}>
  <div class="bar" style:left={`${start}%`} style:width={`${width}%`}>
    {#each segments as segment}<span style:background={segment.color} style:flex-grow={segment.ms} title={`${segment.label}: ${segment.ms.toFixed(2)} ms`}></span>{/each}
  </div>
  {#each marks as mark}<i style:left={`${mark.at}%`} style:background={mark.color} title={mark.title} class:hint={!!mark.title}></i>{/each}
  {#if label}<b class={side} style:left={side === 'after' ? `${end}%` : undefined} style:right={side === 'before' ? `${100 - start}%` : side === 'on' ? `${100 - end}%` : undefined}>{label}</b>{/if}
</div>
<style>
  .track { position:relative; height:22px; background:var(--raised); border-radius:4px; overflow:hidden; background-image:linear-gradient(to right, var(--line) 1px, transparent 1px); background-size:25% 100%; }
  .bar { position:absolute; top:0; bottom:0; display:flex; min-width:2px; }
  span { flex-basis:0; height:100%; }
  .compact { height:16px; border-radius:3px; }
  .compact .bar { top:3px; bottom:3px; border-radius:2px; overflow:hidden; }
  b { position:absolute; top:0; bottom:0; display:flex; align-items:center; padding:0 5px; font:500 10px/1 var(--mono); color:var(--text); white-space:nowrap; font-variant-numeric:tabular-nums; pointer-events:none; }
  b.on { color:#fff; text-shadow:0 0 3px #000c; }
  i { position:absolute; top:0; bottom:0; width:1px; margin-left:-0.5px; opacity:.85; pointer-events:none; }
  /* A line with a tooltip takes the pointer a few pixels around it. */
  i.hint { pointer-events:auto; }
  i.hint::before { content:""; position:absolute; top:0; bottom:0; left:-3px; right:-3px; }
</style>
