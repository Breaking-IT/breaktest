<script lang="ts">
  // The "Page" tab of a browser transaction: what it cost the browser's main thread, the long
  // frames that blocked it, the size of the pages' DOM and heap as it ended, and what its page
  // load transferred. A section the transaction has nothing for is left out (page-stats.ts).
  import TimingBar from "./TimingBar.svelte";
  import type { BrowserLongFrameEvent, BrowserStatsEvent } from "./backend";
  import { sizeText } from "./result-timing";
  import { blockingMs, cpuSplit, formatCount, formatMs, formatPercent, longFrameRows, pageRows, pageWeight, type WeighedRequest } from "./page-stats";

  let { stats, frames, start, requests = [] }: {
    stats: BrowserStatsEvent | null;
    /** The transaction's long frames. */
    frames: BrowserLongFrameEvent[];
    /** The transaction's start on the clock of the frames' `startMs`. */
    start: number | null;
    /** The transaction's requests, as the waterfall groups them. */
    requests?: WeighedRequest[];
  } = $props();

  const split = $derived(stats ? cpuSplit(stats.cpu) : null);
  const segments = $derived((split?.parts ?? []).filter((part) => part.ms > 0).map((part) => ({ key: part.key, label: part.label, ms: part.ms, color: part.color })));
  const blocking = $derived(blockingMs(frames));
  const table = $derived(longFrameRows(frames, start));
  const rows = $derived(stats ? pageRows(stats.pages) : []);
  const weight = $derived(pageWeight(requests));
  const scriptsTitle = (frame: BrowserLongFrameEvent) => [frame.page, ...(frame.scripts ?? []).map((script) => `${script.function || script.invoker || "script"} ${formatMs(script.durationMs)}${script.url ? ` · ${script.url}` : ""}`)].join("\n");
  const BLOCKING_TEXT = "Main-thread time over 50 ms per task, during this transaction";
</script>

{#if split || frames.length}
  <h5>Main thread</h5>
  {#if split}
    <div class="heading" title="The time the page's main thread worked in this transaction: script, layout, style and the browser's other work"><span class="dim">CPU time</span><strong>{formatMs(split.taskMs)}</strong></div>
    {#if segments.length}<TimingBar {segments} total={segments.reduce((sum, part) => sum + part.ms, 0)} />{/if}
    <div class="legend">{#each split.parts as part (part.key)}<span title={part.title ?? `${part.label}: ${part.ms.toFixed(1)} ms`}><i style:background={part.color}></i>{part.label} <b>{formatMs(part.ms)}</b> <span class="dim">{formatPercent(part.percent)}</span></span>{/each}</div>
  {/if}
  <table class="stats"><tbody>
    <tr title={BLOCKING_TEXT}><th scope="row">Blocking time</th><td>{formatMs(blocking)}</td></tr>
    {#if stats}
      <tr><th scope="row">Layouts</th><td>{formatCount(stats.layouts)}</td></tr>
      <tr><th scope="row">Style recalculations</th><td>{formatCount(stats.styleRecalcs)}</td></tr>
    {/if}
  </tbody></table>
{/if}

{#if frames.length}
  <h5>Long frames</h5>
  <table class="stats long-frames">
    <thead><tr><th scope="col" title="Milliseconds after the transaction started">At</th><th scope="col">Duration</th><th scope="col" title={BLOCKING_TEXT}>Blocking</th><th scope="col" title="What the longest script of the frame was">Cause</th></tr></thead>
    <tbody>
      {#each table.rows as row, i (i)}
        <tr><td>{row.at == null ? "—" : formatMs(row.at)}</td><td>{formatMs(row.durationMs)}</td><td>{formatMs(row.blockingMs)}</td><td class="cause" title={scriptsTitle(row.frame)}>{row.cause || "—"}</td></tr>
      {/each}
    </tbody>
  </table>
  {#if table.more}<p class="note dim">{formatCount(table.more)} more</p>{/if}
{/if}

{#if stats?.pages.length}
  <h5>DOM and memory</h5>
  <table class="stats dom">
    {#if stats.pages.length > 1}<thead><tr><th scope="col"></th>{#each stats.pages as page, i (i)}<th scope="col" class="page">{page.page}</th>{/each}</tr></thead>{/if}
    <tbody>
      {#each rows as row (row.key)}
        <tr title={row.title}><th scope="row">{row.label}</th>{#each row.values as value, i (i)}<td>{value}</td>{/each}</tr>
      {/each}
    </tbody>
  </table>
  <p class="note dim">As the transaction ended.</p>
{/if}

{#if weight.requests}
  <h5>Transferred</h5>
  <table class="stats"><tbody>
    <tr title="The browser's requests of this transaction as the waterfall shows them, bytes as received on the wire"><th scope="row">Total</th><td>{formatCount(weight.requests)} {weight.requests === 1 ? "request" : "requests"} · {sizeText(weight.bytes)}</td></tr>
    {#if weight.otherHosts}
      <tr title={`Hosts other than ${weight.otherHosts.host}, where the first ${requests.some((r) => r.resourceType === "document") ? "document" : "request"} came from`}><th scope="row">Other hosts</th><td>{formatCount(weight.otherHosts.requests)} {weight.otherHosts.requests === 1 ? "request" : "requests"} · {sizeText(weight.otherHosts.bytes)}</td></tr>
    {/if}
  </tbody></table>
  <table class="stats types">
    <thead><tr><th scope="col">Type</th><th scope="col">Requests</th><th scope="col">Received</th></tr></thead>
    <tbody>
      {#each weight.byType as entry (entry.type)}<tr><th scope="row">{entry.type}</th><td>{formatCount(entry.requests)}</td><td>{sizeText(entry.bytes)}</td></tr>{/each}
    </tbody>
  </table>
{/if}

<style>
  .dim { color: var(--dim); }
  h5 { margin: 10px 0 4px; font-size: 11px; color: var(--dim); font-weight: 600; text-transform: uppercase; letter-spacing: 0.05em; }
  .heading { display: flex; align-items: center; justify-content: space-between; gap: 8px; margin-bottom: 6px; font-size: 12px; }
  .heading strong { font: 12px var(--mono); }
  .legend { display: flex; flex-wrap: wrap; gap: 10px 16px; margin-top: 12px; font-size: 11px; }
  .legend > span { display: flex; align-items: center; gap: 5px; }
  .legend i { width: 8px; height: 8px; border-radius: 2px; }
  .legend b { font: 11px var(--mono); }
  .note { font-size: 11px; line-height: 1.5; margin: 4px 0; }
  .stats { width: 100%; border-collapse: collapse; margin: 8px 0; background: var(--bg); }
  .stats th, .stats td { padding: 4px 8px; text-align: left; border-bottom: 1px solid var(--line); }
  .stats th { color: var(--dim); font-weight: normal; width: 36%; }
  .stats td { font: 12px/1.5 var(--mono); overflow-wrap: anywhere; }
  .stats thead th { width: auto; }
  .long-frames td:nth-child(-n+3), .types td, .dom td { font-variant-numeric: tabular-nums; }
  .long-frames th:nth-child(-n+3), .long-frames td:nth-child(-n+3) { width: 14%; white-space: nowrap; }
  .long-frames .cause { color: var(--text); }
  .dom thead th.page { font: 12px var(--mono); overflow-wrap: anywhere; }
  .dom tbody th { width: 30%; }
</style>
