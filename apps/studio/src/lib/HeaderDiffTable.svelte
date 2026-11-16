<script lang="ts">
  // Headers (or query parameters) lined up by name: recorded beside this run, each marked as
  // the same, changed, only recorded or only in this run.
  import type { HeaderDiff } from "./header-diff";

  let { diff, label, noun = "header", left = "Recorded", right = "This run" }: { diff: HeaderDiff; label: string; noun?: string; left?: string; right?: string } = $props();
  let all = $state(false);
  const differing = $derived(diff.rows.filter((row) => row.state !== "same"));
  const shown = $derived(all ? diff.rows : differing);
  const marks = { same: "", changed: "~", added: "+", removed: "−" } as const;
  const words = { same: "same", changed: "changed", added: "only in this run", removed: "only recorded" } as const;
</script>

<div class="header-diff" role="table" aria-label={label}>
  <div class="row titles" role="row"><span role="columnheader" class="mark"></span><span role="columnheader">Name</span><span role="columnheader">{left}</span><span role="columnheader">{right}</span></div>
  {#each shown as row (row.key)}
    <div class="row {row.state}" class:volatile={row.volatile} role="row" title={`${row.name}: ${words[row.state]}${row.volatile ? " (expected to differ, not counted)" : ""}${row.reordered ? " · values in another order" : ""}`}>
      <span class="mark" role="cell" aria-label={words[row.state]}>{marks[row.state]}</span>
      <span class="name" role="cell">{row.name}</span>
      <span class="value l" role="cell">{#each row.recorded as value}<span class="line">{value || " "}</span>{:else}<span class="none">—</span>{/each}</span>
      <span class="value r" role="cell">{#each row.run as value}<span class="line">{value || " "}</span>{:else}<span class="none">—</span>{/each}</span>
    </div>
  {:else}
    <p class="dim note">{diff.rows.length ? `Every ${noun} is the same.` : `No ${noun}s on either side.`}</p>
  {/each}
  {#if diff.rows.length > differing.length}
    <button class="more ghost" onclick={() => (all = !all)}>{all ? `Show only the ${noun}s that differ` : `Show all ${diff.rows.length} ${noun}s (${diff.rows.length - differing.length} the same)`}</button>
  {/if}
</div>
{#if diff.orderDiffers}<p class="dim small">The {noun}s come in another order; order is not counted as a difference.</p>{/if}

<style>
  .header-diff { font: 12px/1.55 var(--mono); border: 1px solid var(--line); border-radius: 6px; background: var(--bg); overflow: hidden; user-select: text; -webkit-user-select: text; }
  .row { display: grid; grid-template-columns: 20px minmax(110px, 0.6fr) minmax(0, 1fr) minmax(0, 1fr); border-top: 1px solid color-mix(in srgb, var(--line) 60%, transparent); }
  .row:first-child { border-top: 0; }
  .titles { font: 600 11px var(--sans); color: var(--dim); text-transform: uppercase; letter-spacing: 0.05em; border-bottom: 1px solid var(--line); }
  .row > span { padding: 2px 8px; min-width: 0; }
  .mark { text-align: center; color: var(--dim); user-select: none; -webkit-user-select: none; padding: 2px 0 !important; }
  .name { overflow-wrap: anywhere; font-weight: 600; }
  .value { display: flex; flex-direction: column; white-space: pre-wrap; overflow-wrap: anywhere; }
  .value.r { border-left: 1px solid var(--line); }
  .none { color: var(--dim); }
  .changed .value.l, .removed .value.l { background: color-mix(in srgb, var(--bad) 14%, transparent); }
  .changed .value.r, .added .value.r { background: color-mix(in srgb, var(--ok) 14%, transparent); }
  .changed .mark { color: var(--warn); }
  .added .mark { color: var(--ok); }
  .removed .mark { color: var(--bad); }
  .volatile { opacity: 0.6; }
  .note { margin: 0; padding: 6px 10px; font: 12px var(--sans); }
  .more { display: block; width: 100%; border-radius: 0; border: 0; border-top: 1px dashed var(--line); padding: 2px 10px; text-align: center; font: 11px var(--sans); color: var(--dim); }
  .small { font-size: 12px; margin: 4px 0 0; }
</style>
