<script lang="ts">
  import { formatBytes } from "./page-stats";
  import RecorderDetailPanel from "./RecorderDetailPanel.svelte";
  import { onMount, tick } from "svelte";
  import type { Backend } from "./backend";

  let { api, address }: { api: Backend; address: string } = $props();
  type Row = { method: string; url: string; status?: number | null; bodyBytes?: number | null };
  let rows = $state<Row[]>([]);
  let timeline = $state<({ kind: "request"; id: number } | { kind: "transaction"; name: string })[]>([]);
  let viewport: HTMLDivElement;
  let selected = $state<number | null>(null);
  let error = $state("");

  onMount(() => {
    let cursor = 0;
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    async function refresh() {
      try {
        const changes = await api.recordStatus(cursor);
        if (!active) return;
        const following = !viewport || viewport.scrollHeight - viewport.scrollTop - viewport.clientHeight < 4;
        for (const change of changes) {
          if (change.kind === "transaction") {
            timeline.push(change);
          } else if (change.kind === "start") {
            rows[change.id] = { method: change.method, url: change.url };
            timeline.push({ kind: "request", id: change.id });
          } else {
            rows[change.id].status = change.status;
            rows[change.id].bodyBytes = change.body_bytes;
          }
        }
        cursor += changes.length;
        error = "";
        if (changes.length && following) {
          await tick();
          if (active && viewport) viewport.scrollTop = viewport.scrollHeight;
        }
      } catch (e) {
        if (active) error = String(e);
      }
      if (active) timer = setTimeout(refresh, 500);
    }
    void refresh();
    return () => { active = false; clearTimeout(timer); };
  });
</script>

<p class="ok">Recording on <span class="mono">{address}</span> · {rows.length} request{rows.length === 1 ? "" : "s"}</p>
{#if error}<p>Couldn’t update request list. {error}</p>{/if}
<div class="split" class:inspecting={selected !== null}>
<div class="requests" bind:this={viewport}>
  <table aria-label="Live proxy requests">
    <thead><tr><th>Status</th><th class="size" title="Response body size">Size</th><th>Method</th><th>URL</th></tr></thead>
    <tbody>
      {#each timeline as item}
        {#if item.kind === "transaction"}
          <tr class="transaction"><td colspan="4"><span>Transaction</span> <strong>{item.name}</strong></td></tr>
        {:else}
          {@const id = item.id}
          {@const row = rows[id]}
        <tr class:selected={selected === id}>
          <td>{row.status === undefined ? "Pending" : row.status ?? "Failed"}</td>
          <td class="size">{formatBytes(row.bodyBytes)}</td>
          <td>{row.method}</td>
          <td class="url"><button class="inspect" aria-pressed={selected === id} onclick={() => selected = id}>{row.url}</button></td>
        </tr>
        {/if}
      {:else}
        <tr><td colspan="4">Waiting for requests…</td></tr>
      {/each}
    </tbody>
  </table>
</div>

{#if selected !== null}
  {#key selected}
    <RecorderDetailPanel {api} id={selected} row={rows[selected]} onclose={() => selected = null} />
  {/key}
{/if}
</div>

<style>
  .split { display: grid; min-width: 0; gap: 12px; }
  .inspecting { grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); }
  tbody tr { position: relative; }
  tr.selected, tbody tr:has(.inspect:hover) { background: var(--select); }
  .inspect { background: transparent; border: 0; padding: 0; color: inherit; font: inherit; text-align: left; overflow-wrap: anywhere; cursor: pointer; }
  .inspect::after { content: ""; position: absolute; inset: 0; }
  @media (max-width: 800px) { .inspecting { grid-template-columns: 1fr; } .inspecting .requests { height: 26vh; } }

  .ok { color: var(--ok); }
  .requests { overflow: auto; height: 56vh; min-width: 0; border: 1px solid var(--line); border-radius: 6px; }
  table { width: 100%; border-collapse: separate; border-spacing: 0; font-size: 12px; }
  th, td { padding: 5px 7px; text-align: left; vertical-align: top; white-space: nowrap; }
  th { z-index: 1; position: sticky; top: 0; background: var(--panel); border-bottom: 1px solid var(--line); }
  td.url { width: 100%; white-space: normal; overflow-wrap: anywhere; }
  .size { text-align: right; font-variant-numeric: tabular-nums; }
  td[colspan] { text-align: left; color: var(--dim); }
  .transaction td { background: var(--select); border-inline-start: 3px solid var(--accent); padding: 7px 10px; white-space: normal; overflow-wrap: anywhere; }
  .transaction span { color: var(--dim); margin-right: 6px; }
  .transaction strong { color: var(--text); }
</style>
