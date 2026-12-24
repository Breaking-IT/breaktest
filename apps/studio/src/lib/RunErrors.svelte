<script lang="ts">
  import DiffView from "./DiffView.svelte";
  import {compareDocuments} from "./compare-document";
  import type {Recorded} from "./recorded";
  import type {Backend,MetricsPrecision,RunError,Screenshot} from "./backend";
  import ScreenshotView from "./ScreenshotView.svelte";
  import {connectTime,isTransactionError,millisText,reasonLine,storedScreenshot,typesText} from "./run-errors";
  // `types`: the errors chart's series the list is narrowed to (null: all); `onShowAll` clears them.
  let {errors,precision,api,plan,runId=null,zoomed=false,message="",types=null,onShowAll}:{zoomed?:boolean;message?:string;errors:RunError[];precision:MetricsPrecision;api:Backend|null;plan:string|null;runId?:string|null;types?:string[]|null;onShowAll?:()=>void}=$props();
  let picked=$state.raw<RunError>();
  import {prettyJson} from "./format-body";
  import {headerValue} from "./recorded";
  import {htmlPreview,responseViewFormat} from "./response-view";
  const current=$derived(picked);
  let view=$state<"request"|"response"|"html"|"json">("response");
  let baseline=$state.raw<Recorded|null>(null), recordingError=$state("");
  let showDiff=$state(true);
  $effect(()=>{
    const id=current?.rec;
    baseline=null; recordingError="";
    if(!id || !api || !plan)return;
    let active=true;
    api.recordedRead(plan,id).then(read=>{if(active)baseline=read;},err=>{if(active)recordingError=String(err);});
    return ()=>{active=false;};
  });
  // A failed browser transaction's screenshot, from the saved run its error belongs to.
  let shot=$state.raw<Screenshot|null>(null), shotState=$state<""|"loading"|"none"|"unsaved">("");
  $effect(()=>{
    const error=current, hash=error?.screenshotHash, at=error?.atUs;
    shot=null; shotState="";
    if(!error || !isTransactionError(error) || !hash || at==null)return;
    if(!api || !plan || !runId){shotState="unsaved";return;}
    let active=true;
    shotState="loading";
    api.historicalScreenshot(plan,runId,hash,at).then(found=>{if(!active)return;shot=found?storedScreenshot(found):null;shotState=found?"":"none";},()=>{if(active)shotState="none";});
    return ()=>{active=false;};
  });
  const rawSide=$derived(view==="request" || view==="response" ? view : null);
  const diff=$derived(current && !isTransactionError(current) && baseline && showDiff && rawSide ? compareDocuments(baseline,current,rawSide) : null);
  const format=$derived(current?.responseBody && !current.responseImage ? responseViewFormat(current.responseBody,headerValue((current.responseHeaders ?? "").split(/\r?\n/),"content-type")) : null);
  const json=$derived.by(()=>{if(format!=="json" || current?.responseBodyTruncated)return null;try{return prettyJson(current!.responseBody!).text;}catch{return null;}});
  function selectError(error: RunError) {
    picked=error;
    view="response";
    showDiff=true;
  }
  export function showLatest(name:string) {
    const latest=errors.filter(error=>error.name===name).sort((a,b)=>b.endMs-a.endMs)[0];
    if (!latest) return false;
    selectError(latest);
    return true;
  }
  function modal(el:HTMLDialogElement){el.showModal();}
  const html=$derived(view==="html" && format==="html" && current?.responseBody ? htmlPreview(current.responseBody) : "");

  const clock=(at:number)=>new Date(at).toLocaleTimeString(undefined,{hour12:false,hour:"2-digit",minute:"2-digit",second:"2-digit",fractionalSecondDigits:3});
</script>
<section aria-label="Latest errors">
  <h3>Latest errors{zoomed ? " in selected period" : ""}</h3>
  {#if types}<p class="filtered">Showing {typesText(types)} only · <button class="show-all" onclick={()=>onShowAll?.()}>Show all</button></p>{/if}
  {#if message}<p>{message}</p>{/if}
  {#if errors.length}
    <div class="history"><table><thead><tr><th>Time</th><th>Request</th><th>Code</th><th>Reason</th></tr></thead><tbody>
      {#each errors as error}
        <!-- svelte-ignore a11y_click_events_have_key_events (the request button handles keyboard activation) -->
        <tr class:chosen={current===error} onclick={()=>selectError(error)}><td>{clock(error.endMs)}</td><td><button aria-pressed={current===error}>{error.name}</button>{#if isTransactionError(error)} <span class="dim">transaction</span>{/if}</td><td>{error.status || error.errorType || "—"}</td><td title={error.error ?? undefined}>{reasonLine(error)}</td></tr>
      {/each}
    </tbody></table></div>
  {:else if !message}<p>{types ? `No ${typesText(types)} errors ${zoomed ? "in this period" : "recorded"}.` : zoomed ? "No request errors in this period." : "No request errors recorded."}</p>{/if}
  {#if current}<dialog use:modal aria-label="Error details" oncancel={()=>picked=undefined}>
    <header><h3>{current.name}</h3><button onclick={()=>picked=undefined}>Close</button></header>
    <div class="panes">
      {#if isTransactionError(current)}
      <article>
        <h5>Error</h5><pre class="error">{current.error || "—"}</pre>
        {#if current.url}<h5>Page</h5><p class="url">{current.url}</p>{/if}
        <h5>Screenshot</h5>
        {#if shot}<ScreenshotView screenshot={shot}/>
        {:else if shotState==="loading"}<p>Loading the screenshot…</p>
        {:else if shotState==="unsaved"}<p>The screenshot can be shown once the run is saved.</p>
        {:else if current.screenshotHash && shotState==="none"}<p>The results no longer hold this screenshot.</p>
        {:else}<p>No screenshot was taken of this page.</p>{/if}
      </article>
      <aside><h4>Error details</h4><dl><dt>Code</dt><dd>{current.errorType || "—"}</dd><dt>Reason</dt><dd>{reasonLine(current) || "—"}</dd><dt>Transaction</dt><dd>{current.name}</dd><dt>Page</dt><dd>{current.url || "—"}</dd>
      <dt>Timestamp</dt><dd>{new Date(current.endMs).toLocaleDateString()} {clock(current.endMs)}</dd></dl></aside>
      {:else}
      {@const connectMs = connectTime(current, precision)}
      <article>
        <div class="toolbar">
          <div class="views" role="group" aria-label="Message view">
            <button type="button" aria-pressed={view==="request"} onclick={() => view="request"}>Request</button>
            <button type="button" aria-pressed={view==="response"} onclick={() => view="response"}>Response</button>
            {#if format==="html"}<button type="button" aria-pressed={view==="html"} onclick={() => view="html"}>HTML View</button>{/if}
            {#if json!==null}<button type="button" aria-pressed={view==="json"} onclick={() => view="json"}>JSON View</button>{/if}
          </div>
          {#if rawSide && current.rec}<label><input type="checkbox" bind:checked={showDiff}/>Compare with recording</label>{/if}
        </div>
        {#if view==="html"}<iframe title="HTML response" sandbox="" srcdoc={html}></iframe>
        {:else if view==="json"}<pre>{json}</pre>
        {:else}
          {#if current.rec && recordingError}<p>{recordingError}</p>{/if}
          {#if diff}<DiffView lines={diff.lines} layout="unified" label={view+" compared with recording"} dim={line=>diff!.volatile.has(line)}/>
          {:else}<h5>Headers</h5><pre>{(view==="request"?current.requestHeaders:current.responseHeaders) || "No headers captured"}</pre><h5>Body</h5><pre>{view === "request" ? current.requestBody || "No request body captured" : current.responseBody ?? (runId ? "No saved response body. To keep them in future runs, turn on “Save failed response bodies” in the test’s settings." : "No response body captured")}</pre>{/if}
        {/if}
      </article>
      <aside><h4>Error details</h4><dl><dt>Code</dt><dd>{current.status || current.errorType || "—"}</dd><dt>Reason</dt><dd>{current.error || "—"}</dd><dt>Path / URL</dt><dd>{current.url || "—"}</dd><dt>Name</dt><dd>{current.name}</dd><dt>Response time</dt><dd>{millisText(current.ms)}</dd>
      {#if connectMs != null}<dt>Connect time</dt><dd>{millisText(connectMs)}</dd>{/if}
      <dt>Transaction</dt><dd>{current.transaction || "—"}</dd><dt>Timestamp</dt><dd>{new Date(current.endMs).toLocaleDateString()} {clock(current.endMs)}</dd></dl></aside>
      {/if}
    </div>
  </dialog>{/if}
</section>
<style>
  dialog{width:min(1160px,92vw);max-height:88vh;overflow:auto;border:1px solid var(--line);border-radius:8px;background:var(--panel);color:var(--text);padding:16px}dialog::backdrop{background:#0007}dialog header{display:flex;justify-content:space-between;gap:12px}dialog button{border:1px solid var(--line);padding:3px 8px;border-radius:4px}article label{display:inline-flex;align-items:center;gap:5px}aside{min-width:0}iframe{width:100%;height:32vh;background:white;border:0}dialog pre{max-height:44vh}
  .toolbar{display:flex;flex-wrap:wrap;align-items:center;gap:8px 12px;margin-bottom:8px}
  .views{display:flex;flex-wrap:wrap;gap:2px;padding:2px;border:1px solid var(--line);border-radius:6px;background:var(--bg)}
  .views button{border:0;white-space:nowrap}
  .views button[aria-pressed="true"]{background:var(--select);font-weight:600}
  section{margin-top:16px;font-size:12px}h3,h4,h5{margin:6px 0}h5,dt,p{color:var(--dim)}.history{max-height:190px;overflow:auto}table{width:100%;border-collapse:collapse;text-align:left}th{background:var(--panel);position:sticky;top:0}td,th{padding:3px 6px;border-bottom:1px solid var(--line)}.chosen{background:var(--select)}button{border:0;padding:0;background:transparent;color:inherit;font:inherit}.panes{display:grid;grid-template-columns:minmax(0,3fr) minmax(160px,1fr);gap:8px;margin-top:8px}article{overflow:auto;padding:8px;border:1px solid var(--line);border-radius:5px;min-width:0}pre{max-height:165px;overflow:auto;white-space:pre-wrap;overflow-wrap:anywhere;font:11px var(--mono);user-select:text}dd{margin:2px 0 8px;overflow-wrap:anywhere;user-select:text}tr{cursor:pointer}pre.error{color:var(--bad);max-height:30vh}.url{font:11px var(--mono);overflow-wrap:anywhere;user-select:text;margin:2px 0 8px}td .dim{color:var(--dim);margin-left:6px}.filtered{margin:2px 0 6px}.show-all{color:var(--accent);cursor:pointer}.show-all:hover,.show-all:focus-visible{text-decoration:underline}
</style>
