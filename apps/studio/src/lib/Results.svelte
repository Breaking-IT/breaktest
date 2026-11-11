<script lang="ts">
  // The results dock: every request of a validation run, or the live picture of a load run.
  import type { Sample, Summary, Tick } from "./backend";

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
  }: { onNavigate:(sample:Sample)=>void; pending: string[]; phase: string; mode: "validate" | "run" | null; running: boolean; samples: (Sample | { flow: string })[]; ticks: Tick[]; summary: Summary | null; logs: string[]; exitCode: number | null | undefined } = $props();

  let picked = $state<Sample | null>(null);
  let pretty = $state(false);
  const formattedBody = $derived.by(() => {
    if (!picked?.responseBody) return null;
    try { return JSON.stringify(JSON.parse(picked.responseBody), null, 2); }
    catch { return null; }
  });
  const timing = (value: number | null | undefined) => value == null ? "—" : ms(value);
  const bytes = (value: number | null) => value == null ? "Unavailable" : `${value.toLocaleString()} B`;
  const tlsLabel = (value: string | null) => value?.replace("TLSv1_", "TLS 1.") ?? "None";

  // A new run starts with nothing picked.
  $effect(() => {
    if (samples.length === 0) picked = null;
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
        {#each samples as item}
          {#if "flow" in item}
            <div class="flow">{item.flow}</div>
          {:else}
            <button class="sample ghost" class:picked={picked === item} class:nested={item.transaction !== null} onclick={() => (picked = item)} ondblclick={() => onNavigate(item)} title="Double-click to open this element in the editor">
              <span class="mark" class:bad={!item.ok}>{item.ok ? "✓" : "✕"}</span>
              <span class="status mono">{item.kind === "transaction" ? "tx" : item.status || "—"}</span>
              <span class="name">{item.name}</span>
              <span class="num dim">{ms(item.ms)}</span>
            </button>
          {/if}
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
          <!-- Each exchange as it went over the wire: the head, then the body on a tinted ground. -->
          {#if picked.requestHeaders}
            <h5>Request{picked.protocol ? ` · ${picked.protocol}` : ""} · {picked.sent} bytes</h5>
            <pre class="wire">{picked.requestHeaders.trimEnd()}{#if picked.requestBody}<span class="payload">{picked.requestBody}</span>{/if}</pre>
          {/if}
          {#if picked.responseHeaders}
            <div class="response-heading">
              <h5>Response · {picked.received} bytes · {ms(picked.ms)}</h5>
              {#if picked.responseBody}<button class="ghost" disabled={formattedBody === null} aria-pressed={pretty} onclick={() => pretty = !pretty} title={formattedBody === null ? "Pretty print requires a complete JSON body" : "Format the JSON response body"}>{pretty ? "Raw body" : "Pretty print"}</button>{/if}
            </div>
            {#if picked.responseStats}
              {@const stats = picked.responseStats}
              <dl class="response-stats" title="Stats for the displayed response. The request duration above also includes redirects and authentication retries.">
                <div><dt>DNS</dt><dd>{timing(stats.dnsMs)}</dd></div>
                <div><dt>Connection</dt><dd>{stats.reused ? "Reused" : timing(stats.connectionMs)}</dd></div>
                <div><dt>SSL / TLS</dt><dd>{stats.reused ? "Reused" : picked.protocol === "HTTP/3" ? "Included in QUIC" : timing(stats.sslMs)}</dd></div>
                <div title="From request start to the first response byte (complete response headers for HTTP/2 and HTTP/3), including connection setup"><dt>TTFB</dt><dd>{ms(stats.ttfbMs)}</dd></div>
                <div><dt>Receive</dt><dd>{ms(stats.receiveMs)}</dd></div>
                <div><dt>Total response</dt><dd>{ms(stats.totalMs)}</dd></div>
                <div class="wide"><dt>Source → destination</dt><dd>{stats.source ?? "Unavailable"} → {stats.destination ?? "Unavailable"}</dd></div>
                <div class="wide"><dt>Size · {stats.compression ? "compressed / decompressed" : "received / decoded"}</dt><dd>{bytes(stats.encodedBytes)} / {bytes(stats.decodedBytes)}{#if stats.compression} · {stats.compression}{#if stats.decodedBytes !== null && stats.decodedBytes > 0} ({((stats.encodedBytes / stats.decodedBytes - 1) * 100).toFixed(1)}%){/if}{/if}</dd></div>
                <div><dt>TLS version</dt><dd>{tlsLabel(stats.tlsVersion)}</dd></div>
              </dl>
            {/if}
            <pre class="wire">{picked.responseHeaders.trimEnd()}{#if picked.responseBody}<span class="payload">{pretty && formattedBody !== null ? formattedBody : picked.responseBody}</span>{/if}</pre>
          {/if}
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

<style>
  .response-heading { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  .response-heading button { font-size: 11px; }
  .response-stats { display: grid; grid-template-columns: repeat(auto-fit, minmax(130px, 1fr)); gap: 8px 16px; margin: 8px 0; padding: 10px; background: var(--bg); border: 1px solid var(--line); border-radius: 6px; }
  .response-stats dt { color: var(--dim); font-size: 11px; }
  .response-stats dd { margin: 2px 0 0; font: 12px/1.5 var(--mono); overflow-wrap: anywhere; }
  .response-stats .wide { grid-column: 1 / -1; }

  .results {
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
    grid-template-columns: minmax(280px, 38%) 1fr;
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
    padding: 6px 12px 2px;
    font-weight: 600;
    color: var(--dim);
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.05em;
  }

  .sample {
    width: 100%;
    border-radius: 0;
    justify-content: flex-start;
    padding: 3px 12px;
  }

  .sample.nested {
    padding-left: 26px;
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

  .status {
    width: 30px;
    color: var(--dim);
  }

  .name {
    flex: 1;
    text-align: left;
    overflow: hidden;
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

  pre.wire {
    padding: 0;
    overflow: hidden;
    line-height: 1.5;
  }

  /* The head sits on the plain ground; the body below it is tinted, so the two never blur. */
  pre.wire {
    padding: 8px 10px 0;
  }

  pre.wire:not(:has(.payload)) {
    padding-bottom: 8px;
  }

  .payload {
    display: block;
    margin: 8px -10px 0;
    padding: 8px 10px;
    background: color-mix(in srgb, var(--accent) 11%, var(--bg));
    border-top: 1px solid var(--line);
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
</style>
