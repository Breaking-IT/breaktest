<script lang="ts">
  import type { Generator } from "./generators.svelte";

  let { items }: { items: Record<string, Generator> } = $props();
  let query = $state("");
  let viewport: HTMLDivElement;
  const generators = $derived(Object.values(items));
  const search = $derived(query.trim().toLowerCase());
  const visible = $derived(
    search ? generators.filter((g) => g.id.toLowerCase().includes(search)) : generators,
  );
  const rate = (bytes?: number) => (bytes == null ? "—" : (bytes / 1024).toFixed(1));
  const mib = (bytes: number) => (bytes / 1048576).toFixed(1);
</script>

<section aria-label="Result delivery">
  <header>
    <strong>Result delivery</strong>
    {#if generators.length > 8 || query}
      <span class="dim" role="status">{visible.length} of {generators.length}</span>
      <input
        type="search"
        aria-label="Filter generators"
        placeholder="Filter generators"
        bind:value={query}
        oninput={() => (viewport.scrollTop = 0)}
      />
    {/if}
  </header>
  <div class="scroll" bind:this={viewport}>
    <table>
      <thead
        ><tr>
          <th>Generator</th><th>Queue / limit (MiB)</th><th>Peak (MiB)</th><th>Pending batches</th>
          <th>Last ack (ms)</th><th>Retries</th><th>Reconnects</th>
          <th>WS in (KiB/s)</th><th>WS out (KiB/s)</th>
        </tr></thead
      >
      <tbody>
        {#each visible as item (item.id)}
          {@const d = item.delivery}
          <tr>
            <th scope="row">{item.id}{item.lost ? " (incomplete)" : item.settled ? " (done)" : ""}</th>
            <td class:high={d && d.limitBytes > 0 && d.queuedBytes >= d.limitBytes * 0.8}>
              {d ? mib(d.queuedBytes) + " / " + mib(d.limitBytes) : "—"}
            </td>
            <td>{d?.peakQueuedBytes == null ? "—" : mib(d.peakQueuedBytes)}</td>
            <td>{d?.outstanding ?? "—"}</td><td>{d?.ackMs?.toFixed(1) ?? "—"}</td>
            <td>{d?.retries ?? "—"}</td><td>{item.reconnects ?? "—"}</td>
            <td>{rate(item.wsRxBps)}</td><td>{rate(item.wsTxBps)}</td>
          </tr>
        {:else}
          <tr
            ><td class="empty" colspan="9">{search ? "No matching generators" : "Waiting for generators…"}</td
            ></tr
          >
        {/each}
      </tbody>
    </table>
  </div>
</section>

<style>
  section {
    background: var(--bg);
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 14px;
    margin-bottom: 12px;
  }
  .scroll {
    overflow: auto;
    max-height: 34vh;
    margin-top: 8px;
  }
  header {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  input {
    margin-left: auto;
    max-width: 48%;
    min-width: 0;
  }
  .empty {
    text-align: center;
    color: var(--dim);
  }
  th:first-child {
    position: sticky;
    left: 0;
    background: var(--bg);
  }
  thead th:first-child {
    z-index: 2;
    background: var(--panel);
  }
  table {
    font-size: 12px;
    width: 100%;
    border-collapse: collapse;
    font-variant-numeric: tabular-nums;
  }
  th,
  td {
    padding: 8px;
    text-align: right;
    white-space: nowrap;
    border-bottom: 1px solid var(--line);
  }
  th:first-child {
    text-align: left;
  }
  thead th {
    position: sticky;
    top: 0;
    z-index: 1;
    background: var(--panel);
  }
  .high {
    color: var(--warn);
  }
</style>
