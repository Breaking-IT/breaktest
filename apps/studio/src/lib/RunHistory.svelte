<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { formatDuration } from "./load-model";
  import EditRun from "./EditRun.svelte";
  import Dropdown from "./Dropdown.svelte";
  import ResultStatus from "./ResultStatus.svelte";
  import RunLog from "./RunLog.svelte";
  import RunningRun from "./RunningRun.svelte";
  import { runPlace } from "./run-attach";
  import Results from "./Results.svelte";
  import {formatChartMetric,timingDigits} from "./live-chart";
  import ReportSaved from "./ReportSaved.svelte";
  import RunComparison from "./RunComparison.svelte";
  import { inRunFolder, NO_FOLDER, runFolderOptions } from "./folders";
  import { formatDateTime } from "./date-time";
  import { ScatterLoader, type ScatterState } from "./scatter-load";
  import type { Backend, RunDetail, RunRecord, ScatterSeries } from "./backend";
  import { briefOf, comparableRun as comparable, dashboardDigest, editableRun as editable, runLine, runLines, until, type ResultsBrief, type TimeRange } from "./chat-view";
  // `onView`: what the tab shows changed (the list, a run and the range its charts are zoomed
  // to, a comparison), for the chat.
  let {api, plan, config, tests, folders, revision, liveRunId=null, onOpenLive, onFollow, onView, onAnalyze}: {/** The folder of each test of the project. */ folders:Record<string,string>; onAnalyze:(project:string,id:string)=>Promise<void>; liveRunId?:string|null; onOpenLive?:()=>void; /** Shows a run another process started on the Run tab, or says why it cannot. */ onFollow?:(run:RunRecord)=>Promise<string>; api:Backend; config?:string; plan:string; tests:string[]; revision:number; onView?:(shown:ResultsBrief)=>void} = $props();
  let transferring = $state(false), exporting = $state(false), transferError = $state("");
  // One imported result opens; several are listed, with a note of any file that failed.
  async function importRun() {
    if (transferring) return;
    transferring = true; transferError = ""; notice = "";
    try {
      const {imported, failed} = await api.importResults(plan);
      if (imported.length || failed.length) { checked=[]; testFilter=""; folderFilter=""; refresh++; }
      if (failed.length) transferError = `Could not import ${failed.length === 1 ? "1 file" : failed.length+" files"}: ${failed.join(" · ")}`;
      if (imported.length === 1 && !failed.length) openRun(imported[0]);
      else if (imported.length) notice = `Imported ${imported.length === 1 ? "1 result" : imported.length+" results"}.`;
    } catch (e) { transferError = String(e); }
    finally { transferring = false; }
  }
  /** Runs without saved totals (interrupted) have nothing to export. */
  const exportable = (run: RunRecord) => editable(run) && !!run.totals;
  let reportFile = $state<string|null>(null);
  async function exportOpenRun(format: string) {
    const run = selected;
    if (!run || transferring || !exportable(run)) return;
    if (format === "btresult") return exportRuns([run]);
    if (format !== "html") return;
    transferring = exporting = true; transferError = ""; notice = "";
    try { reportFile = await api.exportReport(plan, run); }
    catch (e) { transferError = String(e); }
    finally { transferring = exporting = false; }
  }
  async function exportRuns(runs: RunRecord[], oneFile = false) {
    if (transferring || !runs.length) return;
    transferring = exporting = true; transferError = ""; notice = "";
    try {
      const written = await api.exportResults(plan, runs, oneFile);
      if (written) notice = `Exported ${written === 1 ? "1 result" : written+" results"}.`;
    } catch (e) { transferError = String(e); }
    finally { transferring = exporting = false; }
  }
  let refresh = $state(0), selected = $state<RunRecord|null>(null);
  let comparing = $state(false), testA = $state<RunRecord|null>(null);
  let comparison = $state<[RunRecord, RunRecord] | null>(null);
  let testFilter = $state(""), folderFilter = $state("");
  /** The runs of the folder and the test chosen. */
  const inFolder = (runs: RunRecord[]) => runs.filter(run => inRunFolder(run, folderFilter, folders));
  const listed = (runs: RunRecord[]) => inFolder(runs).filter(run => !testFilter || run.test === testFilter);
  let checked = $state<string[]>([]), editing = $state<RunRecord[]>([]), deleting = $state(false);
  let notice = $state("");
  function edit(runs: RunRecord[], remove = false) { editing = runs; deleting = remove; notice = ""; }
  function saved(message: string) { editing = []; checked = []; notice = message; refresh++; }
  function chooseForComparison(run: RunRecord) {
    if (!comparable(run) || run.id === testA?.id) return;
    if (!testA) { testA = run; return; }
    comparison = [testA, run];
    window.history.pushState({
      ...window.history.state, studioResult: { plan, compare: [testA.id, run.id] },
    }, "");
    comparing = false; testA = null;
  }
  function swapTests() {
    if (!comparison) return;
    const [a, b] = comparison;
    window.history.replaceState({
      ...window.history.state, studioResult: { plan, compare: [b.id, a.id] },
    }, "");
    comparison = [b, a];
  }
  function filterOptions(runs: RunRecord[]) {
    const counts = new Map(tests.filter(test => inRunFolder({ test }, folderFilter, folders)).map(test => [test, 0]));
    for (const {test} of runs) if (test) counts.set(test, (counts.get(test) ?? 0) + 1);
    return [{value:"", label:`All tests (${runs.length})`},
      ...Array.from(counts, ([value,count]) => ({value,label:`${value} (${count})`}))];
  }
  const list = $derived.by(() => { void revision; void refresh; return api.history(plan); });
  function currentEntry() {
    const entry = window.history.state?.studioResult as {plan:string; id?:string; baseline?:string; compare?:[string,string]} | undefined;
    return entry?.plan === plan ? entry : null;
  }

  // A click anywhere on a row acts as its name button (which opens the run, or picks it for a
  // comparison), except on the row's own controls. A handler rather than a stretched ::after on
  // the name: older WebKit (the macOS app's web view) does not make a positioned <tr> the
  // containing block, so the last row's overlay covered the whole page.
  function rowClick(event: MouseEvent) {
    if ((event.target as Element).closest("button, input, a, label, select, textarea")) return;
    if (window.getSelection()?.toString()) return;
    (event.currentTarget as HTMLElement).querySelector<HTMLButtonElement>("button.name")?.click();
  }

  function openRun(run: RunRecord) {
    if (runPlace(run, liveRunId) === "live") { onOpenLive?.(); return; }
    window.history.pushState({ ...window.history.state, studioResult: { plan, id: run.id } }, "");
    selected = run;
  }

  function restoreSelection() {
    const entry = currentEntry();
    selected = null;
    comparison = null;
    comparing = false; testA = null;
    if (entry) list.then(runs => {
      const active = currentEntry();
      if (entry.compare) {
        const [aId, bId] = entry.compare;
        if (active?.compare?.[0] !== aId || active.compare[1] !== bId) return;
        const a = runs.find(run => run.id === aId && comparable(run));
        const b = runs.find(run => run.id === bId && comparable(run));
        if (a && b && a.id !== b.id) comparison = [a, b];
        else notice = "One of the compared runs is no longer available.";
      } else if (entry.baseline && active?.baseline === entry.baseline) {
        testA = runs.find(run => run.id === entry.baseline && comparable(run)) ?? null;
        comparing = !!testA;
      } else if (entry.id && active?.id === entry.id) {
        selected = runs.find(run => run.id === entry.id) ?? null;
      }
    }).catch(() => {}); // The list view displays history lookup errors.
  }
  onMount(restoreSelection);
  /** Shows what the history entry names now (a run, a comparison), after the chat changed it. */
  export function restore() { refresh++; restoreSelection(); }

  // The dashboard of the run shown, and the range its charts are zoomed to.
  let dashboard = $state<ReturnType<typeof Results>>();
  let zoom = $state.raw<TimeRange|null>(null);
  $effect(() => {
    const shown: ResultsBrief = comparison ? {shown:"comparison", compare:[briefOf(comparison[0]), briefOf(comparison[1])]}
      : selected ? {shown:"run", run:briefOf(selected), ...(zoom ? {range:zoom} : {})}
      : {shown: comparing ? "choosing" : "list"};
    untrack(() => onView?.(shown));
  });
  /** What the tab shows, in full, for the chat's `view`: the runs as listed, the dashboard of
   * the run shown, or the two runs compared. */
  export async function shown(): Promise<Record<string, unknown>> {
    if (comparison) return {shown:"comparison", compare:comparison.map(runLine)};
    if (selected) {
      // A run just opened is still being read: its numbers are there in a moment.
      const run = selected;
      await until(() => selected !== run || !!data || !!loadError || !run.totals);
      if (selected) return {shown:"run", run:runLine(selected), ...(dashboard && data ? dashboardDigest(dashboard.shown()) : {loading:!loadError, ...(loadError ? {error:loadError} : {})})};
    }
    const runs = await list.catch(() => [] as RunRecord[]);
    return {shown: comparing ? "choosing" : "list", ...(testFilter ? {test:testFilter} : {}), ...(folderFilter ? {folder: folderFilter === NO_FOLDER ? null : folderFilter} : {}), ...(testA ? {testA:runLine(testA)} : {}),
      ...runLines(sortedRuns(listed(runs)))};
  }

  export async function showEvidence(id: string, target: import("./chat-ux").RunEvidence) {
    await until(() => selected?.id !== id || !!loadError || !!data && !!dashboard, 5000);
    if (selected?.id !== id || !dashboard || !data) throw new Error("Run details are unavailable.");
    dashboard.showEvidence(target);
  }

  export function showAllRuns() {
    if (currentEntry()) window.history.pushState({...window.history.state, studioResult:null}, "");
    testFilter = ""; folderFilter = "";
    restoreSelection();
    refresh++;
  }

  function goBack() {
    const entry = currentEntry();
    if ((selected && entry?.id === selected.id) || (comparison && entry?.compare)) window.history.back();
  }

  function handleBackKey(event: KeyboardEvent) {
    if ((!selected && !comparison) || event.defaultPrevented || event.shiftKey || event.ctrlKey) return;
    // Keys pressed in the chat panel beside the results are the chat's.
    if (event.target instanceof Element && event.target.closest("input, textarea, select, [contenteditable=true], .agent-chat")) return;
    const back = event.altKey ? event.key === "ArrowLeft"
      : event.metaKey ? event.key === "[" || event.code === "BracketLeft" || event.key === "ArrowLeft"
      : event.key === "Backspace" || event.key === "BrowserBack";
    if (back) {
      event.preventDefault();
      if (!event.repeat) goBack();
    }
  }

  let mouseBackPressed = false;
  function handleBackMouse(event: MouseEvent) {
    if (event.button !== 3) return;
    if (event.type === "mousedown") mouseBackPressed = selected !== null || comparison !== null;
    if (!mouseBackPressed) return;
    event.preventDefault();
    if (event.type === "mouseup") goBack();
    if (event.type === "auxclick") mouseBackPressed = false;
  }
  let data = $state.raw<RunDetail | null>(null);
  let retry = $state(0);
  let loadError = $state("");
  $effect(() => {
    void retry;
    const record = selected;
    data = null; zoom = null;
    loadError = "";
    if (!record || record.status === "unfinalized") return;
    let current = true;
    async function load(run: RunRecord, project: string) {
      let recoveryError = "";
      if (!run.totals) {
        try {
          const recovered = await api.recoverRun(project, run.id);
          if (current) { selected = recovered; refresh++; }
          return;
        } catch (error) {
          recoveryError = String(error);
        }
      }
      // A sealed dashboard can still be readable if repairing its catalog failed.
      if (!current) return;
      try {
        const result = await api.runDetail(project, run.id);
        if (current) { data = result; loadError = recoveryError; }
      } catch (error) {
        if (current) loadError = recoveryError || String(error);
      }
    }
    void load(record, plan);
    return () => { current = false; };
  });
  // A run listed as being written may have ended since, or its process died. One that is still
  // written is read again until then.
  let confirmed = $state(""), notFollowed = $state("");
  $effect(() => {
    void retry;
    const record = selected, project = plan;
    confirmed = "";
    if (!record || runPlace(record, liveRunId) !== "elsewhere") return;
    let current = true, timer: ReturnType<typeof setTimeout> | undefined;
    async function look(id: string) {
      try {
        const now = await api.runRecord(project, id);
        if (!current) return;
        if (now.status !== "unfinalized") { selected = now; refresh++; return; }
        if (confirmed !== id) {
          notFollowed = await onFollow?.(now) ?? "";
          if (!current) return;
          if (!notFollowed && onFollow) { selected = null; return; }
          confirmed = id;
        }
        timer = setTimeout(() => void look(id), 3000);
      } catch (error) {
        if (current) { confirmed = ""; loadError = String(error); }
      }
    }
    void look(record.id);
    return () => { current = false; clearTimeout(timer); };
  });
  const number = (n:number|null|undefined) => n == null ? "—" : n.toLocaleString(undefined,{maximumFractionDigits:2});
  const date = (ms:number) => formatDateTime(ms);
  function runSeconds(run: RunRecord) {
    const seconds = run.seconds ?? (run.endedMs == null ? undefined : (run.endedMs - run.startedMs) / 1000);
    return seconds != null && Number.isFinite(seconds) && seconds >= 0 ? seconds : null;
  }
  function runTime(run: RunRecord) {
    const seconds = runSeconds(run);
    return seconds == null ? "—" : formatDuration(seconds);
  }
  // Every column sorts; a click on the sorted one reverses it. Newest first by default.
  const columns: {key:string; label:string; read:(run:RunRecord)=>string|number|null|undefined}[] = [
    {key:"name", label:"Run", read:run => run.name},
    {key:"status", label:"Status", read:run => run.status},
    {key:"started", label:"Started", read:run => run.startedMs},
    {key:"runTime", label:"Total run time", read:runSeconds},
    {key:"peakVus", label:"Peak VUs", read:run => run.maxVus},
    {key:"samples", label:"Samples", read:run => run.totals?.requests.count},
    {key:"errors", label:"Errors", read:run => run.totals?.requests.errors},
    {key:"avg", label:"Avg (ms)", read:run => run.totals?.requests.avg},
    {key:"p95", label:"P95 (ms)", read:run => run.totals?.requests.p95},
  ];
  let runSort = $state({key:"started", ascending:false});
  function sortRunsBy(key:string) {
    // Text starts A to Z, numbers and dates largest first.
    runSort = {key, ascending:runSort.key === key ? !runSort.ascending : key === "name" || key === "status"};
  }
  function sortedRuns(runs:RunRecord[]) {
    const read = (columns.find(c => c.key === runSort.key) ?? columns[2]).read;
    const known = (v:unknown) => typeof v === "string" || (typeof v === "number" && Number.isFinite(v));
    return [...runs].sort((a,b) => {
      const x = read(a), y = read(b);
      // Runs without the value stay last in both directions.
      if (!known(x) || !known(y)) return known(x) ? -1 : known(y) ? 1 : b.startedMs - a.startedMs;
      const order = typeof x === "string" ? x.localeCompare(String(y)) : (x as number) - (y as number);
      return (runSort.ascending ? order : -order) || b.startedMs - a.startedMs;
    });
  }
  let scatter = $state.raw<ScatterState>({points:new Map(),loading:false,message:""});
  const scatterLoader = new ScatterLoader(state => scatter = state);
  function selectScatter(key:string|null,range?:[number,number]) {
    const run = selected;
    scatterLoader.select(key, run && key ? () => api.historicalScatter(plan,run.id,JSON.parse(key) as ScatterSeries,range) : null);
  }
</script>

<svelte:window onpopstate={restoreSelection} onkeydown={handleBackKey}
  onmousedown={handleBackMouse} onmouseup={handleBackMouse} onauxclick={handleBackMouse} />

<main class="history" class:detail={selected !== null}>
  {#snippet heading(run: RunRecord)}
    <div class="run-heading">
      <h1>{run.name}</h1>
      <span class="dim">{date(run.startedMs)}{run.test && run.test !== run.name ? " · " + run.test : ""}{run.status === "unfinalized" ? "" : ` · ${number(run.maxVus)} peak VUs`}</span>
      {#if run.description}<p>{run.description}</p>{/if}
    </div>
  {/snippet}
  {#snippet allRuns()}
    {#if selected && exportable(selected)}
      <Dropdown class="export-menu" aria-label="Export saved run" value="" placeholder={exporting ? "Exporting…" : "Export"}
        title="Export the whole saved run, independent of the current zoom and filters" disabled={transferring}
        options={[
          {value:"html",label:"HTML report…"},
          {value:"btresult",label:"BreakTest result…"}
        ]} onchange={exportOpenRun}/>
    {/if}
    {#if selected && comparable(selected)}
      <button onclick={()=>{
        testA=selected; comparing=true; selected=null; testFilter=""; folderFilter="";
        window.history.pushState({...window.history.state,studioResult:{plan,baseline:testA!.id}}, "");
      }}>Compare</button>
    {/if}<button onclick={showAllRuns}>All runs</button>{/snippet}
  {#if transferError}<p class="bad" role="alert">{transferError} <button onclick={()=>transferError=""}>Dismiss</button></p>{/if}
  {#if comparison}
    <RunComparison {api} {plan} runs={comparison} onSwap={swapTests} onBack={showAllRuns} />
  {:else if selected}
    {#if !data && (!selected.totals || loadError)}<header>{@render heading(selected)}<ResultStatus precision={selected.metricsPrecision} scriptErrors={selected.scriptErrors} error={selected.error} status={selected.status} rules={selected.thresholds} warmup={selected.thresholdWarmupSeconds} limits={selected.serverLimits} name={selected.name}/>{#if selected.status !== "unfinalized"}{#key selected.id}<RunLog lines={[]} load={offset=>api.runLog(plan,selected!.id,offset)}/>{/key}{/if}{@render allRuns()}</header>{/if}
    {#if selected.recovered && data}<p role="status">Showing partial results recovered from saved measurements.</p>{/if}
    {#if selected.error}<p class="bad">Run ended with error — {selected.error}</p>{/if}
    {#if loadError}<p class="bad">{loadError} <button onclick={()=>retry++}>Retry</button></p>{/if}
    {#if data || (selected.totals && !loadError)}
      {#key selected.id}
        <div class="dashboard" aria-busy={!data}>
          <Results {onAnalyze} bind:this={dashboard} onZoom={range=>zoom=range} {api} {plan} mode="run" running={false} onNavigate={()=>{}} onScatter={selectScatter}
            history={{id:selected.id,scriptErrors:selected.scriptErrors,error:selected.error,thresholds:selected.thresholds,thresholdWarmupSeconds:selected.thresholdWarmupSeconds,serverLimits:selected.serverLimits,rawCleared:selected.rawCleared,peakVus:selected.maxVus,status:selected.status,intervalSeconds:data?.intervalSeconds ?? 1,seconds:selected.seconds,loading:!data}}
            rawPoints={scatter.points} scatterMessage={scatter.message} scatterLoading={scatter.loading} runStartMs={data?.startMs ?? selected.startedMs} ticks={data?.ticks ?? []} summary={data?.summary ?? null}
            runErrors={data?.runErrors ?? []} samples={[]} pending={[]} phase="" logs={[]} exitCode={undefined}>
            {#snippet historyHeading()}{#if selected}{@render heading(selected)}{/if}{/snippet}
            {#snippet historyAction()}{@render allRuns()}{/snippet}
          </Results>
        </div>
      {/key}
    {:else if !loadError}
      {#if runPlace(selected, liveRunId) === "live"}<RunningRun startedMs={selected.startedMs} {onOpenLive}/>
      {:else if selected.status !== "unfinalized"}<p>Recovering stored results…</p>
      {:else if confirmed === selected.id}<RunningRun startedMs={selected.startedMs} reason={notFollowed}/>
      {:else}<p>Checking the run…</p>{/if}
    {/if}
  {:else}
    <!-- One row: the title and test filter on the left, the run actions on the right. -->
    <header class="list-header"><h1>Results</h1>
      {#snippet transfer()}
        <button onclick={importRun} disabled={transferring || comparing}>{transferring && !exporting ? "Importing…" : "Import result…"}</button>
        <button onclick={() => refresh++}>Refresh</button>
      {/snippet}
      {#await list}<div class="actions">{@render transfer()}</div>
      {:then runs}
        {@const chosen = listed(runs).filter(editable).filter(run => checked.includes(run.id))}
        {@const folderOptions = runFolderOptions(runs, folders)}
        {#if folderOptions.length}<label class="filter">Folder <Dropdown aria-label="Filter by folder" value={folderFilter} onchange={v=>{folderFilter=v;testFilter="";checked=[];notice="";}} options={folderOptions} /></label>{/if}
        <label class="filter">Test <Dropdown aria-label="Filter by test" value={testFilter} onchange={v=>{testFilter=v;checked=[];notice="";}} options={filterOptions(inFolder(runs))} /></label>
        {#if notice}<span role="status">{notice}</span>{/if}
        <div class="actions">
          {#if comparing}
            <button onclick={()=>{comparing=false;testA=null;window.history.replaceState({...window.history.state,studioResult:null},"");}}>Cancel comparison</button>
          {:else}
            {#if chosen.length}
              {@const exports = chosen.filter(exportable)}
              {@const exportTitle = exports.length < chosen.length ? "Interrupted runs have no results to export" : undefined}
              {@const exportLabel = exporting ? "Exporting…" : `Export selected (${exports.length})…`}
              {#if exports.length > 1}
                <!-- Several runs: into one file that Import result takes back whole, or one file each. -->
                <Dropdown aria-label="Export selected runs" value="" placeholder={exportLabel} title={exportTitle} disabled={transferring}
                  options={[{value:"one",label:"As one file…"},{value:"separate",label:"As separate files…"}]} onchange={how=>exportRuns(exports, how === "one")}/>
              {:else}
                <button onclick={()=>exportRuns(exports)} disabled={transferring || !exports.length} title={exportTitle}>{exportLabel}</button>
              {/if}
              <button onclick={()=>edit(chosen,true)} disabled={transferring}>Delete selected ({chosen.length})…</button>
            {/if}
            <button onclick={()=>{comparing=true;notice="";}} disabled={transferring || runs.filter(comparable).length < 2}>Compare</button>
          {/if}
          {@render transfer()}
        </div>
      {:catch}<div class="actions">{@render transfer()}</div>
      {/await}
    </header>
    {#await list}<p>Loading runs…</p>
    {:then runs}
      {@const filtered = sortedRuns(listed(runs))}
      {@const available = filtered.filter(editable)}
      {@const chosen = available.filter(run => checked.includes(run.id))}
      {#if comparing}
        <p class="compare-prompt" role="status">
          {#if testA}<span><strong>Test A</strong> · {testA.name} · {date(testA.startedMs)}</span>{/if}
          <span>Select a run for <strong>Test {testA ? "B" : "A"}</strong>.</span>
        </p>
      {/if}
      {#if filtered.length}<div class="scroll"><table class="runs"><thead><tr><th aria-label="Selection">{#if !comparing}<input type="checkbox" aria-label="Select all visible runs" disabled={!available.length} checked={available.length > 0 && chosen.length===available.length} indeterminate={chosen.length>0 && chosen.length<available.length} onchange={e=>checked=e.currentTarget.checked ? available.map(r=>r.id) : []}/>{/if}</th>{#each columns as column (column.key)}{@const active = runSort.key === column.key}<th aria-sort={active ? (runSort.ascending ? "ascending" : "descending") : undefined}><button class="sort-header" onclick={() => sortRunsBy(column.key)}>{column.label}<span class="arrow" aria-hidden="true">{active ? (runSort.ascending ? " ↑" : " ↓") : ""}</span></button></th>{/each}{#if !comparing}<th aria-label="Actions"></th>{/if}</tr></thead>
        <tbody>{#each filtered as run (run.id)}<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions (the name button is the keyboard way) -->
        <tr class:baseline={comparing && testA?.id === run.id} onclick={rowClick}>
          <td>{#if comparing}{#if testA?.id === run.id}<strong>A</strong>{/if}{:else}<input type="checkbox" aria-label={"Select "+run.name} disabled={!editable(run)} bind:group={checked} value={run.id}/>{/if}</td>
          <th>{#if comparing}<button class="name pick" aria-label={`Select ${run.name} as Test ${testA ? "B" : "A"}`} disabled={!comparable(run) || run.id === testA?.id} onclick={()=>chooseForComparison(run)}>{run.name}</button>{:else}<button class="name" onclick={()=>openRun(run)}>{run.name}</button>{/if}{#if run.description}<small>{run.description}</small>{/if}</th>
          <td><ResultStatus precision={run.metricsPrecision} scriptErrors={run.scriptErrors} error={run.error} status={run.status} rules={run.thresholds} warmup={run.thresholdWarmupSeconds} limits={run.serverLimits} name={run.name} /></td>
          <td>{date(run.startedMs)}</td><td>{runTime(run)}</td><td>{number(run.maxVus)}</td><td>{number(run.totals?.requests.count)}</td><td>{number(run.totals?.requests.errors)}</td><td>{formatChartMetric(run.totals?.requests.avg,"ms",timingDigits(run.metricsPrecision ?? "milliseconds"))}</td><td>{formatChartMetric(run.totals?.requests.p95,"ms",timingDigits(run.metricsPrecision ?? "milliseconds"))}</td>
          {#if !comparing}<td><button aria-label={"Edit "+run.name} disabled={!editable(run)} onclick={()=>edit([run],run.status==="interrupted")}>{run.status==="interrupted" ? "Delete interrupted run…" : "Edit…"}</button></td>{/if}
        </tr>{/each}</tbody></table></div>
      {:else if testFilter || folderFilter}<p>No stored runs {testFilter ? `for ${testFilter}` : "in this folder"}.</p>
      {:else}<p>No stored runs yet. Import a result to view it here.</p>{/if}
    {:catch e}<p class="bad">{String(e)}</p>{/await}
  {/if}
</main>
{#if reportFile}<ReportSaved {api} file={reportFile} onClose={()=>reportFile=null}/>{/if}
{#if editing.length}<EditRun {api} {plan} {config} runs={editing} {deleting} onClose={()=>editing=[]} onSaved={saved}/>{/if}
<style>
  .actions {display:flex;gap:8px}
  .detail :global(.dropdown.export-menu) {width:8.5em}
  .detail :global(.dropdown.export-menu .value) {color:var(--text)}
  .sort-header {padding:0;min-height:0;border:0;background:transparent;color:inherit;font:inherit;font-weight:inherit;text-align:inherit;cursor:pointer;white-space:nowrap}
  .sort-header:hover {color:var(--text)}
  .list-header {flex-wrap:wrap;justify-content:flex-start;gap:8px 16px;margin-bottom:12px}
  .list-header [role=status] {color:var(--dim)}
  .list-header .actions {margin-left:auto}
  .compare-prompt {display:flex;flex-wrap:wrap;gap:6px 18px;padding:10px 12px;margin:0 0 10px;border:1px solid var(--line);border-radius:6px;background:var(--bg)}
  .runs tr.baseline,.runs tr.baseline:hover {background:var(--select)}
  .runs th:nth-child(2){text-align:left}.runs td:first-child,.runs th:first-child{width:1%;text-align:center}
  .filter { display:flex; align-items:center; gap:8px; }
  .history { overflow:auto; padding:24px clamp(16px,4vw,64px); background:var(--panel); min-width:0 }
  .history.detail { display:flex; flex-direction:column; min-height:0; padding:0; }
  .detail > p { margin:4px 14px; }
  .detail > header { padding-inline-end:14px }
  .run-heading { display:flex; flex:1 1 260px; align-items:baseline; flex-wrap:wrap; gap:2px 12px; min-width:0; padding:6px 0 6px 14px; overflow-wrap:anywhere }
  .run-heading h1 { margin:0; font-size:1rem }
  .run-heading span, .run-heading p { font-size:12px }
  .run-heading p { margin:0 }

  .dashboard { flex:1; min-height:0; margin:0; }
  header { display:flex;align-items:center;justify-content:space-between;gap:1rem }
  h1 { font-size:1.45rem;margin:.4em 0 }
  .scroll { overflow-x:auto } table { border-collapse:collapse;width:100%;font-variant-numeric:tabular-nums }
  th,td { text-align:right;padding:10px;border-bottom:1px solid var(--line);white-space:nowrap }
  th:first-child {text-align:left} thead th,small {color:var(--dim)} small {display:block;white-space:normal;font-weight:normal}
  .runs tbody tr {cursor:pointer}
  .runs tbody tr:has(.name:disabled) {cursor:default}
  .runs tbody tr:hover {background:var(--bg)}
  .runs th:nth-child(3),.runs td:nth-child(3) {text-align:center}
  .name {border:none;color:var(--accent);background:none;padding:0}
</style>
