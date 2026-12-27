<script lang="ts">
  import TagExplorer from "./TagExplorer.svelte";
  import { invoke } from "@tauri-apps/api/core";
  import type { Snapshot } from "./monitoring";
  import PerfMonImport from "./PerfMonImport.svelte";
  import Monitoring from "./Monitoring.svelte";
  import GeneratorDelivery from "./GeneratorDelivery.svelte";
  import type { Generator } from "./generators.svelte";
  import LocalFind from "./LocalFind.svelte";
  import {runWarnings, runDetails} from "./run-findings";
  import ResultStatus from "./ResultStatus.svelte";
  import { failedOnlyThresholds } from "./thresholds";
  import { blockPattern } from "./block-pattern";
  import { createChartCursor } from "./chart-crosshair";
  import GraphColumns, {graphColumns} from "./GraphColumns.svelte";
  import Dropdown from "./Dropdown.svelte";
  import ChartClock from "./ChartClock.svelte";
  // The results of a run: every request of a validation (in the validation window), or the
  // live picture of a load run (in the dock).
  import { tick, untrack } from "svelte";
  import { prefersReducedMotion } from "svelte/motion";
  import { formatDuration } from "./load-model";
  import { formatDateTime } from "./date-time";
  import RunLog from "./RunLog.svelte";
  import ValidationList from "./ValidationList.svelte";
  import { clampSplit, restoredPick, sseOpening } from "./validation-state";
  import TimingBar from "./TimingBar.svelte";
  import LiveChart from "./LiveChart.svelte";
  import RawScatter from "./RawScatter.svelte";
  import { NO_RAW_SAMPLES } from "./raw-samples";
  import { ChartWindows, type WindowsState } from "./chart-windows";
  import RunErrors from "./RunErrors.svelte";
  import { errorsOfTypes, latestErrors, nothingPicked } from "./run-errors";
  import { isGeneratorChart,browserNote,formatChartMetric,runSeries,needsChartWindow,applyObservedTimings,zoomWidth,autoChartInterval,chartIntervals,intervalLabel,dashboardRequests,dashboardMessages,latestRequestValues,rangePercentiles,selectTicks,timingDigits } from "./live-chart";
  import MessageBody from "./MessageBody.svelte";
  import ScreenshotView from "./ScreenshotView.svelte";
  import ConsoleList from "./ConsoleList.svelte";
  import PageStatsView from "./PageStatsView.svelte";
  import { inspectorTabs, transactionTab as shownTransactionTab, type InspectorTab } from "./inspector-tabs";
  import { hasPageTab, transactionLongFrames, transactionStats } from "./page-stats";
  import { consoleCounts, destinationText, relatedConsole, transactionConsole } from "./browser-console";
  import { ABORTED_TEXT, phases, WaterfallBuilder } from "./result-timing";
  // The waterfall line of each timed page metric, for the inspector's legend.
  import { isBrowserAction, metricLabel } from "./live-chart";
  import { isScore, pageMetricOf, scoreText, transactionMetrics, type PageMetric } from "./page-metrics";
  import RecordedView from "./RecordedView.svelte";
  import CompareView from "./CompareView.svelte";
  import VariablesTable from "./VariablesTable.svelte";
  import type { Backend, BrowserConsoleEvent, MetricsPrecision, Sample, Summary, Tick } from "./backend";
  import { runNotes } from "./run-notes.svelte";
  import type { DashboardShown } from "./chat-view";
  import { responseActionsFor, type RequestEdit, type RequestEditResult } from "./response-actions";
  import StreamMessages from "./StreamMessages.svelte";
  import { trailKey, type Trail } from "./stream-trail";
  import { tabOf, type SearchField, type SearchQuery } from "./validation-search";

  const chartCursor = createChartCursor();
  let {
    generators, onSamplerRewrite, onAllowBrowserError, onBlockBrowserRequest, onNavigate, onScatter, onZoom, savedRun=null, liveRunId=null, runName, onNewRun, onCompare, historyHeading, historyAction, history, scatterMessage, scatterLoading = false,
    pending,
    phase,
    mode,
    running,
    samples,
    ticks, runStartMs=0, liveClockStart, workload, runPausedAt, stopping=false, finalizing=false, runPrecision, rawPoints=new Map(), runErrors=[], errorHistory=null,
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
    marks = [],
    film = [],
    filmCut = false,
    pageMetrics = [],
    consoleEntries = [],
    stats = {},
    longFrames = [],
    trails = {},
    paused = false,
    held = "",
  }: { generators?:Record<string,Generator>; savedRun?:{id:string;startMs:number}|null; liveRunId?:string|null; historyHeading?:import("svelte").Snippet; historyAction?:import("svelte").Snippet; history?:{id:string;scriptErrors?:number;error?:string;thresholds?:Summary["thresholds"];thresholdWarmupSeconds?:number;serverLimits?:import("./backend").ServerLimit[];rawCleared?:boolean;peakVus?:number;seconds?:number;loading?:boolean;status:string;intervalSeconds:number}; scatterMessage?:string; scatterLoading?:boolean; onScatter?:(key:string|null,range?:[number,number])=>void;
    /** A load run's charts were zoomed to a time range, or back to the whole run (null): seconds from the run's start, as its saved run counts them. */
    onZoom?:(range:[number,number]|null)=>void; runStartMs?:number; liveClockStart?:number; rawPoints?:Map<string,import("./raw-samples").RawSamples>; runErrors?:import("./backend").RunError[]; errorHistory?:import("./backend").ErrorHistory|null; onRequestEdit?: (edit: RequestEdit) => Promise<RequestEditResult>; api?: Backend | null; plan?: string | null; onSamplerRewrite?: (sample: Sample, pattern: string, replacement: string) => void; onAllowBrowserError?:(sample:Sample | BrowserConsoleEvent, match:"url"|"status"|"domain"|"path")=>void; onBlockBrowserRequest?:(sample:Sample | BrowserConsoleEvent, scope:"domain"|"path")=>void; onNavigate:(sample:Sample)=>void; pending: string[]; phase: string; mode: "validate" | "run" | null; running: boolean; samples: (Sample | { flow: string })[]; ticks: Tick[]; summary: Summary | null; logs: string[]; exitCode: number | null | undefined } & {
    /** Validation: the list beside the details, or above them. */
    layout?: "side" | "stacked";
    runName?: string;
    onCompare?: () => void;
    onNewRun?: () => void;
    runPrecision?: MetricsPrecision;
    runPausedAt?: number;
    /** A live run was asked to stop and is draining. */
    stopping?: boolean;
    finalizing?: boolean;
    workload?: {start:number; duration:number};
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
    /** Validation: page-load marks of browser transactions. */
    marks?: import("./result-timing").Mark[];
    /** Validation: the filmstrip's frames (`--filmstrip`), and whether the window kept no more. */
    film?: import("./filmstrip").FilmFrame[]; filmCut?: boolean;
    /** Validation: page metrics of browser transactions (FCP, LCP, CLS, INP, …). */
    pageMetrics?: PageMetric[];
    /** Validation: the browser console of browser flows. */
    consoleEntries?: import("./backend").BrowserConsoleEvent[]; trails?: Record<string, Trail>;
    /** Validation: what browser transactions cost the browser (by transaction id), and the long frames of their pages. */
    stats?: Record<string, import("./backend").BrowserStatsEvent>; longFrames?: import("./backend").BrowserLongFrameEvent[];
    /** Validation: paused by hand, and where its flow holds. */
    paused?: boolean;
    held?: string;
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
  const connection = $derived(sseOpening(samples, detail?.sseSource));
  const opening = $derived(connection && details ? details.get(connection.row, connection.index) : connection?.row);
  // Details that are not there are asked for, and again while they do not come.
  $effect(() => {
    if (!picked || !details) return;
    const missing = detail ? (opening ? null : connection) : { row: picked, index: pickedAt };
    if (!missing) return;
    const source = details, { row, index: at } = missing;
    untrack(() => source.want(row, at));
    const again = setInterval(() => source.want(row, at), 2000);
    return () => clearInterval(again);
  });
  const savedTab = localStorage.getItem("bt-sampler-tab");
  let samplerTab = $state<InspectorTab>(savedTab === "request" || savedTab === "variables" || savedTab === "metadata" ? savedTab : "response");
  /** The tab chosen for transactions; none chosen: a screenshot first, else the timing. */
  let transactionTab = $state<InspectorTab | null>(null);
  // A browser transaction with a screenshot shows it instead of the request and response,
  // which a transaction has none of. Its light row (detached window) says it has one. Its
  // console and its page (metrics, stats, blocked requests; see `inspectorTabs`) are tabs when
  // there is something in them.
  const hasShot = $derived(picked?.kind === "transaction" && (!!picked.screenshot || (picked as { shot?: boolean }).shot === true));
  const txConsole = $derived(picked?.kind === "transaction" ? transactionConsole(consoleEntries, picked.transactionId) : []);
  const txCounts = $derived(consoleCounts(txConsole));
  const txStats = $derived(picked?.kind === "transaction" ? transactionStats(stats, picked.transactionId) : null);
  const txFrames = $derived(picked?.kind === "transaction" ? transactionLongFrames(longFrames, picked.transactionId) : []);
  const txMetrics = $derived(picked?.kind === "transaction" ? transactionMetrics(pageMetrics, picked.transactionId ?? undefined) : []);
  const txFiltered = $derived(picked?.kind === "transaction" ? picked.filtered ?? [] : []);
  const hasPage = $derived(hasPageTab({ stats: txStats, frames: txFrames.length, metrics: txMetrics.length, filtered: txFiltered.length }));
  // A WebSocket's handshake, or an event stream's request, has what the socket carried as its messages.
  const trail = $derived(detail?.kind === "request" && detail.requestId ? trails[trailKey(detail.flowId, detail.requestId)] ?? null : null);
  const tabs = $derived(inspectorTabs({ transaction: picked?.kind === "transaction", shot: hasShot, page: hasPage, console: txConsole.length > 0, trail: !!trail }));
  // The requests of the picked transaction, as the waterfall groups them; grouped only while
  // the Page tab shows them.
  const waterfall = new WaterfallBuilder();
  const txRequests = $derived.by((): Sample[] => {
    if (tab !== 'page' || picked?.kind !== "transaction" || picked.transactionId == null) return [];
    const id = picked.transactionId;
    return waterfall.sync(samples).find((group) => group.transactionId === id)?.requests ?? [];
  });
  // A failed request of the browser: the console lines that explain it, beside its error.
  const related = $derived(detail?.kind === "request" && detail.resourceType && !detail.ok ? relatedConsole(consoleEntries, detail) : []);
  const tab = $derived.by((): InspectorTab => {
    if (picked?.kind !== "transaction") return samplerTab === 'messages' && !trail ? 'response' : samplerTab;
    return shownTransactionTab(tabs, transactionTab, hasShot);
  });
  function selectTab(next:InspectorTab) {
    if (picked?.kind === "transaction") transactionTab = next;
    else { samplerTab = next; if (next !== 'messages') localStorage.setItem("bt-sampler-tab", next); }
  }
  // The recording of the picked request, shown over the results: on its own, or compared with the request or response of the run.
  let recordedView = $state<'response' | null>(null);
  let compareSide = $state<'request' | 'response' | null>(null);
  const tabNames = { request: 'Request', response: 'Response', messages: 'Messages', variables: 'Variables', metadata: 'Metadata', screenshot: 'Screenshot', page: 'Page', console: 'Console' };
  function tabKey(event: KeyboardEvent) {
    const index = tabs.indexOf(tab);
    const next = event.key === 'ArrowRight' ? (index + 1) % tabs.length : event.key === 'ArrowLeft' ? (index + tabs.length - 1) % tabs.length : event.key === 'Home' ? 0 : event.key === 'End' ? tabs.length - 1 : -1;
    if (next < 0) return;
    event.preventDefault(); selectTab(tabs[next]);
    (event.currentTarget as HTMLElement).parentElement?.querySelectorAll<HTMLButtonElement>('[role=tab]')[next]?.focus();
  }
  const timing = (value: number | null | undefined) => value == null ? "—" : ms(value);
  // Why a browser response has no compressed size (`bodyOnWire` in browser-capture.js).
  const UNKNOWN_ENCODED = "Chromium does not report the compressed size of an HTTP/2 or HTTP/3 response while the flow's block patterns intercept requests, and this response has no Content-Length";
  // Then the response as transferred bounds it: the body and its compressed HTTP/2 or HTTP/3
  // headers, which Chromium does not tell apart.
  const BOUND_ENCODED = "At most the response's transfer size: while the flow's block patterns intercept requests, Chromium counts an HTTP/2 or HTTP/3 response's body together with its compressed headers (usually some tens of bytes on a reused connection) and does not tell them apart, and this response has no Content-Length";
  const encodedShown = (encoded: number | null, received: number) => encoded ?? (received > 0 ? received : null);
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

  const precision = $derived(summary?.metricsPrecision ?? ticks.at(-1)?.metricsPrecision ?? runPrecision ?? "milliseconds");
  const timingDecimals = $derived(timingDigits(precision));
  const metricValue = (value:number|null) => Number.isFinite(value) ? formatChartMetric(value, "ms", timingDecimals) : "—";
  // A row's value: a score (CLS, held times 1000) as the score, else milliseconds.
  const rowValue = (row:{kind:string;name:string}, value:number|null) => isScore(row.kind, row.name) ? scoreText(value ?? NaN) : metricValue(value);
  const failurePercent = new Intl.NumberFormat(undefined, { style: "percent", maximumFractionDigits: 2 });
  const timestamp = (at: number) => formatDateTime(at, { precise: true, zone: true });
  const ms = (value: number) => !Number.isFinite(value) ? "…" : (value >= 1000 ? `${(value / 1000).toFixed(2)} s` : value >= 10 ? `${value.toFixed(0)} ms` : `${value.toFixed(1)} ms`);

  // Running totals per name while the run is going; the engine's own summary once it ends.
  type MetricRow = Omit<import("./backend").SummaryRow,"reasons"|"perSecond"> & {parent:string|null};
  const resultId=$derived(history?.id ?? savedRun?.id);
  // The live clock starts at the first metric. DB windows use bundle origin.
  const resultOffset=$derived(!history && savedRun ? (runStartMs-savedRun.startMs)/1000 : 0);
  const storedRange=(range:TimeRange):TimeRange=>[range[0]+resultOffset,range[1]+resultOffset];
  // Notes pinned to graphs, kept with the run in the project. A live run takes them from the
  // moment the engine has created its stored run.
  const notesRunId=$derived(resultId ?? liveRunId ?? undefined);
  let hasMonitoring = $state(false);
  let monitoringError = $state("");
  let imported = $state({stream:""});
  $effect(() => {
    const id = notesRunId, path = plan;
    hasMonitoring = false;
    monitoringError = "";
    if (mode !== "run" || running || !path || !id) return;
    let current = true;
    invoke<Snapshot | null>("monitoring_read", {path, id, streams: []}).then(snapshot => {
      if (current) hasMonitoring = !!(snapshot?.data.catalog?.length || snapshot?.data.events?.length);
    }).catch(error => { if (current) monitoringError = String(error); });
    return () => { current = false; };
  });
  const dashboardId = $props.id();
  const allDashboards = ["Live Metrics", "Load Generators", "System Monitoring"] as const;
  type Dashboard = typeof allDashboards[number];
  const dashboards = $derived(running || hasMonitoring ? allDashboards : allDashboards.slice(0,2));
  let selectedDashboard = $state<Dashboard>("Live Metrics");
  function dashboardKey(event: KeyboardEvent, index: number) {
    const n = dashboards.length;
    const next = event.key === "ArrowRight" ? (index+1)%n : event.key === "ArrowLeft" ? (index+n-1)%n :
      event.key === "Home" ? 0 : event.key === "End" ? n-1 : -1;
    if (next < 0) return;
    event.preventDefault();
    selectedDashboard = dashboards[next];
    document.getElementById(dashboardId+"-tab-"+next)?.focus();
  }
  const tabbed = $derived(mode === "run");
  const activeDashboard = $derived(dashboards.includes(selectedDashboard) ? selectedDashboard : "Live Metrics");
  const showGenerators = $derived(tabbed && activeDashboard === "Load Generators");
  const showMonitoring = $derived(tabbed && activeDashboard === "System Monitoring");
  const panelId = dashboardId + "-panel";
  const activeTabId = $derived(dashboardId + "-tab-" + dashboards.indexOf(activeDashboard));
  let noteError = $state("");
  const notes=runNotes(()=>api && plan && notesRunId ? {api,plan,id:notesRunId} : null, error=>noteError=error);
  let windowRows = $state.raw<MetricRow[]|null>(null);
  let windowError = $state("");
  $effect(()=>{
    const range=sharedZoom;
    windowRows=null; windowError="";
    if (!range || !resultId || !api || !plan) return;
    let current=true;
    api.historicalWindow(plan,resultId,storedRange(range)).then(rows=>{
      if(current) windowRows=rows.map(r=>({...r,parent:r.parent ?? null}));
    }).catch(error=>{if(current)windowError=String(error);});
    return ()=>{current=false;};
  });
  const table = $derived.by(():MetricRow[] => {
    if (sharedZoom && resultId && windowRows) return windowRows;
    const timings = summary?.rows.filter(row => row.kind !== "message");
    if (!sharedZoom && timings?.length && timings.every(row => row.parent !== undefined && row.minMs != null)) {
      return timings.map(row => ({ ...row, parent: row.parent ?? null }));
    }

    const totals = new Map<string, Omit<MetricRow, "avgMs"> & { time: number }>();
    const histogram = new Map<string, Map<number, number>>();
    for (const tick of sharedZoom ? selectTicks(ticks, sharedZoom).ticks : ticks) {
      for (const row of tick.rows) {
        if (row.kind === "message") continue;
        const key = JSON.stringify([row.parent ?? null,row.kind,row.name]);
        const entry = totals.get(key) ?? { parent:row.parent ?? null, kind: row.kind, name: row.name, count: 0, errors: 0, time: 0, maxMs: 0, p50Ms: NaN, p95Ms: NaN, p99Ms: NaN };
        entry.count += row.count;
        entry.errors += row.errors;
        entry.time += row.avgMs * row.count;
        if (row.count) entry.minMs = Math.min(entry.minMs ?? Infinity, row.minMs ?? NaN);
        entry.maxMs = Math.max(entry.maxMs, row.maxMs);
        entry.p50Ms = row.p50Ms ?? entry.p50Ms;
        entry.p95Ms = row.p95Ms ?? entry.p95Ms;
        entry.p99Ms = row.p99Ms ?? entry.p99Ms;
        totals.set(key, entry);
        if (sharedZoom && row.latencyBins) {
          const bins = histogram.get(key) ?? new Map<number, number>();
          for (const [ms, count] of row.latencyBins) bins.set(ms, (bins.get(ms) ?? 0) + count);
          histogram.set(key, bins);
        }
      }
    }
    const live = [...totals].map(([key, t]) => ({
      ...t, avgMs: t.count ? t.time / t.count : 0,
      ...(sharedZoom ? rangePercentiles(histogram.get(key) ?? new Map(), t.count - t.errors) : {}),
    }));
    if (sharedZoom || !timings?.length) return live;
    return timings.flatMap<MetricRow>(row => {
      if (row.parent !== undefined) {
        const tickRow = totals.get(JSON.stringify([row.parent,row.kind,row.name]));
        return [{...row, minMs: row.minMs ?? (tickRow?.count === row.count ? tickRow.minMs : undefined), parent: row.parent}];
      }
      // Older engines report one summary per name, so only use it when the name is unambiguous.
      const parts = live.filter(t=>t.kind===row.kind && t.name===row.name);
      return parts.length > 1 ? parts : [{...row,minMs:row.minMs ?? (parts[0]?.count === row.count ? parts[0].minMs : undefined),parent:parts[0]?.parent ?? null}];
    });
  });
  let expanded = $state<string[]>([]);
  const children = $derived.by(()=>{
    const groups = new Map<string,typeof table>();
    for(const row of table) if(row.kind!=="transaction" && row.parent!=null){
      const rows=groups.get(row.parent) ?? []; rows.push(row); groups.set(row.parent, rows);
    }
    return groups;
  });
  const tableRows = $derived.by(()=>{
    const parents = table.filter(r=>r.kind==="transaction");
    // Requests can finish in a tick before their enclosing transaction finishes.
    for(const name of children.keys()) if(!parents.some(r=>r.name===name)) parents.push({kind:"transaction",name,parent:null,count:0,errors:0,avgMs:NaN,p50Ms:NaN,p95Ms:NaN,p99Ms:NaN,maxMs:NaN});
    return [...parents.flatMap(row=>[row,...(expanded.includes(row.name) ? children.get(row.name) ?? [] : [])]), ...table.filter(r=>r.kind!=="transaction" && r.parent==null)];
  });

  const last = $derived(ticks.at(-1));
  const warnings = $derived(mode === "run" ? runWarnings(ticks, summary, history?.status) : []);
  const metadataRows = $derived(runDetails(summary));
  type TimeRange=import("./chart-time").TimeRange;
  let absolute=$state(localStorage.getItem("bt-chart-clock")==="absolute");
  function changeClock(value:boolean){absolute=value;localStorage.setItem("bt-chart-clock",value?"absolute":"relative");}
  let zooms=$state<Record<string,TimeRange>>({});
  let sharedZoom=$state<TimeRange|null>(null);
  const anyZoom=$derived(sharedZoom!==null || Object.keys(zooms).length>0);
  function zoomAll(range:TimeRange|null){zooms={};sharedZoom=range;}
  $effect(()=>{const range=sharedZoom && storedRange(sharedZoom);untrack(()=>onZoom?.(range));});
  const errorRange = $derived<[number,number]|null>(sharedZoom && [
    Math.ceil(runStartMs + sharedZoom[0]*1000), Math.ceil(runStartMs + sharedZoom[1]*1000)
  ]);
  // The series picked in the errors chart's legend (null: all): the error list shows only
  // errors of these types.
  let errorTypes = $state.raw<string[]|null>(null);
  let storedErrors = $state.raw<import("./backend").RunError[]|null>(null);
  let errorQueryMessage = $state("");
  // If the counter arrived without rows, also query the local store. Its
  // provisional reply is refreshed as the writer commits the selected period.
  const missingErrors = $derived(!history && !runErrors.length && (summary?.errors ?? last?.errors ?? 0) > 0);
  // Match a history reply to the current zoom and selected error types.
  let liveQuery = $state.raw<{range:[number,number];types:string[]}|null>(null);
  $effect(() => {
    storedErrors = null;
    errorQueryMessage = "";
    liveQuery = null;
    const types = errorTypes;
    // No series picked shows no errors; the store and the engine read an empty list of types
    // as all of them, so they are not asked.
    if (nothingPicked(types) || (!sharedZoom && !types && !missingErrors) || !api || !plan) return;
    let current = true;
    const backend = api;
    const failed = (error:unknown) => { if (current) errorQueryMessage = String(error); };
    if (resultId) {
      // A saved run's list holds its latest 20: a rare type is asked of the store.
      backend.historicalErrors(plan, resultId, sharedZoom ? storedRange(sharedZoom) : [0, 1e9], types).then(rows => {
        if (current) storedErrors = rows;
      }).catch(failed);
    } else if (running) {
      const range = errorRange ?? [runStartMs, Date.now()] as [number,number];
      liveQuery = {range, types:types ?? []};
      backend.errorRange(range, types).catch(failed);
      return () => { current = false; void backend.errorRange(null).catch(() => {}); };
    }
    return () => { current = false; };
  });
  const liveErrorWindow = $derived(!resultId && liveQuery && errorHistory?.range[0] === liveQuery.range[0]
    && errorHistory.range[1] === liveQuery.range[1] && (errorHistory.types ?? []).join("\n") === liveQuery.types.join("\n") ? errorHistory : null);
  const visibleErrors = $derived.by(() => {
    if (nothingPicked(errorTypes)) return [];
    if (history && storedErrors) return storedErrors;
    const typed = errorsOfTypes(runErrors, errorTypes);
    const recent = errorRange ? typed.filter(e => e.endMs >= errorRange[0] && e.endMs < errorRange[1]) : typed;
    const queried = storedErrors ?? liveErrorWindow?.errors;
    return queried ? latestErrors(recent, queried) : recent;
  });
  let errorSection=$state<HTMLElement>();
  let errorList=$state<ReturnType<typeof RunErrors>>();
  function showErrors() {
    errorSection?.focus({preventScroll:true});
    errorSection?.scrollIntoView({block:"start"});
  }
  export function showEvidence(target: import("./chat-ux").RunEvidence) {
    if (target.kind === "errors") {
      showErrors();
      if (target.name && !errorList?.showLatest(target.name)) {
        throw new Error("No matching error in the latest errors for this view.");
      }
      return;
    }
    const matches = table.filter(row => row.kind === "transaction" && row.name === target.name);
    if (matches.length !== 1) throw new Error("Could not identify a unique transaction in this view.");
    selectedSeries = matches[0];
  }
  let granularity = $state(0);
  let selectedSeries = $state.raw<MetricRow|null>(null);
  const metricKey=(r:MetricRow & { seriesName?: string })=>JSON.stringify([r.kind,r.seriesName ?? r.name,r.parent]);
  const rawKey=$derived(selectedSeries ? metricKey(selectedSeries) : null);
  $effect(() => {
    if (history || savedRun || !running || !rawKey || !onScatter) return;
    const select = onScatter, key = rawKey;
    untrack(() => select(key));
    return () => select(null);
  });
  $effect(() => {
    if ((!history && !savedRun) || !onScatter) return;
    const select = onScatter, key = rawKey;
    const range = key ? zooms[key] ?? sharedZoom ?? undefined : undefined;
    untrack(() => select(key, range));
  });
  const rawRow = $derived.by(() => {
    if (!selectedSeries) return null;
    const row = table.find(r => metricKey(r) === rawKey) ?? selectedSeries;
    // Keep the source location in the sample and zoom keys even when labels coincide.
    return { ...row, seriesName: row.name, name: metricLabel(row.kind, row.name) };
  });

  const messages = $derived(dashboardMessages(ticks, summary));
  const requestCount = $derived(dashboardRequests(ticks, summary));
  const latestValues = $derived(latestRequestValues(ticks));
  const historyInterval = $derived(history?.intervalSeconds ?? 1);
  const overviewEnd = $derived(ticks.at(-1)?.seconds ?? 0);
  const autoWidth = $derived(autoChartInterval(ticks));
  const overviewWidth = $derived(granularity || autoWidth);
  const overviewRange = $derived<TimeRange | null>(history && overviewEnd > 0 && needsChartWindow(overviewWidth,historyInterval) ? [0,overviewEnd] : null);
  const intervals = $derived(chartIntervals(overviewEnd,historyInterval));
  const clockStart = $derived(running && !last?.finished && !summary ? liveClockStart : undefined);
  let elapsed = $state(0);
  $effect.pre(() => {
    const start = clockStart;
    if (start === undefined) return;
    const advance = () => { elapsed = Math.max(0,(performance.now()-start)/1000); };
    advance();
    if (prefersReducedMotion.current) {
      const timer = setInterval(advance, 250);
      return () => clearInterval(timer);
    }
    let frame: number;
    function draw() { advance(); frame = requestAnimationFrame(draw); }
    frame = requestAnimationFrame(draw);
    // The system may hold back frames of a window that is not in front.
    const timer = setInterval(advance, 1000);
    return () => { cancelAnimationFrame(frame); clearInterval(timer); };
  });
  const liveSeconds = $derived(clockStart === undefined ? undefined : elapsed);
  const displayedSeconds = $derived(liveSeconds !== undefined ? Math.floor(liveSeconds) :
    (liveClockStart !== undefined ? last?.seconds : summary?.seconds) ?? last?.seconds ?? history?.seconds ?? 0);
  /** What the dashboard of a load run shows now, for the chat (chat-view.ts): the tiles, the
   * table and the errors as listed, of the zoomed range when there is one. */
  export function shown(): DashboardShown {
    return {
      range: sharedZoom, offset: resultOffset, seconds: displayedSeconds,
      users: history ? null : last?.users ?? 0, peakUsers: history?.peakVus ?? null,
      requests: requestCount, errors: summary?.errors ?? last?.errors ?? 0,
      rows: table, ticks, errorList: visibleErrors, errorTypes, summary,
    };
  }
  let workloadElapsed = $state(0);
  const liveWorkload = $derived(running && !summary && !last?.finished ? workload : undefined);
  $effect(() => {
    const schedule = liveWorkload;
    if (!schedule) return;
    const held = runPausedAt;
    const update = () => { workloadElapsed = Math.min(schedule.duration, Math.max(0,((held ?? performance.now())-schedule.start)/1000)); };
    update();
    if (held !== undefined) return;
    const timer = setInterval(update,250);
    return () => clearInterval(timer);
  });
  const graphs = $derived(runSeries(ticks,overviewRange ? historyInterval : overviewWidth,precision,0,historyInterval,
    {alreadyBucketed:!!history && (overviewRange !== null || overviewWidth === historyInterval), measuredIntervals:!!history, rateSeconds:summary?.rateSeconds}));
  type WindowChart = Awaited<ReturnType<Backend["historicalChart"]>>;
  let chartState = $state.raw<WindowsState<WindowChart>>({windows:{},pending:new Set(),error:""});
  const chartRequests = new ChartWindows<WindowChart>(state => chartState = state);
  const chartWindows = $derived(chartState.windows);
  const chartError = $derived(chartState.error);
  const windowWidth = (range:TimeRange) => range === overviewRange ? overviewWidth : granularity || zoomWidth(range,!history?.rawCleared);
  const rangeKey = (range:TimeRange,width:number) => JSON.stringify([plan,resultId,resultOffset,range,width]);
  $effect(()=>{
    const backend=api, path=plan, id=resultId, offset=resultOffset;
    const ranges=Object.entries(zooms).filter(([key])=>!key.startsWith("[")).map(([,range])=>range);
    if(sharedZoom) ranges.push(sharedZoom);
    if(overviewRange && !sharedZoom) ranges.push(overviewRange);
    const wanted=new Map<string,()=>Promise<WindowChart>>();
    for(const range of ranges) {
      const width=windowWidth(range);
      if(!backend || !path || !id || !needsChartWindow(width,historyInterval)) continue;
      wanted.set(rangeKey(range,width),()=>backend.historicalChart(path,id,storedRange(range),width).then(data=>{
        if(!offset) return data;
        return {...data,start:data.start-offset,ticks:data.ticks.map(t=>({...t,seconds:t.seconds-offset})),
          observed:data.observed?.map(([kind,name,points])=>[kind,name,points.map(([at,ms])=>[at-offset,ms])] as [string,string,[number,number][]])};
      }));
    }
    untrack(()=>chartRequests.show(wanted));
  });
  /** What a chart of `range` says while its window is still being read from the store. */
  function windowLoading(range: TimeRange | null) {
    if (!range) return undefined;
    const width = windowWidth(range);
    if (!chartState.pending.has(rangeKey(range, width))) return undefined;
    return width < 1 ? "Loading raw samples…" : `Loading ${intervalLabel(width)} intervals…`;
  }
  function graphsInRange(range: TimeRange, width = windowWidth(range)) {
    const data=chartWindows[rangeKey(range,width)];
    if(data) {
      const view=runSeries(data.ticks,data.width,precision,data.start,data.width,{alreadyBucketed:true,rateSeconds:range === overviewRange ? summary?.rateSeconds : undefined});
      applyObservedTimings(view, data.observed ?? []);
      return view;
    }
    if (range === overviewRange) return graphs;
    const selected = selectTicks(ticks, range);
    const useStored = !!history && (width === historyInterval || needsChartWindow(width,historyInterval));
    return runSeries(selected.ticks,useStored ? historyInterval : Math.max(historyInterval,width),precision,selected.start,historyInterval,
      {alreadyBucketed:useStored,measuredIntervals:!!history});
  }
  const sharedGraphs = $derived(sharedZoom ? graphsInRange(sharedZoom) : overviewRange ? graphsInRange(overviewRange,overviewWidth) : null);

  // The validation window moves between the Studio window and a window of its own: the
  // selection goes with it, as the request's place in `samples`.
  export function pickedIndex(): number {
    return picked ? pickedAt : -1;
  }
  /** Selects the result at `index` of `samples`, as a click on it does. */
  export function pick(index: number) {
    if (index < 0 || index >= samples.length) return;
    pickedAt = index;
    restored = true;
  }
  let list = $state<ValidationList>();
  /** A search's text to show in the body of the request or response it was found in. */
  let bodyFind = $state.raw<{ query: SearchQuery; side: "request" | "response"; field: SearchField; seq: number } | null>(null);
  let findSeq = 0;
  /** Selects the result at `index`, in view in the list, on the tab that shows `field`, with
   * the hits of `query` marked there. */
  export function reveal(index: number, field: SearchField, query: SearchQuery) {
    const item = samples[index];
    if (!item || "flow" in item) return;
    pick(index);
    const side = tabOf(field);
    if (item.kind !== "transaction" && field !== "name" && field !== "url") selectTab(side);
    bodyFind = { query, side, field, seq: ++findSeq };
    void list?.reveal(item);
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
  import SamplerRewriteDialog from "./SamplerRewriteDialog.svelte";
  let rewrite = $state.raw<{ row: Sample; run: number } | null>(null);
  export function reviewSamplerRewrite(index: number) {
    const row = samples[index];
    if (row && !("flow" in row) && row.kind === "request") rewrite = { row, run };
  }
  let menu = $state.raw<{ row: Sample | BrowserConsoleEvent; x: number; y: number; run: number } | null>(null);
  function openMenu(event: MouseEvent, row: Sample | BrowserConsoleEvent) {
    if (!onAllowBrowserError || (row.type === "browserConsole" && (row.source !== "network" || !row.url))) return;
    event.preventDefault();
    const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
    menu = { row, run, x: Math.max(0, Math.min(event.clientX || rect.left, window.innerWidth - 254)),
      y: Math.max(0, Math.min(event.clientY || rect.bottom, window.innerHeight - 200)) };
    void tick().then(() => document.querySelector<HTMLButtonElement>(".allow-menu button")?.focus());
  }
  function allow(match: "url" | "status" | "domain" | "path") {
    if (menu && menu.run === run) onAllowBrowserError?.(menu.row, match);
    menu = null;
  }
  function block(scope: "domain" | "path") {
    if (menu && menu.run === run) onBlockBrowserRequest?.(menu.row, scope);
    menu = null;
  }
  /** The patterns "Block …" would add, for the menu's labels; none for a request already blocked. */
  const blockTargets = $derived.by(() => {
    const row = menu?.row;
    if (!onBlockBrowserRequest || !row?.url || (row.type === "sample" && !row.resourceType)) return null;
    if (row.type === "sample" && row.error?.includes("browser.block")) return null;
    const domain = blockPattern(row.url, "domain"), path = blockPattern(row.url, "path");
    return domain ? { domain, path } : null;
  });

  function menuKey(event: KeyboardEvent) {
    if (menu && event.key === "Escape") { event.stopPropagation(); menu = null; }
  }
</script>
<svelte:window onkeydown={menuKey} />

{#snippet openingRequest(sample: Sample)}
  {#if sample.sseSource != null && opening}
    {@const head = opening.requestHeaders ?? ""}
    {@const method = head.replace(/^:method: /, "").split(/\s+/, 1)[0]}
    {#key opening}
      <details class="opening-request">
        <summary>Opening request · <strong>{method}</strong> {opening.url}</summary>
        <MessageBody label="Opening request" headers={opening.requestHeaders} body={opening.requestBody}
          bodyTruncated={!!opening.requestBodyTruncated} />
      </details>
    {/key}
  {:else if sample.sseSource != null && connection}
    <p class="dim">Loading opening request…</p>
  {:else if sample.protocol === "SSE" && sample.kind === "custom" && sample.url}
    <p class="dim">{sample.url}</p>
  {/if}
{/snippet}

<div class="results">
  <div class="run-toolbar" class:tabbed class:liveToolbar={tabbed && running}>
    {@render historyHeading?.()}
    {#if tabbed && running}
      {@const status = stopping && !finalizing ? "Stopping" : phase || (runPausedAt !== undefined ? "Paused" : "Running")}
      <div class="run-identity">
        {#if runName}<h2 title={runName}>{runName}</h2>{/if}
        <span class="run-stage" title={status}>{status}</span>
      </div>
    {:else if runName}<h2 title={runName}>{runName}</h2>{/if}
    {#if tabbed}
      <div class="dashboard-tabs" role="tablist" aria-label="Run views">
        {#each dashboards as name, i}
          <button type="button" role="tab" id={dashboardId+"-tab-"+i} aria-controls={panelId}
            aria-selected={activeDashboard===name} tabindex={activeDashboard===name ? 0 : -1}
            onclick={()=>selectedDashboard=name} onkeydown={e=>dashboardKey(e,i)}>{name}</button>
        {/each}
      </div>
    {/if}
    {#if mode==="run"}<div class="chart-controls">
      {#if history || (!running && (summary || exitCode != null))}<ResultStatus {precision} status={history?.status ?? (exitCode ? "failed" : undefined)} rules={summary?.thresholds ?? history?.thresholds} warmup={summary?.thresholdWarmupSeconds ?? history?.thresholdWarmupSeconds} limits={summary?.serverLimits ?? history?.serverLimits} scriptErrors={history?.scriptErrors ?? summary?.scriptErrors} error={history?.error ?? summary?.failure ?? summary?.written?.error ?? summary?.csv?.error} name={runName} showLabel />{/if}
      {#if !running && plan && notesRunId && (!hasMonitoring || showMonitoring)}
        <PerfMonImport path={plan} runId={notesRunId} onImported={stream=>{
          imported = {stream};
          hasMonitoring = true;
          monitoringError = "";
          selectedDashboard = "System Monitoring";
        }}/>
      {/if}
      {#if onCompare}<button onclick={onCompare}>Compare</button>{/if}
      {#if onNewRun}<button onclick={onNewRun}>New run</button>{/if}
      {#if history && api && plan}<RunLog lines={[]} load={offset=>api!.runLog(plan!,history!.id,offset)}/>{:else}<RunLog lines={logs} />{/if}
      <GraphColumns />
      <Dropdown aria-label="Granularity" title="Granularity: the time each point of the graphs covers" value={String(granularity)} onchange={v=>granularity=Number(v)} options={[{value:"0",label:`Auto (${sharedGraphs?.charts.some(c=>c.series.some(s=>s.times)) ? "Raw" : intervalLabel(sharedZoom ? sharedGraphs?.width ?? overviewWidth : autoWidth)})`},...intervals.map(s=>({value:String(s),label:intervalLabel(s)}))]} />
    <ChartClock {absolute} onChange={changeClock}/>{@render historyAction?.()}</div>
    {:else if !history}<RunLog lines={logs}/>{/if}
  </div>
  {#if monitoringError}<p role="alert">Could not read monitoring data — {monitoringError}</p>{/if}
  {#if showMonitoring}
    <div class="live" id={panelId} role={tabbed?"tabpanel":undefined} aria-labelledby={tabbed?activeTabId:undefined}>
      {#if plan && notesRunId}
        {#key imported}
        <Monitoring width={granularity || (sharedZoom ? sharedGraphs?.width : undefined) || autoWidth} focusStream={imported.stream} path={plan} ids={[notesRunId]} live={running} {liveSeconds} {absolute} onTimeChange={changeClock} ticks={[ticks]}/>
        {/key}
      {:else}
        <p class="dim">Waiting for the run to start…</p>
      {/if}
    </div>
  {:else if mode === null}
    <p class="empty dim">Run <kbd>⌘R</kbd> starts the load and shows it here. Validate <kbd>⌘↵</kbd> runs every flow once and shows each request in the validation window.</p>
  {:else if mode === "validate"}
    <div class="split" class:stacked={layout === "stacked"} bind:this={splitHost} style:--split="{split}%">
      <div class="list">
        <ValidationList bind:this={list} {samples} {marks} metrics={pageMetrics} {consoleEntries} {paused} {held} {film} {filmCut} {picked} onPick={(sample) => { pickedAt = samples.indexOf(sample); restored = true; bodyFind = null; }} {onNavigate} onRequestMenu={onAllowBrowserError ? openMenu : undefined} {running} {pending} {phase} {exitCode} seconds={last?.seconds ?? seconds} {run} {autoScroll} />
      </div>
      <button class="split-divider" aria-label="Resize the result list" title="Drag to resize; arrow keys adjust" onpointerdown={dragSplit} onkeydown={keySplit}></button>
      <div class="detail">
        <LocalFind label={"validation "+tabNames[tab].toLowerCase()} scoped={tab !== 'request' && tab !== 'response'}>
        {#if picked && !detail}
          <h4>{picked.name}</h4>
          <p class="dim pad">Loading what was sent and received…</p>
        {:else if detail?.kind === "custom"}
          <h4>{detail.name}</h4>
          {@render openingRequest(detail)}
          {#if isBrowserAction(detail.name)}
            {#if detail.actionCode}
              <pre class="action-code"><code>{detail.actionCode}</code></pre>
            {:else if detail.sourcePath?.[0] === "@action"}
              <p class="dim">Source unavailable. Validate again to refresh the action.</p>
            {/if}
            <p class="timing-note dim">Time until the Playwright call completed, including automatic waits.</p>
          {/if}
          {#if detail.responseBody != null}
            {#key detail}
              <div class="response-heading"><h5>{detail.protocol ?? "Response"} · {bytes(detail.received)}</h5></div>
              {#if detail.responseBody === ""}
                <p class="dim">Empty response body.</p>
              {:else}
                <MessageBody label="Response data" showHeaders={!!detail.responseHeaders} headers={detail.responseHeaders}
                  body={detail.responseBody} response={true} bodyTruncated={!!detail.responseBodyTruncated}
                  find={bodyFind?.side === "response" ? bodyFind : null} />
              {/if}
            {/key}
          {:else if detail.received > 0}
            <p class="dim">This sample recorded the transfer size only. No response body was captured.</p>
          {/if}
          <table class="response-stats"><tbody>
            <tr><th scope="row">Result</th><td>{detail.ok ? "Successful" : "Failed"}{detail.status ? " · " + detail.status : ""}</td></tr>
            {#if detail.error}<tr><th scope="row">Error</th><td>{detail.error}</td></tr>{/if}
            {#if isScore(detail.kind, detail.name)}<tr><th scope="row">Score</th><td>{scoreText(detail.ms)}</td></tr>
            {:else}<tr><th scope="row">Response time</th><td>{ms(detail.ms)}</td></tr>{/if}
            {#if !isBrowserAction(detail.name) && detail.latencyMs != null}<tr><th scope="row">Latency</th><td>{ms(detail.latencyMs)}</td></tr>{/if}
            {#if detail.connectMs != null}<tr><th scope="row">Connect time</th><td>{ms(detail.connectMs)}</td></tr>{/if}
            {#if detail.sent || detail.received}<tr><th scope="row">Transfer size</th><td>{bytes(detail.sent)} sent · {bytes(detail.received)} received</td></tr>{/if}
            {#if detail.endMs != null}<tr><th scope="row">Completion time</th><td title={new Date(detail.endMs).toISOString()}>{timestamp(detail.endMs)}</td></tr>{/if}
          </tbody></table>
        {:else if detail}
          <h4>{detail.name} <span class="dim">{detail.url ?? ""}</span></h4>
          {@render openingRequest(detail)}
          {#if detail.error && !(tab === 'screenshot' && detail.screenshot)}<pre class="error">{detail.error}</pre>{/if}
          {#if related.length}
            <div class="console-related"><h5>Browser console</h5><ConsoleList onRequestMenu={onAllowBrowserError ? openMenu : undefined} entries={related} start={detail.transactionStartMs ?? null} /></div>
          {:else if detail.kind === "transaction" && !detail.ok && txCounts.errors && tab !== "console"}
            <div class="console-related"><h5>Console errors in this transaction <button class="ghost link" onclick={() => selectTab("console")}>Show the console</button></h5><ConsoleList onRequestMenu={onAllowBrowserError ? openMenu : undefined} entries={txConsole.filter((e) => e.level === "error").slice(0, 5)} start={detail.startMs ?? null} /></div>
          {/if}
          {#if detail.kind === 'request' && detail.rec && api && plan}
            <div class="recorded-actions">
              <button class="ghost" onclick={() => (recordedView = 'response')} title="The request and response as they were recorded">View recording</button>
              <span class="dim">id <span class="rec-id">{detail.rec}</span></span>
            </div>
          {/if}
          <div class="inspector-tabs" role="tablist" aria-label="Request inspector">
            {#each tabs as name}<button class="ghost" role="tab" id={`inspector-${name}`} aria-controls="inspector-panel" aria-selected={tab === name} tabindex={tab === name ? 0 : -1} onclick={() => selectTab(name)} onkeydown={tabKey}>{tabNames[name]}{#if name === 'messages' && trail}<span class="changed-count" title={trail.kind === 'sse' ? 'Server-sent events' : 'WebSocket messages'}>{trail.messages.filter((m) => !m.dropped).length}</span>{/if}{#if name === 'variables' && detail.variables?.some((v) => v.changed)}<span class="changed-count" title="Variables this request set or changed">{detail.variables.filter((v) => v.changed).length}</span>{/if}{#if name === 'console' && txCounts.errors}<span class="changed-count console-errors" title={`${txCounts.errors} console ${txCounts.errors === 1 ? "error" : "errors"}`}>{txCounts.errors}</span>{/if}</button>{/each}
          </div>
          <div id="inspector-panel" role="tabpanel" aria-labelledby={`inspector-${tab}`} tabindex="0">
            {#key detail}
              {#if tab === 'console'}
                <ConsoleList onRequestMenu={onAllowBrowserError ? openMenu : undefined} entries={txConsole} start={detail.startMs ?? null} />
                <p class="timing-note dim">What the transaction's pages logged, their uncaught errors and what the browser said about them (a CORS refusal is explained only here), as it came; at most 200 lines per transaction.</p>
              {:else if tab === 'messages' && trail}
                <StreamMessages {trail} start={detail.startMs ?? null} />
              {:else if tab === 'screenshot'}
                {#if detail.screenshot}<ScreenshotView screenshot={detail.screenshot} error={detail.error} url={detail.url} failed={!detail.ok} />
                {:else}<p class="dim">This transaction has no screenshot.</p>{/if}
              {:else if tab === 'page'}
                <PageStatsView stats={txStats} frames={txFrames} start={detail.startMs ?? null} requests={txRequests} metrics={txMetrics} filtered={txFiltered} />
              {:else if tab === 'metadata'}
                {#if detail.startEpochMs != null}
                  <div class="sample-timestamp"><span class="dim">Start time</span> <time datetime={new Date(detail.startEpochMs).toISOString()} title={new Date(detail.startEpochMs).toISOString()}>{timestamp(detail.startEpochMs)}</time></div>
                {/if}
                <div class="response-heading"><h5>Response timing</h5><strong>{ms(detail.ms)}</strong></div>
                <TimingBar segments={phases(detail)} total={detail.ms} />
                <div class="timing-legend">{#each phases(detail) as part}<span title={`${part.label}: ${part.ms.toFixed(3)} ms`}><i style:background={part.color}></i>{part.label} <b>{ms(part.ms)}</b></span>{/each}</div>
                <p class="timing-note dim">{detail.kind === 'transaction' ? 'Transaction wall time; requests below share their own time axis.' : 'Network phases are shown sequentially. Client overhead is excluded. Setup gaps and earlier exchanges are aggregated when present.'}</p>
                {#if detail.kind === 'transaction'}
                  <table class="response-stats"><tbody><tr title="The sum over every request and sample in the transaction, those of its nested transactions included (each counted once): headers and bodies as transferred"><th scope="row">Transfer size</th><td>{bytes(detail.sent + detail.received)} · sent {bytes(detail.sent)} + received {bytes(detail.received)}</td></tr></tbody></table>
                {/if}
                {#if detail.kind === "request"}<table class="response-stats"><tbody>{#if detail.resourceType}<tr title="Sent by the browser, not by a line of the flow: it has no source location"><th scope="row">Browser request</th><td>{detail.resourceType}{detail.protocol ? ` · ${detail.protocol}` : ""}</td></tr>{/if}{#if detail.aborted}<tr title={ABORTED_TEXT}><th scope="row">Status</th><td class="aborted">Aborted after its response · its body may be incomplete</td></tr>{/if}{#if detail.attemptedIp}<tr><th scope="row">Destination IP</th><td>{detail.attemptedIp}</td></tr>{/if}<tr><th scope="row">Transfer size</th><td>{bytes(detail.sent + detail.received)} · request {bytes(detail.sent)} + response {bytes(detail.received)}</td></tr></tbody></table>{/if}
                {#if detail.responseStats}
                  {@const stats = detail.responseStats}
              <table class="response-stats" title="Network timing phases add up to total response time (subject to rounding). Client overhead and connection-pool queue time are excluded."><tbody>
                <tr><th scope="row">DNS</th><td>{timing(stats.dnsMs)}</td></tr>
                <tr><th scope="row">Connection</th><td>{stats.reused ? "Reused" : timing(stats.connectionMs)}</td></tr>
                <tr><th scope="row">SSL / TLS</th><td>{stats.reused ? "Reused" : detail.protocol === "HTTP/3" ? "Included in QUIC" : timing(stats.sslMs)}</td></tr>
                <tr title={`Sending the request and waiting for the first response byte (complete headers for HTTP/2 and HTTP/3), excluding connection setup and setup gaps. Cumulative TTFB: ${ms(stats.ttfbMs)}`}><th scope="row">Send / wait</th><td>{ms(stats.waitMs ?? Math.max(0, stats.ttfbMs - (stats.dnsMs ?? 0) - (stats.connectionMs ?? 0) - (stats.sslMs ?? 0) - (stats.gapMs ?? 0)))}</td></tr>
                <tr><th scope="row">Receive</th><td>{ms(stats.receiveMs)}</td></tr>
                <tr title="Time between the measured setup phases and starting request transmission; included in response time"><th scope="row">Setup gaps</th><td>{ms(stats.gapMs ?? 0)}</td></tr>
                {#if stats.priorMs}<tr title="Network time spent on earlier preflight, redirect, authentication or retry exchanges"><th scope="row">Earlier exchanges</th><td>{ms(stats.priorMs)}</td></tr>{/if}
                <tr title="First required network operation (DNS, connection, or request send) through the last response byte; excludes client overhead"><th scope="row">Total response</th><td>{ms(detail.ms)}</td></tr>
                <tr title="Includes request preparation, before scripts, resolver initialization, pool lookup and response decoding. Excluded from total response time."><th scope="row">Client overhead (excluded)</th><td>{timing(stats.overheadMs)}</td></tr>
                <tr class="wide"><th scope="row">Source → destination</th><td>{stats.source ?? "Unavailable"} → {detail.resourceType ? destinationText(detail, stats.destination) : stats.destination ?? "Unavailable"}</td></tr>
                <tr class="wide"><th scope="row">Size · {stats.compression ? "compressed / decompressed" : "received / decoded"}</th><td>{#if stats.encodedBytes === null && detail.received > 0}<span title={BOUND_ENCODED}>≤ {bytes(detail.received)}</span>{:else if stats.encodedBytes === null}<span title={UNKNOWN_ENCODED}>Unknown</span>{:else}{bytes(stats.encodedBytes)}{/if} / {bytes(stats.decodedBytes)}{#if stats.compression} · {stats.compression}{#if encodedShown(stats.encodedBytes, detail.received) !== null && stats.decodedBytes !== null && stats.decodedBytes > 0} ({stats.encodedBytes === null ? "≈ " : ""}{((encodedShown(stats.encodedBytes, detail.received)! / stats.decodedBytes - 1) * 100).toFixed(1)}%){/if}{/if}</td></tr>
                <tr><th scope="row">TLS version</th><td>{tlsLabel(stats.tlsVersion)}</td></tr>
              </tbody></table>
                {:else}<p class="dim">Detailed network timings are not available for this sample.</p>{/if}
              {:else if tab === 'variables'}
                {#if detail.kind === 'transaction'}<p class="dim">Variables are shown per request: select one of the transaction's requests.</p>
                {:else}<VariablesTable variables={detail.variables} />{/if}
              {:else}
                {#key tab}
                  <div class="response-heading"><h5>{detail.protocol ?? 'HTTP'} · {tab === 'request' ? detail.sent : detail.received} bytes</h5>{#if detail.kind === 'request' && detail.rec && api && plan}<button class="compare" onclick={() => (compareSide = tab === 'request' ? 'request' : 'response')} title={`The ${tab} beside the recorded ${tab}`}>Compare</button>{/if}</div>
                  {#if tab === 'response' && detail.responseBodyUnavailable}<p class="dim">Response body unavailable: {detail.responseBodyUnavailable}</p>{/if}
                  <MessageBody showHeaders={detail.protocol !== "WebSocket" || !!(tab === "request" ? detail.requestHeaders : detail.responseHeaders)} label={tab === 'request' ? 'Request data' : 'Response data'} headers={tab === 'request' ? detail.requestHeaders : detail.responseHeaders} body={tab === 'request' ? detail.requestBody : detail.responseBody} response={tab === 'response'} find={bodyFind?.side === tab ? bodyFind : null} image={tab === 'response' ? detail.responseImage : undefined} actions={tab === 'response' ? responseActionsFor(detail, onRequestEdit) : undefined} bodyTruncated={tab === 'request' ? !!detail.requestBodyTruncated : detail.responseBodyTruncated ?? ((detail.responseStats?.decodedBytes ?? 0) > 65536)} />
                {/key}
              {/if}
            {/key}
          </div>
        {:else}
          <p class="dim pad">Select a request to see what was sent and received.</p>
        {/if}
        </LocalFind>
      </div>
    </div>
  {:else}
    {#key showGenerators}
    <div class="live" id={panelId} role={tabbed?"tabpanel":undefined} aria-labelledby={tabbed?activeTabId:undefined}>
      {#if showGenerators}
        {#if generators}<GeneratorDelivery items={generators}/>{/if}
      {:else}
      {#if warnings.length}
        <aside class="run-warnings" role="status" aria-label="Run warnings">
          <strong>Run warnings</strong>
          {#each warnings as warning}<div>{warning}</div>{/each}
        </aside>
      {/if}
      {#if metadataRows.length}
        <details class="run-details"><summary>Test summary · BreakTest {summary?.runMetadata?.version}</summary>
          <dl>{#each metadataRows as [label,value]}<dt>{label}</dt><dd>{value}</dd>{/each}</dl>
        </details>
      {/if}
      <div class="tiles">
        <div class="tile"><span class="dim">{history ? "Peak users" : "Users"}</span><b>{(history ? history.peakVus : last?.users ?? 0)?.toLocaleString() ?? "—"}</b></div>
        <div class="tile"><span class="dim">Requests</span><b>{history?.loading ? "—" : requestCount.toLocaleString()}</b></div>
        <div class="tile"><span class="dim">Per second</span><b>{formatChartMetric(history?.loading ? null : history ? requestCount/(summary?.rateSeconds ?? Math.max(1,summary?.seconds ?? 0)) : latestValues.rate, "RPS", timingDecimals)}</b></div>
        <div class="tile"><span class="dim">Average</span><b>{metricValue(history ? graphs.averageMs ?? NaN : latestValues.avgMs)} ms</b></div>
        {#if messages.total > 0}
          <div class="tile" title="Total SSE events and WebSocket messages received"><span class="dim">Messages received</span><b>{messages.total.toLocaleString()}</b></div>
          <div class="tile" title={summary ? "Average messages received per second" : "Messages received per second in the latest interval"}><span class="dim">Messages/s</span><b>{formatChartMetric(messages.rate, "msg/s", timingDecimals)}</b></div>
        {/if}
        <button class="tile failed-link" title="Show latest errors" onclick={showErrors} class:bad={(summary?.errors ?? last?.errors ?? 0) > 0}><span class="dim">Failed requests</span><b>{history?.loading ? "—" : (summary?.errors ?? last?.errors ?? 0).toLocaleString()}</b></button>

        <div class="tile time-tile">
          {#if running && !summary && !last?.finished}
            <progress aria-label="Elapsed workload time" max={liveWorkload?.duration || 1} value={liveWorkload ? workloadElapsed : undefined}></progress>
          {/if}
          <div class="time-label"><span>{history ? ["finished","failed"].includes(history.status) ? "Duration" : history.status.charAt(0).toUpperCase()+history.status.slice(1) : running && last?.finished ? "Duration" : running ? (finalizing ? "Saving" : stopping ? "Stopping" : runPausedAt !== undefined ? "Paused" : clockStart !== undefined || last ? "Running" : "Starting") : "Finished"}</span>
            {#if liveWorkload}<small>{formatDuration(Math.ceil(liveWorkload.duration-workloadElapsed))} left</small>{/if}
          </div>
          {#if liveWorkload}<b>{formatDuration(Math.floor(workloadElapsed))} / {formatDuration(liveWorkload.duration)}</b>
          {:else}<b>{displayedSeconds.toFixed(0)} s</b>{/if}
        </div>
      </div>

      {/if}
      {#if !showGenerators && summary?.tagBreakdown}<TagExplorer runs={[summary.tagBreakdown]} />{/if}
      <div class="charts" style:grid-template-columns={$graphColumns === "auto" ? undefined : `repeat(${$graphColumns}, minmax(0, 1fr))`}>
        {#if noteError}<p class="bad">{noteError}</p>{/if}
        {#if chartError}<p class="bad">{chartError}</p>{/if}
        {#each graphs.charts.filter(c=>!tabbed || isGeneratorChart(c.key)===showGenerators) as chart (chart.title)}
          {@const localZoom = zooms[chart.title]}
          {@const view = localZoom ? graphsInRange(localZoom) : sharedGraphs ?? graphs}
          {@const visible = view.charts.find(c=>c.title===chart.title)}

          <LiveChart annotations={notes.for(chart.key)} onAnnotate={notes.enabled ? n=>notes.add(chart.key,runStartMs,n) : undefined} onEditAnnotation={notes.enabled ? (id,text)=>notes.update(chart.key,id,text) : undefined} onDeleteAnnotation={notes.enabled ? id=>notes.remove(chart.key,id) : undefined} cpuCounts={chart.key === "cpu" ? [summary?.logicalCpus ?? last?.logicalCpus] : undefined} note={chart.key === "host-cpu" ? "All processes on each host. Generators sharing a host measure the same CPUs." : chart.key === "cpu" || chart.key === "memory" ? browserNote(ticks, summary) : undefined} {chartCursor} legendLabel={chart.legendLabel} stacked={chart.key==="error-types"} bucketEnd={view.end} resolution={localZoom ? visible?.series.some(s=>s.times) ? "Raw" : intervalLabel(view.width) : undefined} {liveSeconds} starts={view.starts} reportedEnd={graphs.end} running={liveSeconds !== undefined} loading={history?.loading} pending={windowLoading(localZoom ?? sharedZoom ?? overviewRange)} startMs={runStartMs} {timingDecimals} {absolute} onTimeChange={changeClock} {anyZoom} zoom={localZoom ?? sharedZoom} onZoom={r=>zooms[chart.title]=r} onZoomAll={zoomAll} onReset={()=>zoomAll(null)} title={chart.title} times={visible?.times ?? view.times} series={visible?.series ?? []}
            picked={chart.key==="error-types" ? errorTypes : undefined} onPick={chart.key==="error-types" ? names=>errorTypes=names : undefined} />
        {/each}
      </div>
      {#if !showGenerators}
      <table class="metrics-table">
        {#if sharedZoom}<caption>{resultId ? windowError || (history?.rawCleared && windowRows ? "Requests from overlapping one-second aggregates · Request percentiles unavailable" : windowRows?.length ? "Statistics for the selected time range" : windowRows ? "No raw samples in the selected time range" : "Loading range statistics…") : "Zoomed time range · Includes reporting intervals that overlap the selection"}</caption>{/if}
        <thead>
          <tr><th>Name</th><th class="num">Passed</th><th scope="col" class="num failure-count">Failed</th><th scope="col" class="failure-percent" aria-label="Failed percentage">(%)</th><th class="num">Average (ms)</th><th class="num">Min (ms)</th><th class="num">p50 (ms)</th><th class="num">p95 (ms)</th><th class="num">Max (ms)</th></tr>
        </thead>
        <tbody>
          {#each tableRows as row (JSON.stringify([row.kind,row.name,row.parent]))}
            {@const page = row.kind === "custom" ? pageMetricOf(row.name) : null}
            <!-- svelte-ignore a11y_click_events_have_key_events (the metric name is a keyboard-accessible button) -->
            <tr class="metric-row" onclick={()=>{if(onScatter && (running || history || savedRun))selectedSeries=row}}>
              <td class:child-row={row.kind!=="transaction" && row.parent!=null}>
                {#if row.kind==="transaction"}<button class="ghost metric-toggle" aria-label={"Toggle requests in "+row.name} aria-expanded={expanded.includes(row.name)} onclick={e=>{e.stopPropagation();expanded=expanded.includes(row.name)?expanded.filter(n=>n!==row.name):[...expanded,row.name];}}>{expanded.includes(row.name)?"▾":"▸"}</button>{/if}
                <button class="metric-name" disabled={!onScatter || (!running && !history && !savedRun)} title={page ? `Page metric ${page.metric} of ${page.context} · Show individual values` : row.kind === "custom" && isBrowserAction(row.name) ? row.name + " · Show individual response times" : "Show individual response times"}>{page && page.context === row.parent ? page.metric : metricLabel(row.kind, row.name)}</button>{#if isScore(row.kind, row.name)}<span class="dim unit" title="A unitless score, not milliseconds">score</span>{/if}
              </td>
              <td class="num">{(row.count - row.errors).toLocaleString()}</td>
              <td class="num failure-count" class:bad={row.errors > 0}>{row.errors.toLocaleString()}</td>
              <td class="failure-percent" class:bad={row.errors > 0}>({row.count > 0 ? failurePercent.format(row.errors / row.count) : "—"})</td>
              <td class="num">{rowValue(row, row.avgMs)}</td>
              <td class="num">{rowValue(row, row.minMs ?? NaN)}</td>
              <td class="num">{rowValue(row, row.p50Ms)}</td>
              <td class="num">{rowValue(row, row.p95Ms)}</td>
              <td class="num">{rowValue(row, row.maxMs)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
      <div bind:this={errorSection} tabindex="-1"><RunErrors bind:this={errorList} {precision} runId={resultId ?? null} errors={visibleErrors} zoomed={!!sharedZoom} types={errorTypes} onShowAll={()=>errorTypes=null} message={errorQueryMessage || liveErrorWindow?.message || ((sharedZoom || errorTypes) && resultId && !storedErrors ? "Loading errors…" : "")} {plan} {api}/></div>
      {#if rawRow}<RawScatter score={isScore(rawRow.kind, rawRow.name)} {running} loading={scatterLoading} emptyMessage={scatterMessage} endSeconds={liveSeconds ?? last?.seconds} startMs={runStartMs} {timingDecimals} {absolute} onTimeChange={changeClock} zoom={zooms[metricKey(rawRow)] ?? sharedZoom} onZoom={r=>{if(rawRow)zooms[metricKey(rawRow)]=r;}} onZoomAll={zoomAll} onReset={()=>zoomAll(null)} name={rawRow.name} samples={rawPoints.get(metricKey(rawRow)) ?? NO_RAW_SAMPLES} total={rawRow.count} onClose={()=>selectedSeries=null}/>{/if}
      {#if !running && exitCode !== undefined && exitCode !== 0 && !failedOnlyThresholds(summary, exitCode, !!savedRun)}<p class="bad">Engine ended (exit {exitCode ?? "unknown"}). See the engine log for details.</p>{/if}
      {/if}
    </div>
    {/key}
  {/if}
</div>
{#if compareSide && detail?.rec && api && plan}<CompareView {api} {plan} sample={detail} side={compareSide} onClose={() => (compareSide = null)} />{/if}
{#if recordedView && detail?.rec && api && plan}<RecordedView {api} {plan} sample={detail} initial={recordedView} onClose={() => (recordedView = null)} actions={responseActionsFor(detail, onRequestEdit)} />{/if}

{#if rewrite && rewrite.run === run}
  <SamplerRewriteDialog {samples} name={rewrite.row.name} onClose={() => rewrite = null} onAdd={(pattern, replacement) => {
    if (rewrite?.run === run) onSamplerRewrite?.(rewrite.row, pattern, replacement);
    rewrite = null;
  }} />
{/if}
{#if menu && menu.run === run}
  <button class="allow-backdrop" aria-label="Close request menu" onclick={() => menu = null} oncontextmenu={(e) => { e.preventDefault(); menu = null; }}></button>
  <div class="allow-menu" role="group" aria-label="Browser request actions" style:left={menu.x + "px"} style:top={menu.y + "px"}>
    {#if menu.row.type === "sample" && menu.row.resourceType && menu.row.status >= 400 && menu.row.status <= 599}
      <button onclick={() => allow("status")}>Allow HTTP {menu.row.status} for this URL</button>
    {/if}
    {#if menu.row.type !== "sample" || menu.row.resourceType}
      <button onclick={() => allow("url")}>Allow all errors for this URL</button>
      {#if blockTargets?.path}
        <button aria-label={`Allow all errors for domain ${blockTargets.domain}`} title={`Adds an allowance for ${blockTargets.domain}`} onclick={() => allow("domain")}>Allow all errors for domain <code>{blockTargets.domain}</code></button>
        <button aria-label="Allow all errors for this path" title={`Adds an allowance for ${blockTargets.path}`} onclick={() => allow("path")}>Allow all errors for this path</button>
      {/if}
    {/if}
    {#if blockTargets}
      <button aria-label={`Block domain ${blockTargets.domain}`} title={`Adds ${blockTargets.domain} to browser.block`} onclick={() => block("domain")}>Block domain <code>{blockTargets.domain}</code></button>
      {#if blockTargets.path}<button aria-label="Block request path" title={`Adds ${blockTargets.path} to browser.block`} onclick={() => block("path")}>Block request path</button>{/if}
    {/if}
    {#if onSamplerRewrite && menu.row.type === "sample"}
      <button onclick={() => { if (menu?.row.type === "sample") rewrite = { row: menu.row, run }; menu = null; }}>Add sampler name rewrite…</button>
    {/if}
  </div>
{/if}

<style>
  .allow-backdrop { position: fixed; inset: 0; z-index: 20; background: transparent; border: 0; }
  .allow-menu { position: fixed; z-index: 21; background: var(--raised); border: 1px solid color-mix(in srgb, var(--accent) 65%, var(--line)); padding: 5px; border-radius: 8px; box-shadow: 0 8px 26px #0008, 0 2px 6px #0006; }
  .allow-menu button { display: block; width: 100%; text-align: left; background: transparent; border: 0; padding: 7px 10px; }
  .allow-menu button code { font-size: 11px; color: var(--muted); max-width: 220px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; display: inline-block; vertical-align: bottom; }
  .allow-menu button:hover, .allow-menu button:focus-visible { background: var(--select); outline: 1px solid var(--accent); outline-offset: -1px; }
  td.child-row { padding-left: 30px; }
  .recorded-actions { display:flex; align-items:center; gap:8px; margin:0 0 8px; font-size:12px; }
  .recorded-actions button { font-size:12px; }
  .compare { font-size:12px; }
  .rec-id { font-family:var(--mono); }
  .changed-count { margin-left:6px; padding:0 5px; border-radius:999px; font-size:10px; background:color-mix(in srgb,var(--warn) 30%,transparent); }
  .changed-count.console-errors { background:color-mix(in srgb,var(--bad) 30%,transparent); }
  .console-related { margin: 0 0 8px; max-height: 40%; overflow: auto; }
  .console-related h5 { display: flex; align-items: baseline; gap: 8px; margin: 4px 0; }
  .console-related .link { font-size: 11px; padding: 0 4px; }
  .inspector-tabs { display:flex; flex-wrap:wrap; gap:4px; border-bottom:1px solid var(--line); position:sticky; top:-10px; z-index:1; background:var(--panel); margin-bottom:12px; padding-top:6px; }
  .inspector-tabs button { border-radius:4px 4px 0 0; padding:9px 14px; }
  .inspector-tabs [aria-selected=true] { color:var(--accent); border-bottom:2px solid var(--accent); background:var(--raised); }
  .timing-legend { display:flex; flex-wrap:wrap; gap:10px 16px; margin-top:12px; font-size:11px; }
  .timing-legend span { display:flex; align-items:center; gap:5px; }
  .timing-legend i { width:8px; height:8px; border-radius:2px; }
  .timing-legend b { font:11px var(--mono); }
  .timing-note { font-size:11px; line-height:1.5; }
  h4 { overflow-wrap:anywhere; }

  .sample-timestamp { margin: 8px 0; font-variant-numeric: tabular-nums; }
  .sample-timestamp span { margin-right: 6px; }
  .opening-request { margin: 8px 0 12px; padding: 8px 10px; border: 1px solid var(--line); border-radius: 6px; }
  .opening-request summary { cursor: pointer; overflow-wrap: anywhere; }
  .opening-request strong { color: var(--accent); }
  .response-heading { display: flex; align-items: center; justify-content: space-between; gap: 8px; }

  .response-stats { width:100%;border-collapse:collapse;margin:8px 0;background:var(--bg); }
  .response-stats th,.response-stats td { padding:4px 8px;text-align:left;border-bottom:1px solid var(--line); }
  .response-stats th { color:var(--dim);font-weight:normal;width:36%; }
  .unit { margin-left:6px; font-size:10px; }
  .response-stats td { font:12px/1.5 var(--mono);overflow-wrap:anywhere; }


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

  pre.action-code { word-break: normal; overflow-wrap: anywhere; user-select: text; }

  pre.error {
    color: var(--bad);
    margin: 0 0 6px;
  }

  .live {
    padding: 10px 14px;
  }

  .run-warnings, .run-details { margin: 0 0 10px; padding: 8px 12px; font-size:.86rem; background:var(--bg); border-radius:6px; }
  .run-warnings { border-left:3px solid #d69228; line-height:1.55; }
  .run-details summary {cursor:pointer}
  .run-details dl {display:grid;grid-template-columns:max-content 1fr;gap:4px 16px;user-select:text}
  .run-details dt {color:var(--dim)}
  .run-details dd {margin:0;overflow-wrap:anywhere}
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

  .failed-link { align-items: stretch; justify-content: flex-start; gap: 0; text-align: left; cursor: pointer; }
  .failed-link:hover .dim, .failed-link:focus-visible .dim { text-decoration: underline; }

  .run-toolbar.tabbed {flex:none;gap:0 10px;padding-inline:14px}
  .run-identity {display:flex;align-items:center;gap:8px;min-width:0;max-width:28%;padding-block:6px}
  .run-toolbar .run-identity h2 {flex:0 1 auto;padding:0;font-size:14px}
  .run-stage {color:var(--dim);font-size:12px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;min-width:7ch}
  .tabbed .chart-controls {padding-inline:0;gap:6px;min-width:0}
  .liveToolbar .chart-controls {flex:none}
  .dashboard-tabs {display:flex;align-self:stretch;flex:none;gap:2px;max-width:100%;overflow-x:auto}
  @container (min-width:900px) {
    .run-toolbar.liveToolbar {flex-wrap:nowrap}
  }
  @container (max-width:1120px) {
    .run-toolbar.tabbed {padding-inline:8px;gap:0 6px}
    .tabbed .dashboard-tabs button {padding-inline:7px}
  }
  @container (max-width:899px) {
    .tabbed .chart-controls {flex:auto;min-width:0}
    .run-identity {max-width:100%}
  }
  .dashboard-tabs button {padding:9px 10px;border:0;border-bottom:2px solid transparent;border-radius:0;background:transparent;color:var(--dim);white-space:nowrap;font-weight:600}
  .dashboard-tabs button:hover {background:var(--raised);color:var(--text)}
  .dashboard-tabs button[aria-selected=true] {border-bottom-color:var(--accent);color:var(--accent)}
  .dashboard-tabs button:focus-visible {outline-offset:-3px}
  .run-toolbar{display:flex;align-items:center;gap:4px 12px;flex-wrap:wrap;border-bottom:1px solid var(--line)}
  .run-toolbar h2{flex:1 1 12ch;min-width:0;margin:0;padding-inline-start:14px;font-size:16px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
  .chart-controls{display:flex;align-items:center;justify-content:flex-end;flex-wrap:wrap;gap:4px 12px;margin-inline-start:auto;padding:4px 14px}
  .time-tile{position:relative;isolation:isolate;overflow:hidden}
  .time-tile progress{position:absolute;inset:0;z-index:-1;width:100%;height:100%;border:0;appearance:none;background:transparent;pointer-events:none;--fill:color-mix(in srgb,var(--accent) 33%,var(--bg))}
  .time-tile progress::-webkit-progress-bar{background:transparent}
  .time-tile progress::-webkit-progress-value{background:var(--fill);box-shadow:inset -2px 0 var(--accent)}
  .time-tile progress::-moz-progress-bar{background:var(--fill);box-shadow:inset -2px 0 var(--accent)}
  .time-label{display:flex;align-items:baseline;justify-content:space-between;flex-wrap:wrap;column-gap:5px;color:var(--dim)}
  .time-label small{font-variant-numeric:tabular-nums;color:var(--text)}
  .metric-row{cursor:pointer}.metric-name{background:transparent;border:none;color:inherit;padding:0;font:inherit;text-align:left}.metric-row:hover{background:var(--select)}
  .metrics-table td { padding-block: 3px; }
  .metrics-table caption { color: var(--dim); text-align: left; padding: 4px 8px; }
  .failure-count { padding-inline-end: 0; }
  .failure-percent { padding-inline-start: 0.4em; text-align: left; white-space: nowrap; }
  .metrics-table .metric-toggle { padding: 0 5px; margin-right: 3px; }
  .tile b {
    text-align:right;
    font-size: 18px;
    font-variant-numeric: tabular-nums;
  }

  .charts {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 480px), 1fr));
    gap: 6px;
    margin: 8px 0;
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

  @container (max-width:700px) {
    .split { flex-direction:column; }
    .split > .split-divider { width:auto; height:6px; cursor:row-resize; }
  }
  .response-stats td.aborted { color: var(--warn); }
</style>
