<script lang="ts">
  // A run that is still being written, opened in Results.
  import { onMount } from "svelte";
  import { formatDuration } from "./load-model";
  let { startedMs, onOpenLive }: {
    startedMs: number;
    /** Set when this Studio runs the test. */
    onOpenLive?: () => void;
  } = $props();
  let now = $state(Date.now());
  onMount(() => {
    const timer = setInterval(() => now = Date.now(), 1000);
    return () => clearInterval(timer);
  });
</script>

<section>
  <h2><span class="dot" aria-hidden="true"></span>This test is running</h2>
  <p class="dim">Started {new Date(startedMs).toLocaleString()} · {formatDuration(Math.max(0, Math.floor((now - startedMs) / 1000)))} ago</p>
  {#if onOpenLive}
    <button class="primary" onclick={onOpenLive}>Open live dashboard</button>
  {:else}
    <p>It was started in another Studio window or with the <code>bt</code> command. Its live metrics, Pause and Stop are only available there.</p>
    <p>The results open here when the test ends.</p>
  {/if}
</section>

<style>
  section { max-width:60ch; padding:14px }
  h2 { display:flex; align-items:center; gap:8px; margin:0 0 4px; font-size:1rem }
  p { margin:0 0 10px }
  .dot { width:8px; height:8px; border-radius:50%; background:var(--ok) }
</style>
