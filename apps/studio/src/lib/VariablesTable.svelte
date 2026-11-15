<script lang="ts">
  // The virtual user's variables as they were after a request of a validation run.
  import type { Variable } from "./recorded";

  let { variables }: { variables: Variable[] | null | undefined } = $props();
  let filter = $state("");
  let changedOnly = $state(false);
  const changed = $derived((variables ?? []).filter((v) => v.changed).length);
  const shown = $derived((variables ?? []).filter((v) => (!changedOnly || v.changed) && (!filter || v.name.toLowerCase().includes(filter.toLowerCase()) || v.value.toLowerCase().includes(filter.toLowerCase()))));
</script>

{#if !variables}
  <p class="dim">This run did not report variables for this sample. They come with each request of a validation run.</p>
{:else if variables.length === 0}
  <p class="dim">The user had no variables after this request.</p>
{:else}
  <div class="tools">
    <input type="search" placeholder="Filter by name or value" aria-label="Filter variables" bind:value={filter} />
    <label title="Only the variables this request set or changed"><input type="checkbox" bind:checked={changedOnly} disabled={changed === 0} /> Changed here ({changed})</label>
  </div>
  <table aria-label="Variables after this request">
    <thead><tr><th scope="col">Name</th><th scope="col">Value</th></tr></thead>
    <tbody>
      {#each shown as variable (variable.name)}
        <tr class:changed={variable.changed}>
          <th scope="row"><span class="dot" title={variable.changed ? "Set or changed by this request" : undefined} aria-label={variable.changed ? "changed" : undefined}>{variable.changed ? "●" : ""}</span>{variable.name}</th>
          <td>{#if variable.value === ""}<span class="dim">(empty)</span>{:else}{variable.value}{/if}{#if variable.truncated}<span class="dim" title="The value is longer; the run reports its first 4096 bytes"> …</span>{/if}</td>
        </tr>
      {/each}
    </tbody>
  </table>
  {#if shown.length === 0}<p class="dim">No variable matches.</p>{/if}
  <p class="dim legend"><span class="dot">●</span> set or changed by this request (its scripts, extractors and data), compared with just before it.</p>
{/if}

<style>
  .tools { display: flex; align-items: center; gap: 12px; margin-bottom: 8px; }
  .tools input[type="search"] { flex: 1; min-width: 0; }
  .tools label { display: flex; align-items: center; gap: 5px; font-size: 12px; white-space: nowrap; }
  table { width: 100%; border-collapse: collapse; border: 1px solid var(--line); border-radius: 6px; background: var(--bg); user-select: text; -webkit-user-select: text; }
  th, td { text-align: left; vertical-align: top; padding: 4px 10px; border-bottom: 1px solid var(--line); font: 12px/1.5 var(--mono); }
  thead th { font: 600 11px var(--sans); color: var(--dim); text-transform: uppercase; letter-spacing: 0.05em; }
  tbody th { font-weight: 400; white-space: nowrap; color: var(--variable); width: 1%; }
  td { overflow-wrap: anywhere; white-space: pre-wrap; }
  tbody tr:last-child th, tbody tr:last-child td { border-bottom: 0; }
  tr.changed { background: color-mix(in srgb, var(--warn) 12%, transparent); }
  tr.changed th { font-weight: 600; }
  .dot { display: inline-block; width: 14px; color: var(--warn); font-size: 9px; }
  .legend { font-size: 11px; margin: 8px 0 0; }
  p { margin: 0 0 8px; }
</style>
