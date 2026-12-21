<script lang="ts">
  import type { Generator } from "./generators.svelte";

  let { items }: { items: Record<string, Generator> } = $props();
  let dialog: HTMLDialogElement;
  let open = $state(false);
  const rate = (bytes?: number) => bytes == null ? "—" : (bytes / 1024).toFixed(1);
  const mib = (bytes: number) => (bytes / 1048576).toFixed(1);
</script>

<button class="delivery" onclick={() => { open = true; dialog.showModal(); }}>Delivery</button>
<dialog bind:this={dialog} onclose={() => open = false} aria-labelledby="delivery-title">
  <header>
    <strong id="delivery-title">Result delivery</strong>
    <button onclick={() => dialog.close()}>Close</button>
  </header>
  {#if open}
    <div class="scroll">
      <table>
        <thead><tr>
          <th>Generator</th><th>Queue / limit (MiB)</th><th>Pending batches</th>
          <th>Last ack (ms)</th><th>Retries</th><th>Reconnects</th>
          <th>WS in (KiB/s)</th><th>WS out (KiB/s)</th>
        </tr></thead>
        <tbody>
          {#each Object.values(items) as item (item.id)}
            {@const d = item.delivery}
            <tr>
              <th scope="row">{item.id}{item.lost ? " (lost)" : ""}</th>
              <td class:high={d && d.limitBytes > 0 && d.queuedBytes >= d.limitBytes * 0.8}>
                {d ? mib(d.queuedBytes) + " / " + mib(d.limitBytes) : "—"}
              </td>
              <td>{d?.outstanding ?? "—"}</td><td>{d?.ackMs?.toFixed(1) ?? "—"}</td>
              <td>{d?.retries ?? "—"}</td><td>{item.reconnects ?? "—"}</td>
              <td>{rate(item.wsRxBps)}</td><td>{rate(item.wsTxBps)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    <small>WebSocket rates show traffic into and out of the controller. Local workers use an internal connection.</small>
  {/if}
</dialog>

<style>
  .delivery { float: right; margin-bottom: 6px }
  dialog { max-width: 94vw; background: var(--panel); color: inherit; border: 1px solid var(--line); border-radius: 12px; padding: 18px }
  dialog::backdrop { background: #0008 }
  header { display: flex; align-items: center; justify-content: space-between }
  .scroll { overflow: auto; max-height: 65vh; margin: 12px 0 }
  table { border-collapse: collapse; font-variant-numeric: tabular-nums }
  th, td { padding: 8px; text-align: right; white-space: nowrap; border-bottom: 1px solid var(--line) }
  th:first-child { text-align: left }
  thead th { position: sticky; top: 0; background: var(--panel) }
  .high { color: var(--warn) }
</style>
