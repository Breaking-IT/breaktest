<script lang="ts">
  import { onMount } from "svelte";
  import type { ImportUpdate } from "./backend";

  let { update }: { update: ImportUpdate } = $props();
  const [stage, done, total] = $derived(update);
  let seconds = $state(0);
  onMount(() => {
    const start = performance.now();
    const timer = setInterval(() => {
      seconds = Math.floor((performance.now() - start) / 1000);
    }, 1000);
    return () => clearInterval(timer);
  });
</script>

<div class="run-progress">
  <span role="status">{stage}</span>
  {#if total > 0}
    <span>{done.toLocaleString()} of {total.toLocaleString()}</span>
    <progress aria-label={stage} value={done} max={total}></progress>
  {:else}
    <progress aria-label={stage}></progress>
  {/if}
  <span class="dim elapsed" aria-live="off">Elapsed {Math.floor(seconds / 60)}:{String(seconds % 60).padStart(2, "0")}</span>
</div>

<style>
  .run-progress { display: grid; grid-template-columns: 1fr auto; gap: 8px 16px; margin: 16px 0; font-variant-numeric: tabular-nums; }
  progress { grid-column: 1 / -1; width: 100%; height: 8px; accent-color: var(--accent); }
  .elapsed { font-size: 13px; }
</style>
