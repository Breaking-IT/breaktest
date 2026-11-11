<script lang="ts">
  import type { Phase } from './result-timing';
  let { segments, total, offset = 0, scale = total, compact = false }: { segments: Phase[]; total: number; offset?: number; scale?: number; compact?: boolean } = $props();
</script>
<div class="track" class:compact role="img" aria-label={segments.map(p => `${p.label}: ${p.ms.toFixed(2)} ms`).join(', ')}>
  <div class="bar" style:left={`${Math.max(0, offset) / Math.max(1, scale) * 100}%`} style:width={`${Math.min(100, total / Math.max(1, scale) * 100)}%`}>
    {#each segments as segment}<span style:background={segment.color} style:flex-grow={segment.ms} title={`${segment.label}: ${segment.ms.toFixed(2)} ms`}></span>{/each}
  </div>
</div>
<style>
  .track { position:relative; height:22px; background:var(--raised); border-radius:4px; overflow:hidden; background-image:linear-gradient(to right, var(--line) 1px, transparent 1px); background-size:25% 100%; }
  .bar { position:absolute; top:0; bottom:0; display:flex; min-width:1px; }
  span { flex-basis:0; height:100%; }
  .compact { height:12px; border-radius:2px; }
</style>
