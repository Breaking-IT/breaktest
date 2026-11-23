<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";

  type Usage = { cpuPercent: number | null; usedBytes: number; totalBytes: number };
  let usage = $state<Usage | null>(null);
  let failed = $state(false);
  let cpu = $derived(usage?.cpuPercent ?? null);
  let memory = $derived(usage?.totalBytes ? 100 * usage.usedBytes / usage.totalBytes : null);

  onMount(() => {
    let closed = false;
    let timer: ReturnType<typeof setTimeout>;
    async function refresh() {
      try {
        const next = await invoke<Usage>("resource_usage");
        if (!closed) { usage = next; failed = false; }
      } catch {
        if (!closed) { usage = null; failed = true; }
      } finally {
        if (!closed) timer = setTimeout(refresh, 1000);
      }
    }
    void refresh();
    return () => { closed = true; clearTimeout(timer); };
  });
</script>

{#snippet metric(label: string, percent: number | null, value: string)}
  {@const level = percent === null ? "" : percent >= 90 ? "Critical" : percent >= 75 ? "Elevated" : "Normal"}
  <div class="metric" class:elevated={level === "Elevated"} class:critical={level === "Critical"}>
    <div class="reading"><strong>{label}</strong> <span>{value}</span>
      <small>{level || (failed ? "Unavailable" : "Measuring…")}</small>
    </div>
    <div class="track" aria-hidden="true"><div style:width={`${percent ?? 0}%`}></div></div>
  </div>
{/snippet}

<section aria-label="Resource usage">
  <div><h2>Resource usage</h2><small>Whole machine</small></div>
  {@render metric("CPU", cpu, cpu === null ? "—" : `${cpu.toFixed(1)}%`)}
  {@render metric("Memory", memory, memory === null || !usage ? "—" : `${Math.round(usage.usedBytes / 1e6).toLocaleString()} MB · ${memory.toFixed(1)}%`)}
</section>

<style>
  section { display:flex; flex-wrap:wrap; align-items:center; gap:12px 28px; padding:12px 16px; border-bottom:1px solid var(--line); }
  h2 { margin:0; font-size:1rem; }
  small { color:var(--dim); }
  .metric { --health:var(--ok); flex:1 1 190px; max-width:360px; }
  .elevated { --health:var(--warn); }
  .critical { --health:var(--bad); }
  .reading { display:flex; gap:8px; align-items:baseline; font-variant-numeric:tabular-nums; }
  .reading small { margin-left:auto; }
  .track { height:4px; margin-top:5px; border-radius:4px; overflow:hidden; background:var(--line); }
  .track div { height:100%; background:var(--health); }
</style>
