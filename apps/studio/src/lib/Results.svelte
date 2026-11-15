<script lang="ts">
  // The results dock: every request of a validation run, or the live picture of a load run.
  import TimingBar from "./TimingBar.svelte";
  import MessageBody from "./MessageBody.svelte";
  import { phases, waterfalls } from "./result-timing";
  import RecordedView from "./RecordedView.svelte";
  import VariablesTable from "./VariablesTable.svelte";
  import type { Backend, Sample, Summary, Tick } from "./backend";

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
  }: { api?: Backend | null; plan?: string | null; onNavigate:(sample:Sample)=>void; pending: string[]; phase: string; mode: "validate" | "run" | null; running: boolean; samples: (Sample | { flow: string })[]; ticks: Tick[]; summary: Summary | null; logs: string[]; exitCode: number | null | undefined } = $props();

  let picked = $state<Sample | null>(null);
  let tab = $state<'request' | 'response' | 'variables' | 'metadata'>('response');
  // The recording of the picked request, shown over the results: compared with the run, or on its own.
  let recordedView = $state<'diff' | 'response' | null>(null);
  const tabNames = { request: 'Request', response: 'Response', variables: 'Variables', metadata: 'Metadata' };
  const groups = $derived(waterfalls(samples));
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

  // A new run starts with nothing picked.
  $effect(() => {
    if (samples.length === 0) { picked = null; recordedView = null; }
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

  function line(values: number[], width: number, height: number): string {
    if (values.length < 2) return "";
    const max = Math.max(...values, 1);
    return values.map((v, i) => `${((i / (values.length - 1)) * width).toFixed(1)},${(height - 2 - (v / max) * (height - 6)).toFixed(1)}`).join(" ");
  }
</script>

<div class="results">
  {#if mode === null}
    <p class="empty dim">Validate <kbd>⌘↵</kbd> runs every flow once and shows each request. Run <kbd>⌘R</kbd> starts the load.</p>
  {:else if mode === "validate"}
    <div class="split">
      <div class="list">
        {#each groups as group (group.id)}
          <section class="waterfall-group" aria-label={`${group.name} waterfall`}>
            <div class="flow">{group.flow}</div>
            <button class="group-heading ghost" class:picked={picked === group.transaction} disabled={!group.transaction} onclick={() => { if (group.transaction) { picked = group.transaction; tab = 'metadata'; } }}>
              <strong>{group.name}</strong><span class="dim">{group.requests.length} {group.requests.length === 1 ? 'request' : 'requests'} · {ms(group.transaction?.ms ?? group.span)}{group.timed ? '' : ' · not on a shared time axis'}</span>
            </button>
            {#each group.requests as item}
              <button class="sample ghost" class:picked={picked === item} onclick={() => (picked = item)} ondblclick={() => onNavigate(item)} title={`${item.name} · ${item.status ? `HTTP ${item.status} · ` : ''}${ms(item.ms)}${group.timed ? ` · Starts +${ms((item.startMs ?? group.start) - group.start)}` : ''} · Double-click to open in the editor`}>
                <span class="mark" class:bad={!item.ok}>{item.ok ? '✓' : '✕'}</span>
                <span class="name" class:bad={!item.ok}>{item.name}</span>
                <span class="waterfall-cell"><TimingBar segments={phases(item)} total={item.ms} offset={group.timed ? (item.startMs ?? group.start) - group.start : 0} scale={group.span} compact label={ms(item.ms)} /></span>
              </button>
            {/each}
          </section>
        {/each}
        {#if running}<div class="dim pad" role="status">{pending.length ? `Waiting for ${pending.length} request(s): ${pending.slice(0, 4).join(", ")}` : samples.length ? "Executing flow…" : phase} · {(last?.seconds ?? 0).toFixed(0)} s · {samples.filter(s => "kind" in s && s.kind === "request").length} completed</div>{/if}
        {#if logs.length}<details class="pad"><summary>Engine log ({logs.length})</summary><pre>{logs.slice(-30).join("\n")}</pre></details>{/if}
        {#if !running}<div class="pad">{exitCode === 0 ? "Validation finished" : `Validation ended (exit ${exitCode ?? "unknown"})`}</div>{/if}
        {#if !running && samples.length === 0}<div class="dim pad">Nothing ran. {logs.at(-1) ?? ""}</div>{/if}
      </div>
      <div class="detail">
        {#if picked}
          <h4>{picked.name} <span class="dim">{picked.url ?? ""}</span></h4>
          {#if picked.error}<pre class="error">{picked.error}</pre>{/if}
          {#if picked.kind === 'request' && picked.rec && api && plan}
            <div class="recorded-actions">
              <button onclick={() => (recordedView = 'diff')} title="Status, headers and body of the recorded response beside this run's">Compare with recording</button>
              <button class="ghost" onclick={() => (recordedView = 'response')} title="The request and response as they were recorded">View recording</button>
              <span class="dim">rec <span class="rec-id">{picked.rec}</span></span>
            </div>
          {/if}
          <div class="inspector-tabs" role="tablist" aria-label="Request inspector">
            {#each tabs as name}<button class="ghost" role="tab" id={`inspector-${name}`} aria-controls="inspector-panel" aria-selected={tab === name} tabindex={tab === name ? 0 : -1} onclick={() => tab = name} onkeydown={tabKey}>{tabNames[name]}{#if name === 'variables' && picked.variables?.some((v) => v.changed)}<span class="changed-count" title="Variables this request set or changed">{picked.variables.filter((v) => v.changed).length}</span>{/if}</button>{/each}
          </div>
          <div id="inspector-panel" role="tabpanel" aria-labelledby={`inspector-${tab}`} tabindex="0">
            {#key picked}
              {#if tab === 'metadata'}
                <div class="response-heading"><h5>Response timing</h5><strong>{ms(picked.ms)}</strong></div>
                <TimingBar segments={phases(picked)} total={picked.ms} />
                <div class="timing-legend">{#each phases(picked) as part}<span title={`${part.label}: ${part.ms.toFixed(3)} ms`}><i style:background={part.color}></i>{part.label} <b>{ms(part.ms)}</b></span>{/each}</div>
                <p class="timing-note dim">{picked.kind === 'transaction' ? 'Transaction wall time; requests below share their own time axis.' : 'Network phases are shown sequentially. Client overhead is excluded. Setup gaps and earlier exchanges are aggregated when present.'}</p>
                {#if picked.responseStats}
                  {@const stats = picked.responseStats}
              <dl class="response-stats" title="Network timing phases add up to total response time (subject to rounding). Client overhead and connection-pool queue time are excluded.">
                <div><dt>DNS</dt><dd>{timing(stats.dnsMs)}</dd></div>
                <div><dt>Connection</dt><dd>{stats.reused ? "Reused" : timing(stats.connectionMs)}</dd></div>
                <div><dt>SSL / TLS</dt><dd>{stats.reused ? "Reused" : picked.protocol === "HTTP/3" ? "Included in QUIC" : timing(stats.sslMs)}</dd></div>
                <div title={`Sending the request and waiting for the first response byte (complete headers for HTTP/2 and HTTP/3), excluding connection setup and setup gaps. Cumulative TTFB: ${ms(stats.ttfbMs)}`}><dt>Send / wait</dt><dd>{ms(stats.waitMs ?? Math.max(0, stats.ttfbMs - (stats.dnsMs ?? 0) - (stats.connectionMs ?? 0) - (stats.sslMs ?? 0) - (stats.gapMs ?? 0)))}</dd></div>
                <div><dt>Receive</dt><dd>{ms(stats.receiveMs)}</dd></div>
                <div title="Time between the measured setup phases and starting request transmission; included in response time"><dt>Setup gaps</dt><dd>{ms(stats.gapMs ?? 0)}</dd></div>
                {#if stats.priorMs}<div title="Network time spent on earlier redirect, authentication or retry exchanges"><dt>Earlier exchanges</dt><dd>{ms(stats.priorMs)}</dd></div>{/if}
                <div title="First required network operation (DNS, connection, or request send) through the last response byte; excludes client overhead"><dt>Total response</dt><dd>{ms(picked.ms)}</dd></div>
                <div title="Request preparation, before scripts, pool lookup and decoding after receiving the body. Excluded from total response time."><dt>Client overhead (excluded)</dt><dd>{timing(stats.overheadMs)}</dd></div>
                <div class="wide"><dt>Source → destination</dt><dd>{stats.source ?? "Unavailable"} → {stats.destination ?? "Unavailable"}</dd></div>
                <div class="wide"><dt>Size · {stats.compression ? "compressed / decompressed" : "received / decoded"}</dt><dd>{bytes(stats.encodedBytes)} / {bytes(stats.decodedBytes)}{#if stats.compression} · {stats.compression}{#if stats.decodedBytes !== null && stats.decodedBytes > 0} ({((stats.encodedBytes / stats.decodedBytes - 1) * 100).toFixed(1)}%){/if}{/if}</dd></div>
                <div><dt>TLS version</dt><dd>{tlsLabel(stats.tlsVersion)}</dd></div>
              </dl>
                {:else}<p class="dim">Detailed network timings are not available for this sample.</p>{/if}
              {:else if tab === 'variables'}
                {#if picked.kind === 'transaction'}<p class="dim">Variables are shown per request: select one of the transaction's requests.</p>
                {:else}<VariablesTable variables={picked.variables} />{/if}
              {:else}
                {#key tab}
                  <h5>{picked.protocol ?? 'HTTP'} · {tab === 'request' ? picked.sent : picked.received} bytes</h5>
                  <MessageBody label={tab === 'request' ? 'Request data' : 'Response data'} headers={tab === 'request' ? picked.requestHeaders : picked.responseHeaders} body={tab === 'request' ? picked.requestBody : picked.responseBody} />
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
        <div class="tile"><span class="dim">{running ? "Running" : "Finished"}</span><b>{(summary?.seconds ?? last?.seconds ?? 0).toFixed(0)} s</b></div>
      </div>
      <div class="charts">
        <figure>
          <figcaption class="dim">Requests per second</figcaption>
          <svg viewBox="0 0 400 70" preserveAspectRatio="none"><polyline points={line(series.map((s) => s.rate), 400, 70)} class="rate" /></svg>
        </figure>
        <figure>
          <figcaption class="dim">Average response time</figcaption>
          <svg viewBox="0 0 400 70" preserveAspectRatio="none"><polyline points={line(series.map((s) => s.avg), 400, 70)} class="time" /></svg>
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
      {#if !running && exitCode !== 0 && logs.length}<pre class="error">{logs.slice(-6).join("\n")}</pre>{/if}
    </div>
  {/if}
</div>
{#if recordedView && picked?.rec && api && plan}<RecordedView {api} {plan} sample={picked} initial={recordedView} onClose={() => (recordedView = null)} />{/if}

<style>
  .recorded-actions { display:flex; align-items:center; gap:8px; margin:0 0 8px; font-size:12px; }
  .recorded-actions button { font-size:12px; }
  .rec-id { font-family:var(--mono); }
  .changed-count { margin-left:6px; padding:0 5px; border-radius:999px; font-size:10px; background:color-mix(in srgb,var(--warn) 30%,transparent); }
  .sample, .group-heading { -webkit-user-select: text; user-select: text; }
  .waterfall-group { padding-bottom:4px; border-bottom:1px solid var(--line); }
  .group-heading { display:flex; justify-content:space-between; width:100%; gap:12px; padding:3px 12px; text-align:left; border-radius:0; }
  .group-heading:disabled { opacity:1; color:var(--text); }
  .group-heading span { font-size:11px; }
  .waterfall-cell { min-width:0; }
  .inspector-tabs { display:flex; flex-wrap:wrap; gap:4px; border-bottom:1px solid var(--line); position:sticky; top:-10px; z-index:1; background:var(--panel); margin-bottom:12px; padding-top:6px; }
  .inspector-tabs button { border-radius:4px 4px 0 0; padding:9px 14px; }
  .inspector-tabs [aria-selected=true] { color:var(--accent); border-bottom:2px solid var(--accent); background:var(--raised); }
  .timing-legend { display:flex; flex-wrap:wrap; gap:10px 16px; margin-top:12px; font-size:11px; }
  .timing-legend span { display:flex; align-items:center; gap:5px; }
  .timing-legend i { width:8px; height:8px; border-radius:2px; }
  .timing-legend b { font:11px var(--mono); }
  .timing-note { font-size:11px; line-height:1.5; }
  h4 { overflow-wrap:anywhere; }
  @media(max-width:900px) { .split { grid-template-columns:minmax(320px, 1fr) minmax(280px, 1fr); } }

  .response-heading { display: flex; align-items: center; justify-content: space-between; gap: 8px; }

  .response-stats { display: grid; grid-template-columns: repeat(auto-fit, minmax(130px, 1fr)); gap: 8px 16px; margin: 8px 0; padding: 10px; background: var(--bg); border: 1px solid var(--line); border-radius: 6px; }
  .response-stats dt { color: var(--dim); font-size: 11px; }
  .response-stats dd { margin: 2px 0 0; font: 12px/1.5 var(--mono); overflow-wrap: anywhere; }
  .response-stats .wide { grid-column: 1 / -1; }

  .results {
    container-type: inline-size;
    height: 100%;
    overflow: hidden;
    background: var(--panel);
  }

  .empty,
  .pad {
    padding: 14px;
  }

  .split {
    display: grid;
    grid-template-columns: minmax(450px, 52%) minmax(300px, 1fr);
    height: 100%;
  }

  .list,
  .detail,
  .live {
    overflow: auto;
    height: 100%;
  }

  .list {
    border-right: 1px solid var(--line);
  }

  .flow {
    padding: 5px 12px 0;
    font-weight: 600;
    color: var(--dim);
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.05em;
  }

  .sample {
    width: 100%;
    border-radius: 0;
    display: grid;
    grid-template-columns: 12px minmax(80px, 1fr) minmax(150px, 52%);
    gap: 8px;
    align-items: center;
    padding: 2px 12px;
    font-size: 12px;
  }



  .sample:hover {
    background: var(--raised);
    border-color: transparent;
  }

  .sample.picked {
    background: var(--select);
  }

  .mark {
    color: var(--ok);
    width: 12px;
  }

  .bad {
    color: var(--bad);
  }

  .name {
    flex: 1;
    text-align: left;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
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
    grid-template-columns: repeat(6, minmax(0, 1fr));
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

  svg {
    width: 100%;
    height: 70px;
    display: block;
  }

  polyline {
    fill: none;
    stroke-width: 1.6;
    vector-effect: non-scaling-stroke;
  }

  .rate {
    stroke: var(--accent);
  }

  .time {
    stroke: var(--warn);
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
    .split { display:flex; flex-direction:column; }
    .list { height:42%; min-height:140px; border-right:none; border-bottom:1px solid var(--line); }
    .detail { flex:1; min-height:0; height:auto; }
  }
</style>
