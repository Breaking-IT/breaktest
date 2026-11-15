<script lang="ts">
  // A line diff, side by side or in one column. The left side is what was recorded.
  import { collapse, sideBySide, unified, type DiffLine } from "./recorded";

  let { lines, layout = "split", left = "Recorded", right = "This run", label, dim }: { lines: DiffLine[]; layout?: "split" | "unified"; left?: string; right?: string; label: string; dim?: (text: string) => boolean } = $props();

  /** Rows drawn at once; a longer diff is cut with a note. */
  const SHOWN = 4000;
  let all = $state(false);
  const rows = $derived.by(() => {
    const built = layout === "split" ? sideBySide(lines) : unified(lines);
    return all ? built : collapse(built);
  });
  const shown = $derived(rows.slice(0, SHOWN));
  const folded = $derived(rows.some((row) => row.kind === "skip"));
</script>

<div class="diff" role="table" aria-label={label} class:unified={layout === "unified"}>
  {#if layout === "split"}
    <div class="titles" role="row"><span role="columnheader">{left}</span><span role="columnheader">{right}</span></div>
  {/if}
  {#each shown as row}
    {#if row.kind === "skip"}
      <button class="skip ghost" onclick={() => (all = true)} title="Show all unchanged lines">⋯ {row.skipped} unchanged line{row.skipped === 1 ? "" : "s"}</button>
    {:else if layout === "split"}
      <div class="row {row.kind}" role="row" class:volatile={dim?.(row.left ?? row.right ?? "")}>
        <span class="no">{row.leftNo ?? ""}</span><span class="cell l" role="cell">{#if row.left !== undefined}<i aria-hidden="true">{row.kind === "same" ? " " : "−"}</i>{row.left}{/if}</span>
        <span class="no">{row.rightNo ?? ""}</span><span class="cell r" role="cell">{#if row.right !== undefined}<i aria-hidden="true">{row.kind === "same" ? " " : "+"}</i>{row.right}{/if}</span>
      </div>
    {:else}
      <div class="row {row.kind}" role="row" class:volatile={dim?.(row.left ?? row.right ?? "")}>
        <span class="no">{row.leftNo ?? ""}</span><span class="no">{row.rightNo ?? ""}</span>
        <span class="cell {row.kind === 'removed' ? 'l' : row.kind === 'added' ? 'r' : ''}" role="cell"><i aria-label={row.kind === "removed" ? "recorded only" : row.kind === "added" ? "this run only" : undefined}>{row.kind === "removed" ? "−" : row.kind === "added" ? "+" : " "}</i>{row.kind === "added" ? row.right : row.left}</span>
      </div>
    {/if}
  {/each}
  {#if rows.length > SHOWN}<p class="dim note">{(rows.length - SHOWN).toLocaleString()} more lines are not shown.</p>{/if}
  {#if all && folded === false && lines.length > 12}<button class="skip ghost" onclick={() => (all = false)}>Fold unchanged lines</button>{/if}
  {#if lines.length === 0}<p class="dim note">Empty.</p>{/if}
</div>

<style>
  .diff { font: 12px/1.55 var(--mono); border: 1px solid var(--line); border-radius: 6px; background: var(--bg); overflow: hidden; user-select: text; -webkit-user-select: text; }
  .titles { display: grid; grid-template-columns: 1fr 1fr; font: 600 11px var(--sans); color: var(--dim); text-transform: uppercase; letter-spacing: 0.05em; border-bottom: 1px solid var(--line); }
  .titles span { padding: 4px 10px; }
  .titles span + span { border-left: 1px solid var(--line); }
  .row { display: grid; grid-template-columns: 38px minmax(0, 1fr) 38px minmax(0, 1fr); }
  .unified .row { grid-template-columns: 38px 38px minmax(0, 1fr); }
  .no { color: var(--dim); text-align: right; padding-right: 6px; opacity: 0.7; user-select: none; -webkit-user-select: none; font-variant-numeric: tabular-nums; }
  .cell { white-space: pre-wrap; overflow-wrap: anywhere; padding-right: 8px; min-height: 1.55em; }
  .cell i { font-style: normal; display: inline-block; width: 1.4ch; color: var(--dim); user-select: none; -webkit-user-select: none; }
  .row:not(.unified *) .cell.r, .row:not(.unified *) .no:nth-child(3) { border-left: 1px solid var(--line); }
  .removed .cell.l, .changed .cell.l { background: color-mix(in srgb, var(--bad) 16%, transparent); }
  .added .cell.r, .changed .cell.r { background: color-mix(in srgb, var(--ok) 16%, transparent); }
  .removed .cell.l i, .changed .cell.l i { color: var(--bad); }
  .added .cell.r i, .changed .cell.r i { color: var(--ok); }
  /* The side that has no line for this row. */
  .removed:not(.unified *) .cell.r, .added:not(.unified *) .cell.l { background: color-mix(in srgb, var(--dim) 8%, transparent); }
  .volatile .cell { opacity: 0.6; }
  .skip { display: block; width: 100%; border-radius: 0; border: 0; border-block: 1px dashed var(--line); padding: 2px 10px; text-align: center; font: 11px var(--sans); color: var(--dim); }
  .note { margin: 0; padding: 6px 10px; font: 12px var(--sans); }
</style>
