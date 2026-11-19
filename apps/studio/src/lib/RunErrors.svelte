<script lang="ts">
  import DiffView from "./DiffView.svelte";
  import {compareDocuments} from "./compare-document";
  import type {Recorded} from "./recorded";
  import type {Backend,RunError} from "./backend";
  let {errors,api,plan}:{errors:RunError[];api:Backend|null;plan:string|null}=$props();
  let picked=$state.raw<RunError>();
  import {bodyFormat,prettyJson} from "./format-body";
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
  const diff=$derived(current && baseline && showDiff && (view==="request" || view==="response") ? compareDocuments(baseline,current,view) : null);
  const format=$derived(current?.responseBody ? bodyFormat(current.responseBody,current.responseHeaders ?? "") : null);
  const json=$derived.by(()=>{if(format!=="json")return null;try{return prettyJson(current!.responseBody!).text;}catch{return null;}});
  function modal(el:HTMLDialogElement){el.showModal();}
  function htmlPreview(source:string){
    // Parse into an inert template and render only static document content.
    const template=document.createElement("template");
    template.innerHTML=source;
    const allowed=new Set("article section main header footer div span p br h1 h2 h3 h4 h5 h6 b strong i em small pre code blockquote ul ol li table thead tbody tfoot tr th td hr dl dt dd".split(" "));
    template.content.querySelectorAll("script,style,template,iframe,object,noscript").forEach(n=>n.remove());
    for(const el of Array.from(template.content.querySelectorAll("*")).reverse()){
      if(!allowed.has(el.localName)){el.replaceWith(...el.childNodes);continue;}
      for(const attr of Array.from(el.attributes))el.removeAttribute(attr.name);
    }
    return '<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; style-src \'unsafe-inline\'"><style>body{font:14px system-ui;overflow-wrap:anywhere}pre{white-space:pre-wrap}table{border-collapse:collapse}td,th{padding:4px;border:1px solid #aaa}</style>'+template.innerHTML;
  }
  const html=$derived(format==="html" && current?.responseBody ? htmlPreview(current.responseBody) : "");

  const clock=(at:number)=>new Date(at).toLocaleTimeString(undefined,{hour12:false,hour:"2-digit",minute:"2-digit",second:"2-digit",fractionalSecondDigits:3});
</script>
<section aria-label="Latest errors">
  <h3>Latest errors</h3>
  {#if errors.length}
    <div class="history"><table><thead><tr><th>Time</th><th>Request</th><th>Status</th><th>Reason</th></tr></thead><tbody>
      {#each errors as error}
        <!-- svelte-ignore a11y_click_events_have_key_events (the request button handles keyboard activation) -->
        <tr class:chosen={current===error} onclick={()=>{picked=error;view="response";showDiff=true;}}><td>{clock(error.endMs)}</td><td><button aria-pressed={current===error}>{error.name}</button></td><td>{error.status || "—"}</td><td>{error.error}</td></tr>
      {/each}
    </tbody></table></div>
  {:else}<p>No request errors recorded.</p>{/if}
  {#if current}<dialog use:modal aria-label="Error details" oncancel={()=>picked=undefined}>
    <header><h3>{current.name}</h3><button onclick={()=>picked=undefined}>Close</button></header>
    <div class="panes">
      <article><label>View <select bind:value={view}><option value="request">Request</option><option value="response">Response</option>{#if html}<option value="html">HTML</option>{/if}{#if json!==null}<option value="json">JSON</option>{/if}</select></label>
        {#if view==="html"}<iframe title="HTML response" sandbox="" srcdoc={html}></iframe>
        {:else if view==="json"}<pre>{json}</pre>
        {:else}
          {#if current.rec}<label><input type="checkbox" bind:checked={showDiff}/>Compare with recording</label>
            {#if recordingError}<p>{recordingError}</p>{/if}
          {/if}
          {#if diff}<DiffView lines={diff.lines} layout="unified" label={view+" compared with recording"} dim={line=>diff!.volatile.has(line)}/>
          {:else}<h5>Headers</h5><pre>{(view==="request"?current.requestHeaders:current.responseHeaders) || "No headers captured"}</pre><h5>Body</h5><pre>{(view==="request"?current.requestBody:current.responseBody) || "No body captured"}</pre>{/if}
        {/if}
      </article>
      <aside><h4>Error details</h4><dl><dt>Code</dt><dd>{current.status || "—"}</dd><dt>Reason</dt><dd>{current.error || "—"}</dd><dt>Path / URL</dt><dd>{current.url || "—"}</dd><dt>Name</dt><dd>{current.name}</dd><dt>Response time</dt><dd>{current.ms.toLocaleString()} ms</dd>
      {#if (current.responseStats?.connectionMs ?? current.connectMs)!=null}<dt>Connect time</dt><dd>{(current.responseStats?.connectionMs ?? current.connectMs)?.toLocaleString()} ms</dd>{/if}
      <dt>Transaction</dt><dd>{current.transaction || "—"}</dd><dt>Timestamp</dt><dd>{new Date(current.endMs).toLocaleDateString()} {clock(current.endMs)}</dd></dl></aside>
    </div>
  </dialog>{/if}
</section>
<style>
  dialog{width:min(1160px,92vw);max-height:88vh;overflow:auto;border:1px solid var(--line);border-radius:8px;background:var(--panel);color:var(--text);padding:16px}dialog::backdrop{background:#0007}dialog header{display:flex;justify-content:space-between;gap:12px}dialog button{border:1px solid var(--line);padding:3px 8px;border-radius:4px}article label{display:inline-flex;align-items:center;gap:5px;margin:0 12px 6px 0}aside{min-width:0}iframe{width:100%;height:32vh;background:white;border:0}dialog pre{max-height:44vh}
  section{margin-top:16px;font-size:12px}h3,h4,h5{margin:6px 0}h5,dt,p{color:var(--dim)}.history{max-height:190px;overflow:auto}table{width:100%;border-collapse:collapse;text-align:left}th{background:var(--panel);position:sticky;top:0}td,th{padding:3px 6px;border-bottom:1px solid var(--line)}.chosen{background:var(--select)}button{border:0;padding:0;background:transparent;color:inherit;font:inherit}.panes{display:grid;grid-template-columns:minmax(0,3fr) minmax(160px,1fr);gap:8px;margin-top:8px}article{overflow:auto;padding:8px;border:1px solid var(--line);border-radius:5px;min-width:0}pre{max-height:165px;overflow:auto;white-space:pre-wrap;overflow-wrap:anywhere;font:11px var(--mono);user-select:text}dd{margin:2px 0 8px;overflow-wrap:anywhere;user-select:text}tr{cursor:pointer}
</style>
