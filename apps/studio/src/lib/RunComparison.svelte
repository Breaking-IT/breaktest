<script lang="ts">
  import { comparisonWarnings } from "../../../../crates/bt-report/assets/compatibility.mjs";
  import TagExplorer from "./TagExplorer.svelte";
  import ReportSaved from "./ReportSaved.svelte";
  import Monitoring from "./Monitoring.svelte";
  import { formatDateTime } from "./date-time";
  import { createChartCursor } from "./chart-crosshair";
  import GraphColumns, {graphColumns} from "./GraphColumns.svelte";
  import Dropdown from "./Dropdown.svelte";
  import LiveChart from "./LiveChart.svelte";
  import ResultStatus from "./ResultStatus.svelte";
  import { formatDuration } from "./load-model";
  import { formatChartMetric, autoChartInterval, needsChartWindow, chartIntervals, intervalLabel, timingDigits } from "./live-chart";
  import { comparisonBrowserNote, comparisonGraphs, comparisonSides, refineComparisonRun } from "./run-comparison";
  import type { Backend, RunDetail, RunRecord, SummaryRow } from "./backend";
  import type { TimeRange } from "./chart-time";
  import { runNotes } from "./run-notes.svelte";
  import { graphIdFor } from "./annotation-graphs";

  const views = ["Overview","System Monitoring"] as const;
  let view = $state<typeof views[number]>("Overview");
  const viewId = $props.id();
  function viewKey(event:KeyboardEvent) {
    if (!["ArrowLeft","ArrowRight","Home","End"].includes(event.key)) return;
    event.preventDefault();
    const next = event.key === "Home" ? 0 : event.key === "End" ? 1 : 1-views.indexOf(view);
    view = views[next];
    document.getElementById(`${viewId}-tab-${next}`)?.focus();
  }

  const chartCursor = createChartCursor();
  let {api, plan, runs, onSwap, onBack}: {
    api:Backend; plan:string; runs:[RunRecord, RunRecord]; onSwap:()=>void; onBack:()=>void;
  } = $props();

  let exporting = $state(false);
  let exportError = $state("");
  let reportFile = $state<string|null>(null);
  async function exportComparison() {
    exporting = true;
    exportError = "";
    try { reportFile = await api.exportReport(plan, runs[0], runs[1]); }
    catch (error) { exportError = String(error); }
    finally { exporting = false; }
  }

  let showResources = $state(false);
  // The comparison's own notes, as enterprise keeps them: on test A, under "comparison:<B>:<graph>".
  // After a swap the notes made the other way round are on the new test B, so both are read.
  let notesError = $state("");
  const notes = [0,1].map(side => runNotes(() => ({api, plan, id:runs[side].id}), error => notesError = error,
    key => `comparison:${runs[1-side].id}:${graphIdFor(key)}`));
  const chartNotes = (key:string) => [...notes[0].for(key), ...notes[1].for(key)];
  const notesOf = (key:string, id:string) => notes[1].has(key, id) ? notes[1] : notes[0];
  let retry = $state(0);
  const cache = new Map<string, Promise<RunDetail>>();
  function detail(id: string) {
    const cached = cache.get(id);
    if (cached) return cached;
    const request = api.runDetail(plan, id).catch(error => {
      cache.delete(id);
      throw error;
    });
    cache.set(id, request);
    return request;
  }
  const recordDigits = $derived(runs.map(run => timingDigits(run.metricsPrecision ?? "milliseconds")));
  const data = $derived.by(() => {
    void retry;
    const [a, b] = runs;
    return Promise.all([
      detail(a.id).catch(error => { throw new Error(`Test A (${a.name}): ${String(error)}`); }),
      detail(b.id).catch(error => { throw new Error(`Test B (${b.name}): ${String(error)}`); }),
    ]);
  });

  let interval = $state(0);
  type DetailPair = [RunDetail, RunDetail];
  let refinement = $state.raw<{source:DetailPair; width:number; runs:DetailPair} | null>(null);
  const autoWidth = (details:DetailPair) => Math.max(...details.map(run => autoChartInterval(run.ticks)));
  $effect(() => {
    const requested = interval, project = plan, ids = runs.map(run => run.id);
    let current = true;
    data.then(async details => {
      const width = requested || autoWidth(details);
      if (!current || details.every(run => !needsChartWindow(width, run.intervalSeconds))) return;
      const refine = (index:0|1) => refineComparisonRun(details[index],width,
        end => api.historicalChart(project,ids[index],[0,end],width));
      const pair = await Promise.all([refine(0), refine(1)] as const);
      if (current) refinement = {source:details, width, runs:pair};
    }, () => {}); // The detail load error is displayed by the await block.
    return () => { current = false; };
  });
  let zooms = $state<Record<string, TimeRange>>({});
  let sharedZoom = $state<TimeRange | null>(null);
  const anyZoom = $derived(sharedZoom !== null || Object.keys(zooms).length > 0);
  function zoomAll(range: TimeRange | null) { zooms = {}; sharedZoom = range; }

  const format = new Intl.NumberFormat(undefined, { maximumFractionDigits:3 });
  const percentage = new Intl.NumberFormat(undefined, { style:"percent", maximumFractionDigits:2 });
  const value = (n: number | null | undefined) => n == null || !Number.isFinite(n) ? "—" : format.format(n);
  const date = (ms:number) => formatDateTime(ms);
  const metrics: {label:string; read:(run:RunRecord)=>number|null|undefined; timing?:boolean; display?:(n:number)=>string}[] = [
    {label:"Duration", display:formatDuration, read:run => {
      const seconds = run.seconds ?? (run.endedMs == null ? undefined : (run.endedMs - run.startedMs) / 1000);
      return seconds != null && Number.isFinite(seconds) && seconds >= 0 ? seconds : null;
    }},
    {label:"Peak virtual users", read:run => run.maxVus},
    {label:"Requests", read:run => run.totals?.requests.count},
    {label:"Failed requests", read:run => run.totals?.requests.errors},
    {label:"Request error rate", display:n=>percentage.format(n), read:run => {
      const requests = run.totals?.requests;
      return requests?.count ? requests.errors / requests.count : null;
    }},
    {label:"Average response time (ms)", timing:true, read:run => run.totals?.requests.avg},
    {label:"P95 response time (ms)", timing:true, read:run => run.totals?.requests.p95},
    {label:"P99 response time (ms)", timing:true, read:run => run.totals?.requests.p99},
  ];
  const deltaFormat = new Intl.NumberFormat(undefined,{style:"percent",maximumFractionDigits:2,signDisplay:"exceptZero"});
  function difference(a:number|null|undefined,b:number|null|undefined) {
    if (a == null || b == null || !Number.isFinite(a) || !Number.isFinite(b)) return "—";
    if (a === 0) return b === 0 ? deltaFormat.format(0) : "—";
    return deltaFormat.format((b-a)/a);
  }
  const measures = {passed:"Passed", avgMs:"Average (ms)", p50Ms:"P50 (ms)", p95Ms:"P95 (ms)", p99Ms:"P99 (ms)", maxMs:"Max (ms)", count:"Samples", errors:"Errors", perSecond:"RPS"};
  type Measure = keyof typeof measures;
  type Columns = {metrics:Measure[]; percent:boolean; absolute:boolean};
  const storageKey = "bt-series-comparison-columns";
  const available = Object.keys(measures) as Measure[];
  function readColumns():Columns {
    try {
      const saved = JSON.parse(localStorage.getItem(storageKey) ?? "null");
      if (Array.isArray(saved?.metrics) && typeof saved.percent === "boolean" && typeof saved.absolute === "boolean") {
        const metrics = [...new Set<Measure>(saved.metrics.filter((m:Measure)=>available.includes(m)))];
        if (metrics.length) return {metrics,percent:saved.percent,absolute:saved.absolute};
      }
    } catch { /* Use the default layout if preferences are unavailable. */ }
    return {metrics:["avgMs","p95Ms","passed"],percent:true,absolute:false};
  }
  let columns = $state<Columns>(readColumns());
  let draft = $state<Columns>({metrics:[],percent:true,absolute:false});
  let dialog:HTMLDialogElement;
  let saveError = $state("");
  function configure() {
    draft = {...columns,metrics:[...columns.metrics]};
    saveError = "";
    dialog.showModal();
  }
  function moveMetric(index:number,step:number) {
    const next = [...draft.metrics];
    [next[index],next[index+step]] = [next[index+step],next[index]];
    draft.metrics = next;
  }
  function saveColumns() {
    try {
      localStorage.setItem(storageKey,JSON.stringify(draft));
      columns = {...draft,metrics:[...draft.metrics]};
      dialog.close();
    } catch { saveError = "Studio could not save the column settings."; }
  }
  function reading(row:SummaryRow|undefined, measure:Measure) {
    if (!row) return undefined;
    return measure === "passed" ? row.count-row.errors : row[measure];
  }
  function cell(n:number|null|undefined,measure:Measure,digits:number) {
    if (n == null || !Number.isFinite(n)) return "—";
    return measure.endsWith("Ms") ? formatChartMetric(n,"ms",digits) : value(n);
  }
  let expanded = $state<string[]>([]);
  function pairedRows(details:RunDetail[]) {
    const pairs = new Map<string,{row:SummaryRow; sides:(SummaryRow|undefined)[]}>();
    details.forEach((detail, side) => {
      for (const row of detail.summary.rows) {
        // Messages have no timings and often the name of their request: they have a chart.
        if (row.kind === "message") continue;
        const key = JSON.stringify([row.kind,row.parent ?? null,row.name]);
        const pair = pairs.get(key) ?? {row,sides:[]};
        pair.sides[side] = row;
        pairs.set(key,pair);
      }
    });
    type Pair = {row:Pick<SummaryRow,"kind"|"name"|"parent">; sides:(SummaryRow|undefined)[]};
    const transactions = new Map<string, Pair>();
    const children = new Map<string, Pair[]>();
    const standalone:Pair[] = [];
    for (const pair of pairs.values()) {
      const {kind,name,parent} = pair.row;
      if (kind === "transaction") transactions.set(name,pair);
      else if (parent == null) standalone.push(pair);
      else {
        const requests = children.get(parent) ?? [];
        requests.push(pair);
        children.set(parent,requests);
      }
    }
    for (const name of children.keys()) {
      if (!transactions.has(name)) transactions.set(name,{row:{kind:"transaction",name},sides:[]});
    }
    return {transactions:[...transactions.values()],children,standalone};
  }
</script>

<header>
  <h1>Compare tests</h1>
  <div class="actions">
    <button onclick={exportComparison} disabled={exporting}>{exporting ? "Exporting…" : "Export HTML report…"}</button>
    <button onclick={onSwap}>Swap A and B</button>
    <button onclick={onBack}>All runs</button>
  </div>
</header>
{#if exportError}<p role="alert">{exportError}</p>{/if}
<div class="views" role="tablist" aria-label="Comparison views">
  {#each views as name, i}
    <button type="button" role="tab" id="{viewId}-tab-{i}" aria-controls="{viewId}-panel" aria-selected={view===name}
      tabindex={view===name ? 0 : -1} onclick={()=>view=name} onkeydown={viewKey}>{name}</button>
  {/each}
</div>
<div role="tabpanel" id="{viewId}-panel" aria-labelledby="{viewId}-tab-{views.indexOf(view)}">

{#snippet summary(digits:number[])}
<div class="summary">
  <table aria-label="Test A and Test B summary">
    <colgroup><col class="metric" /><col /><col /><col /></colgroup>
    <thead>
      <tr>
        <th scope="col">Metric</th>
        {#each runs as run, side}
          <th scope="col">
            <span class="side" class:second={side === 1}>{comparisonSides[side]}</span>
            <strong class="run-name">{run.name}</strong>
            <span class="dim meta">{date(run.startedMs)}{run.test && run.test !== run.name ? " · " + run.test : ""}</span>
            <ResultStatus precision={run.metricsPrecision} scriptErrors={run.scriptErrors} error={run.error} status={run.status} rules={run.thresholds} warmup={run.thresholdWarmupSeconds} limits={run.serverLimits} name={run.name} />
            {#if run.description}<span class="description">{run.description}</span>{/if}
          </th>
        {/each}
        <th scope="col" title="Percentage change from Test A to Test B">Diff (%)</th>
      </tr>
    </thead>
    <tbody>
      {#each metrics as {label, read, display, timing}}
        <tr><th scope="row">{label}</th>{#each runs as run,i}{@const n = read(run)}<td>{n == null ? "—" : timing ? formatChartMetric(n,"ms",digits[i]) : (display ?? value)(n)}</td>{/each}<td>{difference(read(runs[0]),read(runs[1]))}</td></tr>
      {/each}
    </tbody>
  </table>
</div>
{/snippet}

{#await data}
  {@render summary(recordDigits)}
  <p role="status">Loading comparison charts…</p>
{:then details}
  {@const auto = autoWidth(details)}
  {@const width = interval || auto}
  {@const refined = refinement?.source === details && refinement.width === width ? refinement.runs : null}
  {@const graphs = comparisonGraphs(refined ?? details,width)}
  {@const options = chartIntervals(Math.max(...details.map(run=>run.ticks.at(-1)?.seconds ?? 0)),Math.max(...details.map(run=>run.intervalSeconds)))}
  {@const sidesDigits = details.map((run,i) => timingDigits(run.summary.metricsPrecision ?? runs[i].metricsPrecision ?? run.ticks.at(-1)?.metricsPrecision ?? "milliseconds"))}
  {@const timingDecimals = Math.max(...sidesDigits)}
  {@const pairs = pairedRows(details)}
  {#snippet chartGrid(charts: ReturnType<typeof comparisonGraphs>["charts"])}
    <div class="charts" style:grid-template-columns={$graphColumns === "auto" ? undefined : `repeat(${$graphColumns}, minmax(0, 1fr))`}>
      {#each charts as {key, title, legendLabel, series} (title)}
        <LiveChart cpuCounts={key === "cpu" ? details.map(run => run.summary.logicalCpus) : undefined} note={key === "cpu" || key === "memory" ? comparisonBrowserNote(details) : undefined} {chartCursor} {title} {legendLabel} times={graphs.times} {series} starts={[]} reportedEnd={graphs.end} running={false}
          startMs={0} absolute={false} {timingDecimals} comparisonDigits={sidesDigits} {anyZoom} zoom={zooms[title] ?? sharedZoom}
          onZoom={range=>zooms[title]=range} onZoomAll={zoomAll} onReset={()=>zoomAll(null)}
          annotations={chartNotes(key)} onAnnotate={n=>notes[0].add(key,details[0].startMs,n,true)}
          onEditAnnotation={(id,text)=>notesOf(key,id).update(key,id,text)} onDeleteAnnotation={id=>notesOf(key,id).remove(key,id)} />
      {/each}
    </div>
  {/snippet}
  {#snippet chartSettings()}
      <GraphColumns />
      <label>Granularity <Dropdown aria-label="Comparison granularity" value={String(interval)} onchange={v=>interval=Number(v)}
        options={[{value:"0",label:`Auto (${intervalLabel(auto)})`},
          ...options.map(step=>({value:String(step),label:intervalLabel(step)}))]} /></label>
  {/snippet}
  {#if view === "System Monitoring"}
    <div class="chart-controls">
      <div class="key">
        {#each runs as run, side}
          <div><span class="side" class:second={side === 1}>{comparisonSides[side]}</span>
            <span class="about" title={run.name + " · " + date(run.startedMs) + (run.description ? " · "+run.description : "")}>{run.name} <span class="dim">· {date(run.startedMs)}{run.description ? " · "+run.description : ""}</span></span></div>
        {/each}
      </div>
      {@render chartSettings()}
    </div>
    <Monitoring {width} path={plan} ids={runs.map(r=>r.id)} ticks={(refined ?? details).map(d=>d.ticks)}/>
  {:else}
  {@render summary(sidesDigits)}
  {@const snapshots = details.map(({summary}, i) => ({test:runs[i].test, metricsPrecision:summary.metricsPrecision ?? runs[i].metricsPrecision, metadata:summary.runMetadata, scenario:summary.scenario}))}
  {@const differences = comparisonWarnings(snapshots[0], snapshots[1])}
  {#if differences.length}
    <details class="compatibility" open>
      <summary>⚠ Check comparison settings ({differences.length})</summary>
      <p>These settings differ or were unavailable. Check whether the differences were intentional before interpreting changes.</p>
      <div class="summary"><table aria-label="Comparison settings to review">
        <thead><tr><th>Setting</th><th>A · Baseline</th><th>B · Comparison</th></tr></thead>
        <tbody>{#each differences as [setting,a,b]}<tr><th scope="row">{setting}</th><td>{a}</td><td>{b}</td></tr>{/each}</tbody>
      </table></div>
    </details>
  {/if}
  {#if details.some(d=>d.summary.tagBreakdown)}
    <TagExplorer runs={details.map(d=>d.summary.tagBreakdown)} />
  {/if}
  {#if notesError}<p class="bad" role="alert">Notes: {notesError}</p>{/if}
  {#if graphs.charts.length}
    <div class="chart-controls">
      <h2>Charts <span class="dim">· Elapsed time</span></h2>
      {@render chartSettings()}
      {#if refined && graphs.width > width}<span class="dim">Showing available {intervalLabel(graphs.width)} data</span>{/if}
      {#if anyZoom}<button onclick={()=>zoomAll(null)}>Reset zoom</button>{/if}
    </div>
    {@render chartGrid(graphs.charts)}
  {:else}<p>No chart data is available for these runs.</p>{/if}
  {@const visible = [...pairs.transactions.flatMap(pair => [pair,...(expanded.includes(pair.row.name) ? pairs.children.get(pair.row.name) ?? [] : [])]),...pairs.standalone]}
  {#if visible.length}
    <div class="chart-controls"><h2>Series comparison</h2>
      <button onclick={configure}>Columns…</button>
    </div>
    <div class="summary series-table"><table aria-label="Series comparison"><thead><tr>
      <th rowspan="2" scope="col">Sample</th>
      {#each columns.metrics as m}
        <th class="group" colspan={2+Number(columns.percent)+Number(columns.absolute)}>{measures[m]}</th>
      {/each}
    </tr><tr>
      {#each columns.metrics as m}
        <th scope="col" class="start">A</th><th scope="col">B</th>
        {#if columns.percent}<th scope="col">Diff (%)</th>{/if}
        {#if columns.absolute}<th scope="col" title="Test B minus Test A in the metric’s units">Diff (abs)</th>{/if}
      {/each}
    </tr></thead><tbody>{#each visible as {row,sides}}
      <tr><th scope="row" class:child={row.parent != null && row.kind !== "transaction"}>
        {#if row.kind === "transaction" && pairs.children.has(row.name)}
          <button class="ghost toggle" aria-expanded={expanded.includes(row.name)} aria-label={"Toggle requests in "+row.name}
            onclick={()=>expanded=expanded.includes(row.name) ? expanded.filter(name=>name!==row.name) : [...expanded,row.name]}>{expanded.includes(row.name) ? "▾" : "▸"}</button>
        {/if}{row.name}</th>
        {#each columns.metrics as m}
          {@const a = reading(sides[0],m)}
          {@const b = reading(sides[1],m)}
          <td class="start">{cell(a,m,sidesDigits[0])}</td><td>{cell(b,m,sidesDigits[1])}</td>
          {#if columns.percent}<td>{difference(a,b)}</td>{/if}
          {#if columns.absolute}<td>{cell(a == null || b == null ? null : b-a,m,Math.min(...sidesDigits))}</td>{/if}
        {/each}</tr>
    {/each}</tbody></table></div>
  {/if}
  <details class="resource-comparison" bind:open={showResources}>
    <summary>Compare CPU and memory</summary>
    {#if showResources}
      {#if graphs.resourceCharts.length}
        {@render chartGrid(graphs.resourceCharts)}
      {:else}
        <p class="dim">Neither run recorded CPU or memory usage.</p>
      {/if}
    {/if}
  </details>
  {/if}
{:catch error}
  {@render summary(recordDigits)}
  <p class="bad" role="alert">Could not load the comparison charts. {error instanceof Error ? error.message : String(error)}</p>
  <button onclick={()=>retry++}>Retry</button>
{/await}
</div>

{#if reportFile}<ReportSaved {api} file={reportFile} onClose={()=>reportFile=null}/>{/if}
<dialog bind:this={dialog} aria-labelledby="comparison-columns-title">
  <h2 id="comparison-columns-title">Comparison columns</h2>
  <fieldset><legend>Metrics and display order</legend>
    {#each [...draft.metrics,...available.filter(m=>!draft.metrics.includes(m))] as m,i (m)}
      <div class="choice">
        <label><input type="checkbox" checked={draft.metrics.includes(m)} onchange={e=>draft.metrics=e.currentTarget.checked ? [...draft.metrics,m] : draft.metrics.filter(key=>key!==m)} />{measures[m]}</label>
        {#if draft.metrics.includes(m)}
          <button aria-label={"Move "+measures[m]+" up"} disabled={i===0} onclick={()=>moveMetric(i,-1)}>↑</button>
          <button aria-label={"Move "+measures[m]+" down"} disabled={i===draft.metrics.length-1} onclick={()=>moveMetric(i,1)}>↓</button>
        {/if}
      </div>
    {/each}
  </fieldset>
  <fieldset><legend>Difference columns</legend>
    <label><input type="checkbox" bind:checked={draft.percent} /> Percentage change from A</label>
    <label><input type="checkbox" bind:checked={draft.absolute} /> Absolute change (B − A)</label>
  </fieldset>
  {#if saveError}<p role="alert">{saveError}</p>{/if}
  <footer><button onclick={()=>dialog.close()}>Cancel</button><button class="primary" disabled={!draft.metrics.length} onclick={saveColumns}>Save columns</button></footer>
</dialog>

<style>
  .bad {color:var(--bad)}
  .resource-comparison {margin-top:18px;border-top:1px solid var(--line)}
  .compatibility {border-left:3px solid var(--warn,#b7791f);padding:8px 14px;margin:12px 0}
  .compatibility summary {cursor:pointer;font-weight:600}
  .compatibility p {color:var(--dim);margin:6px 0}
  .compatibility .summary {max-height:260px;overflow:auto}
  .resource-comparison summary {padding:12px 0;cursor:pointer;font-weight:600}
  header,.chart-controls {display:flex;align-items:center;justify-content:space-between;flex-wrap:wrap;gap:8px 14px}
  header {margin-bottom:6px}
  .views {display:flex;gap:2px;margin-bottom:14px;border-bottom:1px solid var(--line)}
  .views button {padding:9px 10px;border:0;border-bottom:2px solid transparent;border-radius:0;background:transparent;color:var(--dim);font-weight:600}
  .views button:hover {background:var(--raised);color:var(--text)}
  .views button[aria-selected=true] {border-bottom-color:var(--accent);color:var(--accent)}
  .views button:focus-visible {outline-offset:-3px}
  .key {display:flex;gap:6px 28px;flex:1 1 0;min-width:min(100%,480px);font-size:13px}
  .key > div {display:flex;align-items:baseline;gap:10px;min-width:0}
  .key .about {overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
  .key .side {margin:0;flex:none}
  h1 {font-size:1.45rem;margin:.4em 0}
  .actions {display:flex;gap:8px}
  .summary {overflow-x:auto;border:1px solid var(--line);border-radius:6px;background:var(--bg)}
  .series-table {max-height:320px;overflow:auto}.series-table thead {position:sticky;top:0}
  table {border-collapse:collapse;width:100%;table-layout:fixed;font-size:13px;min-width:360px}
  col {width:24%} col.metric {width:28%}
  th,td {padding:6px 12px;text-align:left;border-bottom:1px solid var(--line);overflow-wrap:anywhere}
  td,thead th:not(:first-child) {text-align:right}
  .side {margin-left:auto}
  .series-table table {table-layout:auto}
  .series-table thead th {padding-block:5px;vertical-align:middle;white-space:nowrap;text-align:right}
  .series-table thead th[rowspan] {text-align:left;min-width:15em;width:24%}
  .series-table th.group {text-align:center}
  .series-table td {white-space:nowrap}
  .group,.start {border-left:1px solid var(--line)}
  dialog {color:var(--text);background:var(--panel);border:1px solid var(--line);border-radius:8px;padding:18px;width:min(360px,90vw);max-height:88vh;overflow:auto}
  dialog::backdrop {background:#0007}
  dialog h2 {margin:0 0 12px;font-size:1.1rem}
  fieldset {margin:10px 0;border:1px solid var(--line);border-radius:5px}
  .choice,footer {display:flex;align-items:center;gap:5px}
  .choice {min-height:30px}.choice label {flex:1}
  footer {justify-content:flex-end;margin-top:14px}
  .series-table .child {padding-left:30px}
  .series-table .toggle {padding:0 5px;margin-right:3px}
  thead {background:var(--raised)} thead th {padding-block:12px;vertical-align:top}
  th[scope=row] {font-weight:500;color:var(--dim)} td {font-variant-numeric:tabular-nums}
  tr:last-child > * {border-bottom:0} thead tr:last-child > * {border-bottom:1px solid var(--line)}
  .side {display:block;width:fit-content;padding-top:4px;border-top:3px solid #3378c4;font-size:12px;color:var(--dim)}
  .side.second {border-top:3px dashed #61a5ed}
  .run-name {display:block;font-size:1rem;margin:4px 0}
  .meta,.description {display:block;font-weight:normal;margin-bottom:4px}
  .description {margin:6px 0 0;white-space:pre-wrap}
  .chart-controls {margin:18px 0 10px}
  .chart-controls h2 {margin:0 auto 0 0;font-size:1rem}
  .chart-controls h2 span {font-weight:400}
  label {display:flex;align-items:center;gap:8px}
  .charts {display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,460px),1fr));gap:6px}
</style>
