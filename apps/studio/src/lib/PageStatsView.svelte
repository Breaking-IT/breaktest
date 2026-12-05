<script lang="ts">
  // The "Page" tab of a browser transaction: its page metrics (FCP, LCP, CLS, INP, …), what it
  // cost the browser's main thread, the long frames that blocked it, the size of the pages' DOM
  // and heap as it ended, what its page load transferred and what the flow's block and ignore
  // patterns kept out. A section the transaction has nothing for is left out (page-stats.ts).
  import TimingBar from "./TimingBar.svelte";
  import type { BrowserLongFrameEvent, BrowserStatsEvent } from "./backend";
  import type { FilteredCount } from "./request-filter";
  import { MARKS, sizeText } from "./result-timing";
  import { PAGE_METRICS, pageMetricText, type PageMetric } from "./page-metrics";
  import { blockingMs, cpuSplit, formatCount, formatMs, formatPercent, longFrameRows, pageRows, pageWeight, type WeighedRequest } from "./page-stats";

  let { stats, frames, start, requests = [], metrics = [], filtered = [] }: {
    stats: BrowserStatsEvent | null;
    /** The transaction's long frames. */
    frames: BrowserLongFrameEvent[];
    /** The transaction's start on the clock of the frames' `startMs`. */
    start: number | null;
    /** The transaction's requests, as the waterfall groups them. */
    requests?: WeighedRequest[];
    /** The transaction's page metrics. */
    metrics?: PageMetric[];
    /** What the flow's block and ignore patterns kept out of the transaction, per pattern. */
    filtered?: FilteredCount[];
  } = $props();

  /** The waterfall's line of a page metric: its colour is the metric's swatch. */
  const LINE_OF: Record<string, string> = { FCP: "FCP", LCP: "LCP", DOMContentLoaded: "domContentLoaded", Load: "load" };

  const split = $derived(stats ? cpuSplit(stats.cpu) : null);
  const segments = $derived((split?.parts ?? []).filter((part) => part.ms > 0).map((part) => ({ key: part.key, label: part.label, ms: part.ms, color: part.color })));
  const blocking = $derived(blockingMs(frames));
  const table = $derived(longFrameRows(frames, start));
  const rows = $derived(stats ? pageRows(stats.pages) : []);
  const weight = $derived(pageWeight(requests));
  const scriptsTitle = (frame: BrowserLongFrameEvent) => [frame.page, ...(frame.scripts ?? []).map((script) => `${script.function || script.invoker || "script"} ${formatMs(script.durationMs)}${script.url ? ` · ${script.url}` : ""}`)].join("\n");
  const BLOCKING_TEXT = "Main-thread time over 50 ms per task, during this transaction";
</script>

{#if metrics.length}
  <h5>Page metrics</h5>
  <table class="stats page-metrics"><tbody>
    {#each metrics as metric (metric.name)}
      {@const line = MARKS[LINE_OF[metric.name] ?? ""]}
      <tr title={`${PAGE_METRICS[metric.name]?.label ?? metric.name}: ${PAGE_METRICS[metric.name]?.explain ?? ""}${line ? " The line of this colour on the waterfall." : ""}`}><th scope="row"><i class="swatch" class:value={!line} style:background={line?.color}></i>{metric.name}</th><td><b>{pageMetricText(metric)}</b>{#if metric.element || metric.url}<div class="lcp-element">{metric.element ?? ""}{metric.element && metric.url ? " · " : ""}{metric.url ?? ""}</div>{/if}</td></tr>
    {/each}
  </tbody></table>
  <p class="note dim">Measured in the browser bt drives: times from the navigation's start; CLS and INP once the page load is final. Comparable between runs on the same setup, not a measure of real users' devices.</p>
{/if}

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

{#if filtered.length}
  <h5>Blocked and ignored requests</h5>
  <table class="stats filtered"><thead><tr><th scope="col">Pattern</th><th scope="col">Blocked</th><th scope="col">Ignored</th></tr></thead><tbody>
    {#each filtered as count (count.pattern)}<tr><th scope="row"><code>{count.pattern}</code></th><td>{count.blocked}</td><td>{count.ignored}</td></tr>{/each}
  </tbody></table>
  <p class="note dim">Requests that started in this transaction and matched the flow's <code>browser.block</code> (not sent) or <code>browser.ignore</code> (sent, not recorded) patterns. They have no rows and count toward nothing.</p>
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
  .page-metrics th { width: 22%; white-space: nowrap; }
  .swatch { display: inline-block; width: 2px; height: 11px; margin-right: 6px; vertical-align: -1px; }
  .swatch.value { width: 6px; height: 6px; border-radius: 50%; background: var(--dim); vertical-align: 1px; }
  .lcp-element { font: 11px var(--mono); color: var(--dim); overflow-wrap: anywhere; }
</style>
