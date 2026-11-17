<script lang="ts">
  // The results of a run: every request of a validation (in the validation window), or the
  // live picture of a load run (in the dock).
  import { untrack } from "svelte";
  import RunLog from "./RunLog.svelte";
  import ValidationList from "./ValidationList.svelte";
  import { clampSplit, restoredPick } from "./validation-state";
  import TimingBar from "./TimingBar.svelte";
  import LiveChart from "./LiveChart.svelte";
  import MessageBody from "./MessageBody.svelte";
  import { phases } from "./result-timing";
  import RecordedView from "./RecordedView.svelte";
  import CompareView from "./CompareView.svelte";
  import VariablesTable from "./VariablesTable.svelte";
  import type { Backend, Sample, Summary, Tick } from "./backend";
  import { responseActionsFor, type RequestEdit, type RequestEditResult } from "./response-actions";

  let {
    onNavigate,
    pending,
    phase,
    mode,
    running,
    samples,
    ticks,
    summary,
    logs,
    exitCode,
    api = null,
    plan = null,
    layout = "side",
    split = $bindable(52),
    autoScroll = true,
    seconds = 0,
    run = 1,
    initialPick = -1,
    onRequestEdit,
    details,
  }: { onRequestEdit?: (edit: RequestEdit) => Promise<RequestEditResult>; api?: Backend | null; plan?: string | null; onNavigate:(sample:Sample)=>void; pending: string[]; phase: string; mode: "validate" | "run" | null; running: boolean; samples: (Sample | { flow: string })[]; ticks: Tick[]; summary: Summary | null; logs: string[]; exitCode: number | null | undefined } & {
    /** Validation: the list beside the details, or above them. */
    layout?: "side" | "stacked";
    /** Validation: the list's share of the room, in percent. */
    split?: number;
    /** Validation: the list follows the newest result. */
    autoScroll?: boolean;
    /** Validation: how long the run has taken. */
    seconds?: number;
    /** Validation: the number of the run shown (0: none yet). */
    run?: number;
    /** Validation: the place in `samples` of the request to show selected at first. */
    initialPick?: number;
    /** Validation, in the detached window: `samples` are light rows, and the details of one
     * come from here: `get` gives them when they are there, `want` asks for them. */
    details?: { get(row: Sample, index: number): Sample | null; want(row: Sample, index: number): void };
  } = $props();

  // The selected result, by its place in `samples`: the same result when the list is replaced
  // by a newer copy of itself.
  let pickedAt = $state(-1);
  const picked = $derived.by((): Sample | null => {
    const item = pickedAt >= 0 ? samples[pickedAt] : undefined;
    return item && !("flow" in item) ? item : null;
  });
  /** What the details show: the result itself, or (for a light row) what `details` has of it. */
  const detail = $derived(picked && details ? details.get(picked, pickedAt) : picked);
  // Details that are not there are asked for, and again while they do not come.
  $effect(() => {
    if (!picked || !details || detail) return;
    const source = details, row = picked, at = pickedAt;
    untrack(() => source.want(row, at));
    const again = setInterval(() => source.want(row, at), 2000);
    return () => clearInterval(again);
  });
  let tab = $state<'request' | 'response' | 'variables' | 'metadata'>('response');
  // The recording of the picked request, shown over the results: on its own, or compared with the request or response of the run.
  let recordedView = $state<'response' | null>(null);
  let compareSide = $state<'request' | 'response' | null>(null);
  const tabNames = { request: 'Request', response: 'Response', variables: 'Variables', metadata: 'Metadata' };
  const tabs = ['request', 'response', 'variables', 'metadata'] as const;
  function tabKey(event: KeyboardEvent) {
    const index = tabs.indexOf(tab);
    const next = event.key === 'ArrowRight' ? (index + 1) % tabs.length : event.key === 'ArrowLeft' ? (index + tabs.length - 1) % tabs.length : event.key === 'Home' ? 0 : event.key === 'End' ? tabs.length - 1 : -1;
    if (next < 0) return;
    event.preventDefault(); tab = tabs[next];
    (event.currentTarget as HTMLElement).parentElement?.querySelectorAll<HTMLButtonElement>('[role=tab]')[next]?.focus();
  }
  const timing = (value: number | null | undefined) => value == null ? "—" : ms(value);
  const bytes = (value: number | null) => value == null ? "Unavailable" : `${value.toLocaleString()} B`;
  const tlsLabel = (value: string | null) => value?.replace("TLSv1_", "TLS 1.") ?? "None";

  // A new run starts with nothing picked: the place selected in the run before is another
  // request in this one.
  let shownRun = untrack(() => run);
  let restored = false;
  $effect(() => {
    const current = run, none = samples.length === 0;
    untrack(() => {
      if (current === shownRun && !none) return;
      if (current !== shownRun) restored = true;
      shownRun = current;
      pickedAt = -1; recordedView = null; compareSide = null;
    });
  });

  const ms = (value: number) => (value >= 1000 ? `${(value / 1000).toFixed(2)} s` : value >= 10 ? `${value.toFixed(0)} ms` : `${value.toFixed(1)} ms`);

  // Per second: requests and their average time, from the ticks.
  const series = $derived(
    ticks.map((tick) => {
      const requests = tick.rows.filter((r) => r.kind === "request");
      const count = requests.reduce((a, r) => a + r.count, 0);
      const time = requests.reduce((a, r) => a + r.avgMs * r.count, 0);
      return { second: tick.seconds, rate: count, avg: count ? time / count : 0, errors: requests.reduce((a, r) => a + r.errors, 0), users: tick.users };
    }),
  );

  // Running totals per name while the run is going; the engine's own summary once it ends.
  const table = $derived.by(() => {
    if (summary && summary.rows.length) return summary.rows;
    const totals = new Map<string, { kind: string; name: string; count: number; errors: number; time: number; maxMs: number }>();
    for (const tick of ticks) {
      for (const row of tick.rows) {
        const key = `${row.kind}/${row.name}`;
        const entry = totals.get(key) ?? { kind: row.kind, name: row.name, count: 0, errors: 0, time: 0, maxMs: 0 };
        entry.count += row.count;
        entry.errors += row.errors;
        entry.time += row.avgMs * row.count;
        entry.maxMs = Math.max(entry.maxMs, row.maxMs);
        totals.set(key, entry);
      }
    }
    return [...totals.values()].map((t) => ({ ...t, avgMs: t.count ? t.time / t.count : 0, p50Ms: NaN, p95Ms: NaN, p99Ms: NaN, perSecond: NaN }));
  });

  const last = $derived(ticks.at(-1));
  const dropped = $derived(summary?.droppedArrivals ?? last?.droppedArrivals);

  // The charts move smoothly between reports; the tiles show the reports' exact numbers.
  const rates = $derived(series.map((s) => ({ t: s.second, v: s.rate })));
  const averages = $derived(series.map((s) => ({ t: s.second, v: s.avg })));

  // The validation window moves between the Studio window and a window of its own: the
  // selection goes with it, as the request's place in `samples`.
  export function pickedIndex(): number {
    return picked ? pickedAt : -1;
  }
  // Only once, and never over a result the user selected meanwhile.
  $effect(() => {
    if (restored || initialPick < 0 || samples.length <= initialPick) return;
    const at = restoredPick(initialPick, untrack(() => pickedAt), samples);
    restored = true;
    if (at >= 0) pickedAt = at;
  });

  // The divider between the list and the details: dragged, or moved with the arrow keys.
  let splitHost = $state<HTMLDivElement>();
  function dragSplit(event: PointerEvent) {
    if (event.button !== 0 || !splitHost) return;
    event.preventDefault();
    const target = event.currentTarget as HTMLElement;
    const box = splitHost.getBoundingClientRect();
    // A narrow window shows the list above the details whatever the layout says.
    const vertical = getComputedStyle(splitHost).flexDirection === "column";
    target.setPointerCapture(event.pointerId);
    const move = (e: PointerEvent) => { split = clampSplit(vertical ? ((e.clientY - box.top) / box.height) * 100 : ((e.clientX - box.left) / box.width) * 100); };
    const finish = () => { target.removeEventListener("pointermove", move); target.removeEventListener("pointerup", finish); target.removeEventListener("pointercancel", finish); target.removeEventListener("lostpointercapture", finish); };
    target.addEventListener("pointermove", move);
    target.addEventListener("pointerup", finish);
    target.addEventListener("pointercancel", finish);
    target.addEventListener("lostpointercapture", finish);
  }
  function keySplit(event: KeyboardEvent) {
    const step = ["ArrowLeft", "ArrowUp"].includes(event.key) ? -2 : ["ArrowRight", "ArrowDown"].includes(event.key) ? 2 : 0;
    if (!step) return;
    event.preventDefault();
    split = clampSplit(split + step);
  }
</script>

<div class="results">
  <RunLog lines={logs} />
  {#if mode === null}
    <p class="empty dim">Run <kbd>⌘R</kbd> starts the load and shows it here. Validate <kbd>⌘↵</kbd> runs every flow once and shows each request in the validation window.</p>
  {:else if mode === "validate"}
    <div class="split" class:stacked={layout === "stacked"} bind:this={splitHost} style:--split="{split}%">
      <div class="list">
        <ValidationList {samples} {picked} onPick={(sample, transaction) => { pickedAt = samples.indexOf(sample); restored = true; if (transaction) tab = 'metadata'; }} {onNavigate} {running} {pending} {phase} {exitCode} seconds={last?.seconds ?? seconds} {run} {autoScroll} />
      </div>
      <button class="split-divider" aria-label="Resize the result list" title="Drag to resize; arrow keys adjust" onpointerdown={dragSplit} onkeydown={keySplit}></button>
      <div class="detail">
        {#if picked && !detail}
          <h4>{picked.name}</h4>
          <p class="dim pad">Loading what was sent and received…</p>
        {:else if detail}
          <h4>{detail.name} <span class="dim">{detail.url ?? ""}</span></h4>
          {#if detail.error}<pre class="error">{detail.error}</pre>{/if}
          {#if detail.kind === 'request' && detail.rec && api && plan}
            <div class="recorded-actions">
              <button class="ghost" onclick={() => (recordedView = 'response')} title="The request and response as they were recorded">View recording</button>
              <span class="dim">id <span class="rec-id">{detail.rec}</span></span>
            </div>
          {/if}
          <div class="inspector-tabs" role="tablist" aria-label="Request inspector">
            {#each tabs as name}<button class="ghost" role="tab" id={`inspector-${name}`} aria-controls="inspector-panel" aria-selected={tab === name} tabindex={tab === name ? 0 : -1} onclick={() => tab = name} onkeydown={tabKey}>{tabNames[name]}{#if name === 'variables' && detail.variables?.some((v) => v.changed)}<span class="changed-count" title="Variables this request set or changed">{detail.variables.filter((v) => v.changed).length}</span>{/if}</button>{/each}
          </div>
          <div id="inspector-panel" role="tabpanel" aria-labelledby={`inspector-${tab}`} tabindex="0">
            {#key detail}
              {#if tab === 'metadata'}
                <div class="response-heading"><h5>Response timing</h5><strong>{ms(detail.ms)}</strong></div>
                <TimingBar segments={phases(detail)} total={detail.ms} />
                <div class="timing-legend">{#each phases(detail) as part}<span title={`${part.label}: ${part.ms.toFixed(3)} ms`}><i style:background={part.color}></i>{part.label} <b>{ms(part.ms)}</b></span>{/each}</div>
                <p class="timing-note dim">{detail.kind === 'transaction' ? 'Transaction wall time; requests below share their own time axis.' : 'Network phases are shown sequentially. Client overhead is excluded. Setup gaps and earlier exchanges are aggregated when present.'}</p>
                {#if detail.responseStats}
                  {@const stats = detail.responseStats}
              <dl class="response-stats" title="Network timing phases add up to total response time (subject to rounding). Client overhead and connection-pool queue time are excluded.">
                <div><dt>DNS</dt><dd>{timing(stats.dnsMs)}</dd></div>
                <div><dt>Connection</dt><dd>{stats.reused ? "Reused" : timing(stats.connectionMs)}</dd></div>
                <div><dt>SSL / TLS</dt><dd>{stats.reused ? "Reused" : detail.protocol === "HTTP/3" ? "Included in QUIC" : timing(stats.sslMs)}</dd></div>
                <div title={`Sending the request and waiting for the first response byte (complete headers for HTTP/2 and HTTP/3), excluding connection setup and setup gaps. Cumulative TTFB: ${ms(stats.ttfbMs)}`}><dt>Send / wait</dt><dd>{ms(stats.waitMs ?? Math.max(0, stats.ttfbMs - (stats.dnsMs ?? 0) - (stats.connectionMs ?? 0) - (stats.sslMs ?? 0) - (stats.gapMs ?? 0)))}</dd></div>
                <div><dt>Receive</dt><dd>{ms(stats.receiveMs)}</dd></div>
                <div title="Time between the measured setup phases and starting request transmission; included in response time"><dt>Setup gaps</dt><dd>{ms(stats.gapMs ?? 0)}</dd></div>
                {#if stats.priorMs}<div title="Network time spent on earlier redirect, authentication or retry exchanges"><dt>Earlier exchanges</dt><dd>{ms(stats.priorMs)}</dd></div>{/if}
                <div title="First required network operation (DNS, connection, or request send) through the last response byte; excludes client overhead"><dt>Total response</dt><dd>{ms(detail.ms)}</dd></div>
                <div title="Request preparation, before scripts, pool lookup and decoding after receiving the body. Excluded from total response time."><dt>Client overhead (excluded)</dt><dd>{timing(stats.overheadMs)}</dd></div>
                <div class="wide"><dt>Source → destination</dt><dd>{stats.source ?? "Unavailable"} → {stats.destination ?? "Unavailable"}</dd></div>
                <div class="wide"><dt>Size · {stats.compression ? "compressed / decompressed" : "received / decoded"}</dt><dd>{bytes(stats.encodedBytes)} / {bytes(stats.decodedBytes)}{#if stats.compression} · {stats.compression}{#if stats.decodedBytes !== null && stats.decodedBytes > 0} ({((stats.encodedBytes / stats.decodedBytes - 1) * 100).toFixed(1)}%){/if}{/if}</dd></div>
                <div><dt>TLS version</dt><dd>{tlsLabel(stats.tlsVersion)}</dd></div>
              </dl>
                {:else}<p class="dim">Detailed network timings are not available for this sample.</p>{/if}
              {:else if tab === 'variables'}
                {#if detail.kind === 'transaction'}<p class="dim">Variables are shown per request: select one of the transaction's requests.</p>
                {:else}<VariablesTable variables={detail.variables} />{/if}
              {:else}
                {#key tab}
                  <div class="response-heading"><h5>{detail.protocol ?? 'HTTP'} · {tab === 'request' ? detail.sent : detail.received} bytes</h5>{#if detail.kind === 'request' && detail.rec && api && plan}<button class="compare" onclick={() => (compareSide = tab === 'request' ? 'request' : 'response')} title={`The ${tab} beside the recorded ${tab}`}>Compare</button>{/if}</div>
                  <MessageBody label={tab === 'request' ? 'Request data' : 'Response data'} headers={tab === 'request' ? detail.requestHeaders : detail.responseHeaders} body={tab === 'request' ? detail.requestBody : detail.responseBody} actions={tab === 'response' ? responseActionsFor(detail, onRequestEdit) : undefined} bodyTruncated={(detail.responseStats?.decodedBytes ?? 0) > 65536} />
                {/key}
              {/if}
            {/key}
          </div>
        {:else}
          <p class="dim pad">Select a request to see what was sent and received.</p>
        {/if}
      </div>
    </div>
  {:else}
    <div class="live">
      <div class="tiles">
        <div class="tile"><span class="dim">Users</span><b>{last?.users ?? 0}</b></div>
        <div class="tile"><span class="dim">Requests</span><b>{(summary?.requests ?? last?.requests ?? 0).toLocaleString()}</b></div>
        <div class="tile"><span class="dim">Per second</span><b>{series.at(-1)?.rate ?? 0}</b></div>
        <div class="tile"><span class="dim">Average</span><b>{ms(series.at(-1)?.avg ?? 0)}</b></div>
        <div class="tile" class:bad={(summary?.errors ?? last?.errors ?? 0) > 0}><span class="dim">Failed</span><b>{(summary?.errors ?? last?.errors ?? 0).toLocaleString()}</b></div>
        <div class="tile" class:bad={Boolean(dropped)} title="Scheduled arrivals skipped because maxUsers was reached"><span class="dim">Dropped arrivals</span><b>{dropped?.toLocaleString() ?? "—"}</b></div>
        <div class="tile"><span class="dim">{running ? "Running" : "Finished"}</span><b>{(summary?.seconds ?? last?.seconds ?? 0).toFixed(0)} s</b></div>
      </div>
      <div class="charts">
        <figure>
          <figcaption class="dim">Requests per second</figcaption>
          <LiveChart points={rates} {running} kind="rate" />
        </figure>
        <figure>
          <figcaption class="dim">Average response time</figcaption>
          <LiveChart points={averages} {running} kind="time" />
        </figure>
      </div>
      <table>
        <thead>
          <tr><th>Name</th><th class="num">Count</th><th class="num">Failed</th><th class="num">Average</th><th class="num">p50</th><th class="num">p95</th><th class="num">p99</th><th class="num">Max</th></tr>
        </thead>
        <tbody>
          {#each table as row (row.kind + row.name)}
            <tr>
              <td><span class="tag">{row.kind === "transaction" ? "tx" : "req"}</span> {row.name}</td>
              <td class="num">{row.count.toLocaleString()}</td>
              <td class="num" class:bad={row.errors > 0}>{row.errors.toLocaleString()}</td>
              <td class="num">{ms(row.avgMs)}</td>
              <td class="num">{Number.isNaN(row.p50Ms) ? "…" : ms(row.p50Ms)}</td>
              <td class="num">{Number.isNaN(row.p95Ms) ? "…" : ms(row.p95Ms)}</td>
              <td class="num">{Number.isNaN(row.p99Ms) ? "…" : ms(row.p99Ms)}</td>
              <td class="num">{ms(row.maxMs)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
      {#if !running && exitCode !== undefined && exitCode !== 0}<p class="bad">Engine ended (exit {exitCode ?? "unknown"}). See the engine log for details.</p>{/if}
    </div>
  {/if}
</div>
{#if compareSide && detail?.rec && api && plan}<CompareView {api} {plan} sample={detail} side={compareSide} onClose={() => (compareSide = null)} />{/if}
{#if recordedView && detail?.rec && api && plan}<RecordedView {api} {plan} sample={detail} initial={recordedView} onClose={() => (recordedView = null)} actions={responseActionsFor(detail, onRequestEdit)} />{/if}

<style>
  .recorded-actions { display:flex; align-items:center; gap:8px; margin:0 0 8px; font-size:12px; }
  .recorded-actions button { font-size:12px; }
  .compare { font-size:12px; }
  .rec-id { font-family:var(--mono); }
  .changed-count { margin-left:6px; padding:0 5px; border-radius:999px; font-size:10px; background:color-mix(in srgb,var(--warn) 30%,transparent); }
  .inspector-tabs { display:flex; flex-wrap:wrap; gap:4px; border-bottom:1px solid var(--line); position:sticky; top:-10px; z-index:1; background:var(--panel); margin-bottom:12px; padding-top:6px; }
  .inspector-tabs button { border-radius:4px 4px 0 0; padding:9px 14px; }
  .inspector-tabs [aria-selected=true] { color:var(--accent); border-bottom:2px solid var(--accent); background:var(--raised); }
  .timing-legend { display:flex; flex-wrap:wrap; gap:10px 16px; margin-top:12px; font-size:11px; }
  .timing-legend span { display:flex; align-items:center; gap:5px; }
  .timing-legend i { width:8px; height:8px; border-radius:2px; }
  .timing-legend b { font:11px var(--mono); }
  .timing-note { font-size:11px; line-height:1.5; }
  h4 { overflow-wrap:anywhere; }

  .response-heading { display: flex; align-items: center; justify-content: space-between; gap: 8px; }

  .response-stats { display: grid; grid-template-columns: repeat(auto-fit, minmax(130px, 1fr)); gap: 8px 16px; margin: 8px 0; padding: 10px; background: var(--bg); border: 1px solid var(--line); border-radius: 6px; }
  .response-stats dt { color: var(--dim); font-size: 11px; }
  .response-stats dd { margin: 2px 0 0; font: 12px/1.5 var(--mono); overflow-wrap: anywhere; }
  .response-stats .wide { grid-column: 1 / -1; }

  .results {
    container-type: inline-size;
    display: flex;
    flex-direction: column;
    height: 100%;
    overflow: hidden;
    background: var(--panel);
  }

  .empty,
  .pad {
    padding: 14px;
  }

  .split {
    display: flex;
    height: 100%;
    min-height: 0;
  }

  .split.stacked {
    flex-direction: column;
  }

  .split > .list {
    flex: 0 0 var(--split, 52%);
    min-width: 0;
    min-height: 0;
    height: auto;
    overflow: hidden;
  }

  .split > .detail {
    flex: 1 1 0;
    min-width: 0;
    min-height: 0;
    height: auto;
  }

  .split-divider {
    flex: none;
    width: 6px;
    padding: 0;
    border: 0;
    border-radius: 0;
    background: var(--bg);
    cursor: col-resize;
    touch-action: none;
  }

  .split.stacked > .split-divider {
    width: auto;
    height: 6px;
    cursor: row-resize;
  }

  .split-divider:hover,
  .split-divider:focus-visible {
    background: var(--accent);
  }

  .list,
  .detail,
  .live {
    overflow: auto;
    height: 100%;
  }

  .bad {
    color: var(--bad);
  }

  .detail {
    padding: 10px 14px;
    user-select: text;
  }

  h4 {
    margin: 0 0 8px;
    font-size: 13px;
  }

  h4 .dim {
    font-weight: 400;
    margin-left: 6px;
  }

  h5 {
    margin: 10px 0 4px;
    font-size: 11px;
    color: var(--dim);
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.05em;
  }

  pre {
    margin: 0;
    font: 12px/1.5 var(--mono);
    white-space: pre-wrap;
    word-break: break-all;
    background: var(--bg);
    border: 1px solid var(--line);
    border-radius: 6px;
    padding: 8px 10px;
  }

  pre.error {
    color: var(--bad);
    margin: 0 0 6px;
  }

  .live {
    padding: 10px 14px;
  }

  .tiles {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(90px, 1fr));
    gap: 8px;
  }

  .tile {
    background: var(--bg);
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 6px 10px;
    display: flex;
    flex-direction: column;
  }

  .tile b {
    font-size: 18px;
    font-variant-numeric: tabular-nums;
  }

  .charts {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
    margin: 8px 0;
  }

  figure {
    margin: 0;
    background: var(--bg);
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 6px 10px;
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-variant-numeric: tabular-nums;
  }

  th {
    text-align: left;
    color: var(--dim);
    font-weight: 500;
    font-size: 11px;
    padding: 4px 8px;
    border-bottom: 1px solid var(--line);
  }

  th.num {
    text-align: right;
  }

  td {
    padding: 4px 8px;
    border-bottom: 1px solid var(--line);
  }

  .tag {
    font-size: 10px;
    color: var(--dim);
    border: 1px solid var(--line);
    border-radius: 4px;
    padding: 0 4px;
    margin-right: 4px;
  }
  @container (max-width:700px) {
    .split { flex-direction:column; }
    .split > .split-divider { width:auto; height:6px; cursor:row-resize; }
  }
</style>
