<script lang="ts">
  import { onMount } from "svelte";
  import { formatDuration } from "./load-model";
  import EditRun from "./EditRun.svelte";
  import Dropdown from "./Dropdown.svelte";
  import ResultStatus from "./ResultStatus.svelte";
  import Results from "./Results.svelte";
  import type { Backend, RunDetail, RunRecord, RawPoint, ScatterSeries } from "./backend";
  let {api, plan, tests, revision}: {api:Backend; plan:string; tests:string[]; revision:number} = $props();
  let transferring = $state(false), transferError = $state("");
  async function importRun() {
    if (transferring) return;
    transferring = true; transferError = ""; notice = "";
    try {
      const record = await api.importResult(plan);
      if (record) { checked=[]; testFilter=""; refresh++; openRun(record); }
    } catch (e) { transferError = String(e); }
    finally { transferring = false; }
  }
  let refresh = $state(0), selected = $state<RunRecord|null>(null);
  let testFilter = $state("");
  let checked = $state<string[]>([]), editing = $state<RunRecord[]>([]), deleting = $state(false);
  let notice = $state("");
  function edit(runs: RunRecord[], remove = false) { editing = runs; deleting = remove; notice = ""; }
  function saved(message: string) { editing = []; checked = []; notice = message; refresh++; }
  function editable(run: RunRecord) { return run.status !== "unfinalized" && run.status !== "unreadable"; }
  function filterOptions(runs: RunRecord[]) {
    const counts = new Map(tests.map(test => [test, 0]));
    for (const {test} of runs) if (test) counts.set(test, (counts.get(test) ?? 0) + 1);
    return [{value:"", label:`All tests (${runs.length})`},
      ...Array.from(counts, ([value,count]) => ({value,label:`${value} (${count})`}))];
  }
  const list = $derived.by(() => { void revision; void refresh; return api.history(plan); });
  function currentRunId(): string | null {
    const entry = window.history.state?.studioResult;
    return entry?.plan === plan ? entry.id : null;
  }

  function openRun(run: RunRecord) {
    window.history.pushState({ ...window.history.state, studioResult: { plan, id: run.id } }, "");
    selected = run;
  }

  function restoreSelection() {
    const id = currentRunId();
    selected = null;
    if (id) list.then(runs => {
      if (currentRunId() === id) selected = runs.find(run => run.id === id) ?? null;
    }).catch(() => {}); // The list view displays history lookup errors.
  }
  onMount(restoreSelection);

  function backToList() {
    if (selected && currentRunId() === selected.id) window.history.back();
  }

  function handleBackKey(event: KeyboardEvent) {
    if (!selected || event.defaultPrevented || event.shiftKey || event.ctrlKey) return;
    if (event.target instanceof Element && event.target.closest("input, textarea, select, [contenteditable=true]")) return;
    const back = event.altKey ? event.key === "ArrowLeft"
      : event.metaKey ? event.key === "[" || event.code === "BracketLeft" || event.key === "ArrowLeft"
      : event.key === "Backspace" || event.key === "BrowserBack";
    if (back) {
      event.preventDefault();
      if (!event.repeat) backToList();
    }
  }

  let mouseBackPressed = false;
  function handleBackMouse(event: MouseEvent) {
    if (event.button !== 3) return;
    if (event.type === "mousedown") mouseBackPressed = selected !== null;
    if (!mouseBackPressed) return;
    event.preventDefault();
    if (event.type === "mouseup") backToList();
    if (event.type === "auxclick") mouseBackPressed = false;
  }
  let data = $state.raw<RunDetail | null>(null);
  let loadError = $state("");
  $effect(() => {
    const record = selected;
    data = null;
    loadError = "";
    if (!record?.totals) return;
    let current = true;
    api.runDetail(plan, record.id).then(result => {
      if (current) data = result;
    }).catch(error => { if (current) loadError = String(error); });
    return () => { current = false; };
  });
  const number = (n:number|null|undefined) => n == null ? "—" : n.toLocaleString(undefined,{maximumFractionDigits:2});
  const date = (ms:number) => Number.isFinite(ms) ? new Date(ms).toLocaleString() : "—";
  function runTime(run: RunRecord) {
    const seconds = run.seconds ?? (run.endedMs == null ? undefined : (run.endedMs - run.startedMs) / 1000);
    return seconds != null && Number.isFinite(seconds) && seconds >= 0 ? formatDuration(seconds) : "—";
  }
  const fields = [["count","Count"],["errors","Errors"],["min","Min"],["avg","Avg"],["p50","P50"],["p75","P75"],
    ["p90","P90"],["p95","P95"],["p99","P99"],["max","Max"]] as const;
  const groups = ["requests","transactions"] as const;
  let rawPoints = $state.raw(new Map<string,RawPoint[]>());
  let scatterMessage = $state("");
  let scatterVersion = 0;
  function selectScatter(key:string|null,range?:[number,number]) {
    const version=++scatterVersion;
    if (!selected || !key) { rawPoints=new Map(); return; }
    if (!rawPoints.has(key)) rawPoints=new Map();
    scatterMessage="Loading stored samples…";
    api.historicalScatter(plan,selected.id,JSON.parse(key) as ScatterSeries,range).then(points=>{
      if(version!==scatterVersion) return;
      rawPoints=new Map([[key,points]]);
      scatterMessage="No raw samples are available for this series.";
    }).catch(error=>{if(version===scatterVersion) { rawPoints=new Map(); scatterMessage=String(error); }});
  }
</script>

<svelte:window onpopstate={restoreSelection} onkeydown={handleBackKey}
  onmousedown={handleBackMouse} onmouseup={handleBackMouse} onauxclick={handleBackMouse} />

<main class="history" class:detail={selected !== null}>
  {#snippet heading(run: RunRecord)}
    <div class="run-heading">
      <h1>{run.name}</h1>
      <span class="dim">{date(run.startedMs)}{run.test && run.test !== run.name ? " · " + run.test : ""} · {run.status} · {number(run.maxVus)} peak VUs</span>
      {#if run.description}<p>{run.description}</p>{/if}
    </div>
  {/snippet}
  {#snippet allRuns()}<button onclick={backToList}>All runs</button>{/snippet}
  {#if transferError}<p class="bad" role="alert">{transferError}</p>{/if}
  {#if selected}
    {#if !selected.totals || loadError}<header>{@render heading(selected)}{@render allRuns()}</header>{/if}
    {#if selected.error}<p class="bad">{selected.error}</p>{/if}
    {#if loadError}<p class="bad">{loadError}</p>
    {:else if selected.totals}
      {#key selected.id}
        <div class="dashboard" aria-busy={!data}>
          <Results {api} {plan} mode="run" running={false} onNavigate={()=>{}} onScatter={selectScatter}
            history={{id:selected.id,rawCleared:selected.rawCleared,peakVus:selected.maxVus,status:selected.status,intervalSeconds:data?.intervalSeconds ?? 1,seconds:selected.seconds,loading:!data}}
            {rawPoints} {scatterMessage} runStartMs={data?.startMs ?? selected.startedMs} ticks={data?.ticks ?? []} summary={data?.summary ?? null}
            runErrors={data?.runErrors ?? []} samples={[]} pending={[]} phase="" logs={[]} exitCode={undefined}>
            {#snippet historyHeading()}{#if selected}{@render heading(selected)}{/if}{/snippet}
            {#snippet historyAction()}{@render allRuns()}{/snippet}
            {#snippet finalStatistics()}
              {#if data}<details class="final-stats"><summary>Final statistics</summary>
                {#each groups as group}
                  {#if data.finalStatistics[group].length}
                    <h3>{group==="requests" ? "Requests" : "Transactions"}</h3>
                    <p class="dim">Response times in milliseconds · {number(selected?.totals?.[group].maxRpm)} peak passed per minute</p>
                    <div class="scroll"><table>
                      <thead><tr><th>Name</th>{#each fields as [,label]}<th>{label}</th>{/each}</tr></thead>
                      <tbody><tr><th>Overall</th>{#each fields as [field]}<td>{number(selected?.totals?.[group][field])}</td>{/each}</tr>
                        {#each data.finalStatistics[group] as row}<tr><th>{row.parent ? row.parent+" / " : ""}{row.name}</th>{#each fields as [field]}<td>{number(row[field])}</td>{/each}</tr>{/each}
                      </tbody>
                    </table></div>
                  {/if}
                {/each}
              </details>{/if}
            {/snippet}
          </Results>
        </div>
      {/key}
    {:else}<p>Final statistics are unavailable for this run.</p>{/if}
  {:else}
    <header><h1>Results</h1><div class="actions">
      <button onclick={importRun} disabled={transferring}>{transferring ? "Importing…" : "Import result…"}</button>
      <button onclick={() => refresh++}>Refresh</button>
    </div></header>
    {#await list}<p>Loading runs…</p>
    {:then runs}
      {@const filtered = testFilter ? runs.filter(run => run.test === testFilter) : runs}
      {@const available = filtered.filter(editable)}
      {@const chosen = available.filter(run => checked.includes(run.id))}
      <div class="tools"><label class="filter">Test <Dropdown aria-label="Filter by test" value={testFilter} onchange={v=>{testFilter=v;checked=[];notice="";}} options={filterOptions(runs)} /></label>
        {#if chosen.length}<button onclick={()=>edit(chosen,true)}>Delete selected ({chosen.length})…</button>{/if}
        {#if notice}<span role="status">{notice}</span>{/if}
      </div>
      {#if filtered.length}<div class="scroll"><table class="runs"><thead><tr><th><input type="checkbox" aria-label="Select all visible runs" disabled={!available.length} checked={available.length > 0 && chosen.length===available.length} indeterminate={chosen.length>0 && chosen.length<available.length} onchange={e=>checked=e.currentTarget.checked ? available.map(r=>r.id) : []}/></th><th>Run</th><th>Status</th><th>Started</th><th>Total run time</th><th>Peak VUs</th><th>Samples</th><th>Errors</th><th>Avg (ms)</th><th>P95 (ms)</th><th aria-label="Actions"></th></tr></thead>
        <tbody>{#each filtered as run (run.id)}<tr>
          <td><input type="checkbox" aria-label={"Select "+run.name} disabled={!editable(run)} bind:group={checked} value={run.id}/></td>
          <th><button class="name" onclick={()=>openRun(run)}>{run.name}</button>{#if run.description}<small>{run.description}</small>{/if}</th>
          <td><ResultStatus status={run.status} rules={run.thresholds} name={run.name} /></td>
          <td>{date(run.startedMs)}</td><td>{runTime(run)}</td><td>{number(run.maxVus)}</td><td>{number(run.totals?.requests.count)}</td><td>{number(run.totals?.requests.errors)}</td><td>{number(run.totals?.requests.avg)}</td><td>{number(run.totals?.requests.p95)}</td><td><button aria-label={"Edit "+run.name} disabled={!editable(run)} onclick={()=>edit([run],run.status==="interrupted")}>{run.status==="interrupted" ? "Delete interrupted run…" : "Edit…"}</button></td>
        </tr>{/each}</tbody></table></div>
      {:else if testFilter}<p>No stored runs for {testFilter}.</p>
      {:else}<p>No stored runs yet. Import a result to view it here.</p>{/if}
    {:catch e}<p class="bad">{String(e)}</p>{/await}
  {/if}
</main>
{#if editing.length}<EditRun {api} {plan} runs={editing} {deleting} onClose={()=>editing=[]} onSaved={saved}/>{/if}
<style>
  .actions {display:flex;gap:8px}
  .tools {display:flex;gap:14px;align-items:center;flex-wrap:wrap}.tools [role=status]{color:var(--dim)}
  .runs th:nth-child(2){text-align:left}.runs td:first-child,.runs th:first-child{width:1%;text-align:center}
  .filter { display:flex; align-items:center; gap:8px; margin:12px 0; }
  .history { overflow:auto; padding:24px clamp(16px,4vw,64px); background:var(--panel); min-width:0 }
  .history.detail { display:flex; flex-direction:column; min-height:0; padding:0; }
  .detail > p { margin:4px 14px; }
  .detail > header { padding-inline-end:14px }
  .run-heading { display:flex; flex:1 1 320px; align-items:baseline; flex-wrap:wrap; gap:2px 12px; min-width:0; padding:6px 0 6px 14px; overflow-wrap:anywhere }
  .run-heading h1 { margin:0; font-size:1rem }
  .run-heading span, .run-heading p { font-size:12px }
  .run-heading p { flex-basis:100%; margin:0 }

  .dashboard { flex:1; min-height:0; margin:0; }
  header { display:flex;align-items:center;justify-content:space-between;gap:1rem }
  h1 { font-size:1.45rem;margin:.4em 0 }
  .scroll { overflow-x:auto } table { border-collapse:collapse;width:100%;font-variant-numeric:tabular-nums }
  th,td { text-align:right;padding:10px;border-bottom:1px solid var(--line);white-space:nowrap }
  th:first-child {text-align:left} thead th,small {color:var(--dim)} small {display:block;white-space:normal;font-weight:normal}
  .final-stats {margin:14px 0;font-size:12px;}
  .final-stats summary {cursor:pointer;}
  .name {border:none;color:var(--accent);background:none;padding:0}
</style>
