<script lang="ts">
  import { formatDateTime } from "./date-time";
  // A run that is still being written, opened in Results.
  import { onMount } from "svelte";
  import { formatDuration } from "./load-model";
  let { startedMs, onOpenLive, reason = "" }: {
    startedMs: number;
    /** Set when this Studio runs or follows the test. */
    onOpenLive?: () => void;
    /** Why this Studio does not follow it. */
    reason?: string;
  } = $props();
  let now = $state(Date.now());
  onMount(() => {
    const timer = setInterval(() => now = Date.now(), 1000);
    return () => clearInterval(timer);
  });
</script>

<section>
  <h2><span class="dot" aria-hidden="true"></span>This test is running</h2>
  <p class="dim">Started {formatDateTime(startedMs)} · {formatDuration(Math.max(0, Math.floor((now - startedMs) / 1000)))} ago</p>
  {#if onOpenLive}
    <button class="primary" onclick={onOpenLive}>Open live dashboard</button>
  {:else}
    <p>Its live metrics cannot be shown here{reason ? `: ${reason}` : ""}.</p>
    <p>To pause or stop it, use the window it was started in, or <code>bt control list</code> in a terminal.</p>
    <p>The results open here when the test ends.</p>
  {/if}
</section>

<style>
  section { max-width:60ch; padding:14px }
  h2 { display:flex; align-items:center; gap:8px; margin:0 0 4px; font-size:1rem }
  p { margin:0 0 10px }
  .dot { width:8px; height:8px; border-radius:50%; background:var(--ok) }
</style>
