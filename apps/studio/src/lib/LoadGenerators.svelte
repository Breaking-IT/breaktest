<script lang="ts">
 import { awsLocation, unregisteredMachines } from "./cloud-startup.ts";
 import { onDestroy } from "svelte";
 import GeneratorAssignments from "./GeneratorAssignments.svelte";
 import GeneratorEditor from "./GeneratorEditor.svelte";
 import CloudGenerators from "./CloudGenerators.svelte";
 import type { Endpoint, GeneratorSession } from "./generators.svelte";
 import GeneratorCapabilities from "./GeneratorCapabilities.svelte";
 import { SvelteSet } from "svelte/reactivity";
 import { locationGroups, loadShares, parseWeight, groupSelection, generatorIPs } from "./generator-selection";
 import GeneratorCommand from "./GeneratorCommand.svelte";
 let {session:s,showResults,refresh}:{session:GeneratorSession;showResults:()=>void;refresh:()=>Promise<void>}=$props();
 let dialog:HTMLDialogElement;
 let weightDraft=$state<{id:string; text:string}>();
 let reveal=$state(false);
 let now=$state(Date.now());
 $effect(()=>{const timer=setInterval(()=>now=Date.now(),30_000);return ()=>clearInterval(timer);});
 const timeLimit=$derived(s.timeLimit(now));
 let editShared=$state(false);
 let page=$state<"test"|"connections"|"cloud">("test");
 let editor=$state<{id?:string; endpoint?:Endpoint; adding:boolean; direct:boolean; cloud?:boolean}>();
 const liveByLabel=$derived(new Map(Object.values(s.peers).map(g=>[g.connection,g])));
 const knownByLabel=$derived(new Map(Object.values(s.known).map(g=>[g.connection,g])));
 const labels=$derived(new Set([...s.settings.outgoing.map(e=>e.label),...Object.keys(s.cloud.machines)]));
 const known=$derived(Object.keys(s.known).filter(id=>{
   const label=s.known[id].connection;
   return label==="incoming" ? s.settings.incoming.enabled :
     !!label && labels.has(label) && !liveByLabel.has(label);
 }));
 const ids=$derived([...new Set([...Object.keys(s.peers),...known,...Object.keys(s.options.targets)])].sort());
 const selected=$derived(Object.keys(s.options.targets));
 const onlyLocal=$derived(selected.length===1 && selected[0]==="local");
 const pendingAWS=$derived(unregisteredMachines(s.cloud.machines,id=>liveByLabel.has(id)||knownByLabel.has(id)));
 const requesting=$derived(s.cloud.batch?.ids===null ? s.cloud.batch.count : 0);
 const launchLocation=$derived(awsLocation(s.cloud.region));
 const pendingRegions=$derived(new Set(pendingAWS.map(m=>awsLocation(m.region))));
 const groups=$derived.by(()=>{
   const locations=locationGroups(ids,s.options,id=>(s.peers[id]??s.known[id])?.location);
   const extra=new Set(pendingRegions);
   if (requesting) extra.add(launchLocation);
   for (const location of extra)
     if (!locations.some(([name])=>name===location)) locations.unshift([location,[]]);
   return locations;
 });
 const expanded=new SvelteSet<string>();
 $effect(()=>{
   if (s.cloud.batch) expanded.add(launchLocation);
   for (const location of pendingRegions) expanded.add(location);
 });
 function showGenerators() {
   expanded.add(launchLocation);
   dialog.close();
 }
 const ips=$derived(generatorIPs(ids,s.peers));
 let feedback=$state("");
 let clearFeedback:ReturnType<typeof setTimeout>;
 onDestroy(()=>clearTimeout(clearFeedback));
 async function copyIPs(){
   try {
     await navigator.clipboard.writeText(ips);
     feedback="Copied to clipboard";
   } catch {
     feedback="Clipboard unavailable";
   }
   clearTimeout(clearFeedback);
   clearFeedback=setTimeout(()=>feedback="",1800);
 }
 const shares=$derived(loadShares(selected,s.options.targets));
 const incoming=$derived(s.settings.incoming);
 function endpointHost(url:string){
   try { return new URL(url).host; } catch { return "Invalid endpoint"; }
 }
 function manage(id?:string){
   page=s.enabled?"test":"connections";
   reveal=false;
   editShared=false;
   editor=undefined;
   if(id){
     const connection=(s.peers[id]??s.known[id])?.connection;
     const endpoint=s.settings.outgoing.find(e=>e.label===connection);
     editor={id,endpoint,adding:false,direct:true};
   }
   dialog.showModal();
   dialog.scrollTop=0;
   void s.send({type:"status"});
   if(!id&&!incoming.token)void s.send({type:"token"});
 }
 function addGenerator(){
   editor={adding:true,direct:false,endpoint:{
     label:crypto.randomUUID(),url:"",token:"",shared:!!s.settings.shared,proxy:"",insecure:false
   }};
   dialog.scrollTop=0;
 }
 function finishEditor(saved:boolean){
   if(editor?.direct || (saved && editor?.adding))dialog.close();
   else if(saved)page="connections";
   editor=undefined;
   dialog.scrollTop=0;
 }
 function capacity(cpu:number,memory:number){
   const gib=memory/1073741824;
   return [cpu?Number(cpu.toFixed(2))+" CPU":"",memory?Number(gib.toFixed(1))+" GiB":""].filter(Boolean).join(" · ");
 }
 let previewLimit=$state(40);
</script>
{#snippet refreshButton()}
 <button type="button" class="refresh" title="Refresh load generator connections" aria-label="Refresh load generator connections"
   disabled={!s.loaded || s.busy || s.refreshing} onclick={()=>s.refreshConnections()}>
   <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
     <path d="M20 6v5h-5M4 18v-5h5M20 11a8 8 0 0 0-14-4M4 13a8 8 0 0 0 14 4"/>
   </svg>
 </button>
{/snippet}
{#snippet cloudIcon()}<svg width="17" height="17" viewBox="0 0 24 24" stroke="currentColor" stroke-width="1.7" fill="none" aria-hidden="true"><path d="M6 19a5 5 0 0 1-.7-10A7 7 0 0 1 19 10a4.5 4.5 0 0 1 0 9Z"/></svg>{/snippet}
{#snippet plusIcon()}<svg width="16" height="16" viewBox="0 0 16 16" stroke="currentColor" stroke-linecap="round" stroke-width="1.7" aria-hidden="true"><path d="M2.5 8h11M8 2.5v11"/></svg>{/snippet}
<section>
 <div class="top toolbar">
  <strong>Load generators</strong>
  {#if !s.busy}
   <button type="button" aria-haspopup="dialog" disabled={!s.loaded} onclick={()=>{manage();page="cloud"}} title="Launch an AWS load generator">{@render cloudIcon()} Cloud</button>
   <button type="button" aria-haspopup="dialog" disabled={!s.loaded} onclick={()=>{manage();page="connections";addGenerator()}} title="Add a load generator">{@render plusIcon()} Add</button>
   {@render refreshButton()}
  {/if}
  <button type="button" aria-haspopup="dialog" disabled={!s.loaded||s.busy} onclick={()=>manage()}>Configure</button>
 </div>
 {#if !s.busy}
   {#if s.cloud.error}<small class="bad" role="alert">{s.cloud.error}</small>{/if}
   {#if timeLimit}<small class="warn" role="status">{timeLimit}</small>{/if}
   {#if s.cloud.pending && !requesting}<small role="status">{s.cloud.pending}</small>{/if}
   {#if Object.keys(s.cloud.machines).length}
     {@const total=Object.keys(s.cloud.machines).length}
     {@const failed=Object.values(s.cloud.machines).some(m=>m.error)}
     <small role="status" class:warn={failed}>EC2 · {s.cloud.connected} of {total} connected{failed?" · Check Cloud for errors":""}</small>
   {/if}
   {#if s.pendingConnections.length}
     {@const failed=s.pendingConnections.filter(e=>s.connectionErrors[e.label]).length}
     <small role="status" class:warn={failed>0}>
       {#if failed}{failed} failed · Check Connections in Configure.
       {:else}Connecting to {s.pendingConnections.length}…{/if}
     </small>
   {/if}
   <div class="workers">
     {#each groups as [location,members] (location)}
       {@const name=location || "Unassigned"}
       {@const group=groupSelection(members,s.options.targets,s.peers)}
       {@const folded=!expanded.has(location)}
       {@const pending=pendingAWS.filter(m=>awsLocation(m.region)===location)}
       {@const starting=(location===launchLocation ? requesting : 0)+pending.filter(m=>m.waiting && !m.stopping).length}
       <div class="location">
         <input type="checkbox" aria-label={"All generators in "+name} checked={group.all}
           indeterminate={group.partial} disabled={(!group.count&&!group.available.length) || (onlyLocal && group.all && members.includes("local"))}
           onchange={e=>s.toggle(e.currentTarget.checked?group.available:members,e.currentTarget.checked)}/>
         <button type="button" aria-expanded={!folded} onclick={()=>folded?expanded.add(location):expanded.delete(location)}>
           <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true"><path d="M5 2.5 10.5 8 5 13.5" stroke="currentColor" stroke-width="1.7" fill="none"/></svg>
           <strong>{name}</strong>
           {#if members.length}<small>{group.count} / {members.length} selected</small>{/if}
           {#if starting}<small class="warn">{starting} pending</small>{/if}
           {#if pending.some(m=>!m.waiting && !m.stopping)}<small class="bad">Check connection</small>{/if}
         </button>
       </div>
       {#if !folded}
         {#if location===launchLocation && requesting}
           <div class="pending" role="status"><span class="dot busy"></span><strong>Pending</strong>{s.cloud.pending}</div>
         {/if}
         {#each pending as machine (machine.instance)}
           <div class="pending">
             <span class="dot" class:busy={machine.waiting}></span>
             <strong>{machine.ip ?? machine.instance}</strong>
             <small>{machine.size}{machine.ip ? " · "+machine.instance : ""}</small>
             <span class:warn={machine.waiting} class:bad={!machine.stopping&&!machine.waiting}>
               {machine.stopping?"Terminating…":machine.waiting?"Pending · "+machine.status:"Offline"}
             </span>
             {#if !machine.stopping && !machine.waiting}
               <button type="button" onclick={()=>{manage();page="cloud"}}>Check Cloud</button>
             {/if}
           </div>
         {/each}
     {#each members as id (id)}
       {@const g=s.peers[id]}
       {@const info=g??s.known[id]}
       {@const active=Object.hasOwn(s.options.targets,id)}
       {@const weight=s.options.targets[id]?.weight??s.options.inactive[id]?.weight??1}
       {@const status=!g?"Offline":g.busy?"Busy":"Connected"}
       <div class="worker" class:active>
        <label>
         <input type="checkbox" checked={active} disabled={(onlyLocal && id==="local") || (!active&&(!g||g.busy))} onchange={e=>s.toggle([id],e.currentTarget.checked)}/>
         <span class="dot" class:online={status==="Connected"} class:busy={status==="Busy"} role="img" aria-label={status} title={status}></span>
         <strong title={info?.ip??id}>{info?.ip??id}</strong>
         <small title={id}>{info?.ip&&info.ip!==id?id:id==="local"?"This computer":""}</small>
         {#if status!=="Connected"}<small class:warn={g?.busy}>{status}</small>{/if}
        </label>
        <small class="capacity">{info?capacity(info.cpu,info.memory):"—"}</small>
        {#if info}<GeneratorCapabilities browser={info.browser}/>{/if}
        <label class="weight">Weight
          <input type="text" inputmode="decimal" disabled={!active} aria-label={"Weight for "+id}
            value={weightDraft?.id===id?weightDraft.text:String(weight)}
            oninput={e=>{
              const text=e.currentTarget.value;
              weightDraft={id,text};
              const next=parseWeight(text);
              if (next===undefined || next===weight) return;
              s.options.targets[id].weight=next;
              s.save();
            }}
            onblur={()=>weightDraft=undefined}
            onkeydown={e=>{if(e.key==="Enter"){e.preventDefault();e.currentTarget.blur()}}}/>
        </label>
        <output aria-label={"Load share for "+id}>{shares.get(id)??"—"}</output>
        <button type="button" class="gear ghost" title={"Configure "+id} aria-label={"Configure "+id}
          aria-haspopup="dialog" onclick={()=>manage(id)}>
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round" aria-hidden="true">
            <path d="M10 2h4l.6 2.5 2 .9 2.3-1.3 2.9 3-1.4 2.2.9 2.1 2.2.6v3.8l-2.5.7-.9 2 1.3 2.3-2.9 2.9-2.2-1.3-2.1.8-.6 2.5H10l-.6-2.5-2.1-.8-2.2 1.3-2.9-2.9 1.3-2.3-.9-2-2.5-.7V12l2.5-.6.9-2.1-1.3-2.2 2.9-3 2.2 1.3 2.1-.9Z" transform="translate(2 0) scale(.84)"/>
            <circle cx="12" cy="12" r="3.5"/>
          </svg>
        </button>
       </div>
     {/each}
       {/if}
     {/each}
   </div>
   {#if !s.error && s.problem}
     <small class="bad">{s.problem}</small>
   {/if}
 {/if}
 {#if s.notice}<p class="warn">{s.notice}</p>{/if}
 {#if s.error}<p role="alert">{s.error}
   {#if s.enabled && !s.inspected}<button type="button" onclick={refresh}>Retry</button>{/if}
 </p>{/if}
 {#if s.result}<p>{s.result.name} · {s.result.status} · {s.result.totals?.requests.count??0} requests <button type="button" onclick={showResults}>View results</button></p>{/if}
</section>
<dialog class:compact={!editor&&page==="connections"} class:wide={!editor || editor.cloud} bind:this={dialog} aria-label={editor?.adding?"Add load generator":editor?.id?"Configure "+editor.id:"Load generators"} onclose={()=>{editor=undefined;page="test"}} onkeydown={e=>{if(e.key==="Enter" && e.target instanceof HTMLInputElement)e.preventDefault()}}>
 {#if editor}
   {#if editor.adding}
     <div class="top">
       <h2>Add load generator</h2>
       <button type="button" onclick={()=>dialog.close()}>Close</button>
     </div>
     <div class="tabs">
       <button type="button" aria-pressed={!editor.cloud} onclick={()=>{if(editor)editor.cloud=false}}>Connect by IP or hostname</button>
       <button type="button" aria-pressed={!!editor.cloud} onclick={()=>{if(editor)editor.cloud=true}}>{@render cloudIcon()} Cloud</button>
     </div>
   {/if}
   {#if editor.cloud}<CloudGenerators session={s} onfinish={showGenerators}/>{/if}
   <div hidden={editor.cloud}>
     <GeneratorEditor session={s} id={editor.id} endpoint={editor.endpoint} adding={editor.adding}
       cancel={()=>finishEditor(false)} done={()=>finishEditor(true)}/>
   </div>
 {:else}
 <div class="top">
   <h2>Load generators</h2>
   <div class="copy">
     <button type="button" disabled={!ips} onclick={copyIPs} title="Copy all connected generator IPs, one per line">Copy IPs</button>
     <span role="status">{feedback}</span>
   </div>
   <button type="button" onclick={addGenerator} title="Add a load generator">
     {@render plusIcon()}
     Add generator
   </button>
   <button type="button" onclick={()=>dialog.close()}>Close</button>
 </div>
 {#if s.error}<p role="alert">{s.error}</p>{/if}
 <div class="tabs">
   <button type="button" aria-pressed={page==="test"} onclick={()=>page="test"}>Flow settings</button>
   <button type="button" aria-pressed={page==="connections"} onclick={()=>page="connections"}>Connections</button>
   <button type="button" aria-pressed={page==="cloud"} onclick={()=>page="cloud"}>
     {@render cloudIcon()}
     Cloud
   </button>
 </div>
 {#if page==="cloud"}
   <CloudGenerators session={s} onfinish={showGenerators}/>
 {:else if page==="test"}
   {#if !s.enabled}
     <p class="dim">Select a generator besides this computer on the Run screen to set weights and assign flows.</p>
   {:else}
     {#if s.problem}<small class="bad">{s.problem}</small>{/if}
   {#if s.inspected}
     <GeneratorAssignments session={s}/>
   {:else if !s.error}
     <p class="dim">Loading flows…</p>
   {/if}
   {#if s.inspected}
   {#if s.files.length}
   <details open><summary>CSV files · {s.files.length}</summary>
       {#each s.files as file}
        <div class="top"><span>{file}</span>
          <label><input type="checkbox" bind:checked={s.options.csv[file].split} onchange={()=>s.save()}/> Split</label>
          <label><input type="checkbox" bind:checked={s.options.csv[file].shuffle} onchange={()=>s.save()}/> Shuffle</label>
        </div>
       {/each}
     </details>
   {/if}
   {/if}
   <div class="top">
     <button type="button" onclick={refresh}>Refresh assignments</button>
     <button type="button" disabled={!s.ready} onclick={()=>s.start("","",true)}>Preview allocation</button>
   </div>
   {#if s.preview.length}
     <div class="flow">
       <strong>Planned allocation</strong>
       {#each s.preview.slice(0,previewLimit) as entry}
         <p>{entry.label} · {entry.id} · {entry.load}</p>
       {/each}
       {#if previewLimit<s.preview.length}<button type="button" onclick={()=>previewLimit+=40}>Show more ({previewLimit} of {s.preview.length})</button>{/if}
     </div>
   {/if}
   {/if}
 {:else}
 <div class="top subsection"><h3>Connections</h3>{@render refreshButton()}</div>
 {#if Object.keys(s.cloud.machines).length}<CloudGenerators session={s} listOnly/>{/if}
 <details>
   <summary>Connected generators · {Object.keys(s.peers).length}</summary>
 <div class="connections">
 {#each Object.values(s.peers) as g (g.id)}
  <div class="connection" title={g.listenAddress??g.connection}>
   <strong>{g.ip??g.id}</strong><small>{g.ip!==g.id?g.id:""}</small>
   <span>{g.location}</span><small>{g.os} · bt {g.version}</small>
   <small>{capacity(g.cpu,g.memory)}</small>
   <GeneratorCapabilities browser={g.browser}/>
   {#if s.peers.local&&g.version!==s.peers.local.version}<small class="warn">Version mismatch</small>{/if}
  </div>
 {/each}
 </div>
 </details>
 <div class="top subsection">
   <h3>Outgoing · {s.settings.outgoing.length}</h3>
   <button type="button" aria-expanded={editShared} onclick={()=>editShared=!editShared}>{editShared?"Hide shared token":"Show shared token"}</button>
 </div>
 {#if editShared}
   <label class="setting">Shared token <input type="text" autocomplete="off" spellcheck="false" autocapitalize="off" autocorrect="off" bind:value={s.settings.shared}/></label>
 {/if}
 <div class="connections">
 {#each s.settings.outgoing as endpoint,i (endpoint.label)}
  {@const connected=liveByLabel.get(endpoint.label)}
  {@const info=connected??knownByLabel.get(endpoint.label)}
    <div class="connection">
      <strong title={endpointHost(endpoint.url)}>{endpointHost(endpoint.url)}</strong>
      <small>{info?.id ?? "Endpoint "+(i+1)}</small>
      <small>{endpoint.shared?"Shared token":endpoint.token?"Generator token":"No authentication"}</small>
      <span class="dot" class:online={connected&&!connected.busy} class:busy={connected?.busy}></span>
      <small>{connected?(connected.busy?"Busy":"Connected"):s.connectionErrors[endpoint.label]?"Failed":"Disconnected"}</small>
      <button type="button" onclick={()=>{editor={id:info?.id,endpoint,adding:false,direct:false};dialog.scrollTop=0}}>Edit</button>
      <button type="button" onclick={()=>{void s.send({type:"remove",label:endpoint.label});s.settings.outgoing.splice(i,1);void s.saveSettings()}}>Remove</button>
    </div>

    {#if s.connectionErrors[endpoint.label]}<p class="endpoint-error" role="alert">{s.connectionErrors[endpoint.label]}</p>{/if}
 {:else}
  <p class="dim">No saved generator addresses.</p>
 {/each}
 </div>
 <div class="top subsection">
   <h3>Incoming</h3>
   {#if s.listenAddress}
     <span class="address" role="status"><span class="dot online"></span>{s.listenAddress}</span>
   {/if}
   <label><input type="checkbox" bind:checked={incoming.enabled}/> Accept connections</label>
 </div>
 {#if incoming.enabled}
  <details ontoggle={e=>{if(!e.currentTarget.open)reveal=false}}>
   <summary>Listen address, token and TLS</summary>
   <label class="setting">Listen address <input bind:value={incoming.url} placeholder="127.0.0.1:7357"/></label>
   <div class="token-row">
    <label class="setting">Controller token <input type={reveal?"text":"password"} autocomplete="off" bind:value={incoming.token}/></label>
    <button type="button" onclick={()=>reveal=!reveal}>{reveal?"Hide":"Show"}</button>
    <button type="button" onclick={()=>navigator.clipboard.writeText(incoming.token)}>Copy</button>
    <button type="button" onclick={()=>s.send({type:"token"})}>Generate new</button>
   </div>
   <label class="setting">Certificate chain <input placeholder="Optional PEM file" bind:value={incoming.cert}/></label>
   <label class="setting">Private key <input placeholder="Optional PEM file" bind:value={incoming.key}/></label>
   <small class="dim">If port 7357 is busy, Studio tries the next port. Without a certificate it uses ws://.</small>
  </details>
  {#if s.activeListener && s.activeListener.url===incoming.url && s.activeListener.cert===incoming.cert && s.activeListener.key===incoming.key && s.activeListener.token===incoming.token}
    {#key s.activeListener}
      <details>
        <summary>Generator command</summary>
        <GeneratorCommand listener={s.activeListener} {reveal}/>
      </details>
    {/key}
  {:else}
    <p class="dim">Save and connect to get the generator command for these settings.</p>
  {/if}
 {/if}
 <div class="top footer"><small>Credentials are saved in your user settings.</small><button type="button" class="primary" onclick={async()=>{await s.configure();if(!s.error)dialog.close()}}>Save and connect</button></div>
 {/if}
 {/if}
</dialog>
<style>
 section{margin:16px 0;padding:10px 0;border-block:1px solid var(--line)}
 dialog{color:var(--text);background:var(--panel);border:1px solid var(--line);border-radius:12px;width:min(600px,90vw);max-height:85vh;overflow:auto;padding:20px}
 dialog::backdrop{background:#0007}
 .top{display:flex;align-items:center;gap:10px;flex-wrap:wrap;margin:8px 0}
 .top>:first-child{margin-right:auto}
 .refresh{display:inline-flex;align-items:center;justify-content:center}
 .toolbar{gap:6px}
 .toolbar button{display:inline-flex;align-items:center;gap:4px;padding:5px 8px;white-space:nowrap}
 .toolbar>button:first-of-type{color:var(--accent)}
 .pending{padding:7px 8px 7px 42px;display:flex;align-items:center;gap:8px;flex-wrap:wrap;font-size:12px}
 .pending small{color:var(--dim);margin-right:auto;font-size:12px}
 .workers{display:grid;gap:2px;max-height:280px;overflow:auto;margin:4px 0 8px}
 .location,.location button{display:flex;align-items:center;gap:8px;min-width:0}
 .location{padding:4px 8px 0}
 .location button{flex:1;background:none;color:var(--dim);padding:5px 0;border:none;text-align:left;overflow-wrap:anywhere;box-shadow:none}
 .location button:hover{color:var(--text)}
 .location svg{flex:none}
 .location [aria-expanded=true] svg{transform:rotate(90deg)}
 .location strong{font-size:.92em}
 .location small{margin-left:auto;white-space:nowrap;font-variant-numeric:tabular-nums}
 .copy{position:relative}
 .copy [role=status]:not(:empty){position:absolute;z-index:2;bottom:calc(100% + 6px);left:50%;transform:translateX(-50%);white-space:nowrap;color:var(--text);background:var(--raised);border:1px solid var(--line);border-radius:6px;box-shadow:0 3px 12px #0003;padding:5px 10px;font-size:12px;pointer-events:none}
 .worker{display:flex;align-items:center;border-radius:6px;gap:6px;padding-right:4px}
 .worker label:first-child{display:flex;align-items:center;min-width:140px;gap:7px;flex:1;cursor:pointer;padding:7px 0 7px 22px}
 .worker .weight{display:flex;align-items:center;gap:5px;font-size:12px;color:var(--dim)}
 .worker .weight input{width:calc(4ch + 14px);font-variant-numeric:tabular-nums;padding:3px 4px;color:var(--text);font-size:13px;text-align:right}
 .worker output{width:56px;text-align:right;font-size:12px;font-variant-numeric:tabular-nums}
 .worker .capacity{min-width:106px;text-align:right;margin-right:6px}
 .worker label small,.worker strong,.connection strong,.connection span:not(.dot){overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
 .worker strong{flex-shrink:0;max-width:70%}
 .worker{min-width:570px}
 .connections{max-height:300px;overflow:auto}
 .connection{display:flex;align-items:center;gap:10px;white-space:nowrap;border-bottom:1px solid var(--line);padding:5px 0;min-width:490px}
 .connection strong{flex:1}
 .connection small{color:var(--dim);max-width:22%;overflow:hidden;text-overflow:ellipsis}
 .connection .dot+small{width:96px}
 dialog.wide{width:min(820px,94vw)}
 dialog.compact{width:min(710px,94vw);padding:16px}
 .compact .top{margin:0 0 8px}
 .compact h2{font-size:1.28em}
 .compact h3{margin:0;font-size:1.03em}
 .compact .tabs{padding:0 0 9px;margin-bottom:4px}
 .compact .subsection{border-top:1px solid var(--line);padding-top:10px;margin:6px 0 2px}
 .compact summary{padding:6px 0}
 .compact .connection{gap:8px;padding:4px 0;border:none}
 .compact .connection+.connection{border-top:1px solid var(--line)}
 .compact .connection strong{min-width:85px;overflow:hidden;text-overflow:ellipsis}
 .compact .connection small{overflow:hidden;text-overflow:ellipsis}
 .compact .connection .dot+small{width:78px}
 .compact .connections p{margin:5px 0;font-size:.92em}
 .compact .endpoint-error{padding-bottom:5px}
 .compact button{padding:4px 8px}
 .compact label{margin:4px 0}
 .compact .setting{display:grid;align-items:center;grid-template-columns:125px minmax(0,1fr);gap:8px}
 .compact .setting input{padding:4px 7px}
 .token-row,.address{display:flex;align-items:center;gap:6px;flex-wrap:wrap}
 .token-row label{flex:1 1 270px}
 .address{font-variant-numeric:tabular-nums;color:var(--dim)}
 .compact .footer{bottom:-16px;margin:10px 0 0;padding:10px 0 0}
 .compact .footer button{padding:6px 12px}

 .worker .gear{color:var(--dim);padding:5px}
 .worker .gear:hover,.worker .gear:focus-visible{color:var(--accent);background:var(--panel)}
 .worker:hover{background:var(--raised)}
 .worker.active{background:var(--select)}
 .location input,.worker input{margin:0;accent-color:var(--accent)}
 .worker small{color:var(--dim);white-space:nowrap}
 .worker small.warn{color:var(--warn)}
 .dot{width:9px;height:9px;box-sizing:border-box;flex:none;border:1.5px solid var(--dim);border-radius:50%}
 .dot.online{background:var(--ok);border-color:var(--ok)}
 .dot.busy{background:var(--warn);border-color:var(--warn)}
 .tabs{display:flex;flex-wrap:wrap;gap:6px;border-bottom:1px solid var(--line);padding:4px 0 12px;margin-bottom:12px}
 .tabs [aria-pressed=true]{color:var(--accent);background:var(--select);border-color:var(--accent)}
 output{font-weight:600}
 .footer{position:sticky;bottom:-20px;background:var(--panel);padding:12px 0;border-top:1px solid var(--line);margin-bottom:0}
 [role=alert]{overflow-wrap:anywhere}
 .flow{border:1px solid var(--line);border-radius:6px;padding:10px;margin:10px 0;overflow-wrap:anywhere}
 label{display:block;min-width:0} dialog label{margin:10px 0}
 input:not([type=checkbox]){width:100%;padding:7px;box-sizing:border-box}
 summary{cursor:pointer;padding:8px 0;color:var(--accent)}
 h2{margin:0}h3{margin:20px 0 8px} [role=alert],.bad{color:var(--bad)}.warn{color:var(--warn)}
</style>
