<script lang="ts">
  const areas: [Scope,string][] = [["all","All text"],["urls","URLs"],["headers","Header values"],["parameters","Query parameter values"],["bodies","Bodies"],["names","Names"]];
  import { onMount, untrack } from "svelte";
  import { replaceMatches, type Match, type Scope } from "./project-search";
  let {revision,read,jump,apply,main}:{revision:number;read:(dataFiles:boolean)=>Promise<Record<string,string>>;jump:(m:Match)=>Promise<void>;apply:(file:string,before:string,after:string)=>Promise<void>;main:string}=$props();
  let term=$state(""), replacement=$state(""), exact=$state(false), word=$state(false), regex=$state(false), dataFiles=$state(false), scope=$state<Scope[]>(["all"]);
  let matches=$state.raw<Match[]>([]), active=$state(-1), error=$state(""), busy=$state(false), worker=$state.raw<Worker>(), sources:Record<string,string>={}, ready=$state(0), id=0;
  let queryInput:HTMLInputElement;
  onMount(()=>{
    worker=new Worker(new URL("./project-search.worker.ts",import.meta.url),{type:"module"});
    worker.onmessage=({data})=>{if(data.id!==id)return;matches=data.matches??[];active=matches.length?0:-1;error=data.error??"";busy=false;};
    queryInput.focus();
    return ()=>worker?.terminate();
  });
  $effect(()=>{
    revision;
    const w=worker, include=dataFiles;
    if(!w)return;
    let cancelled=false;
    busy=true;id++;
    untrack(()=>read(include)).then(next=>{if(!cancelled){sources=next;ready++;}}).catch(e=>{if(!cancelled){error=String(e);busy=false;}});
    return ()=>{cancelled=true;};
  });
  let sent=0;
  $effect(()=>{
    const w=worker, version=ready, query={term,exact,word,regex,scope:[...scope]}, include=dataFiles;
    if(!w || !version)return;
    busy=true;const seq=++id;
    const timer=setTimeout(()=>{w.postMessage({id:seq, sources:sent===version?undefined:sources,query,dataFiles:include});sent=version;},75);
    return ()=>clearTimeout(timer);
  });
  async function step(delta:number){
    if(!matches.length||busy)return;
    active=(active+delta+matches.length)%matches.length;await jump(matches[active]);
  }
  async function replace(mode:"one"|"file"|"all"){
    if(busy||active<0)return;
    const chosen=matches[active], list=mode==="one"?[chosen]:mode==="file"?matches.filter(m=>m.file===chosen.file):matches;
    const snapshot=sources;
    try{for(const file of new Set(list.map(m=>m.file)))await apply(file,snapshot[file],replaceMatches(snapshot[file],list.filter(m=>m.file===file),replacement,regex));}
    catch(e){error=String(e);}
  }
  let limit=$state(100);
</script>
<section aria-label="Project search">
  <label class="field">Find<input bind:this={queryInput} bind:value={term} placeholder="Find in project" aria-label="Find in project" onkeydown={(e)=>{if(["Enter","ArrowDown","ArrowUp"].includes(e.key)){e.preventDefault();void step(e.key==="ArrowUp"||e.shiftKey?-1:1);}}}/></label>
  <label class="field">Replace with<input bind:value={replacement} aria-label="Replacement"/></label>
  <div class="options"><label><input type="checkbox" bind:checked={exact}/> Match case</label> <label><input type="checkbox" bind:checked={word}/> Whole word</label> <label><input type="checkbox" bind:checked={regex}/> Regex</label> <label><input type="checkbox" bind:checked={dataFiles}/> CSV / JSON</label></div>
  <fieldset><legend>Search in</legend>
    {#each areas as [area,label]}
      <label><input type="checkbox" checked={scope.includes(area)} onchange={e => {
        scope = e.currentTarget.checked ? (area === "all" ? ["all"] : [...scope.filter(s=>s!=="all"),area]) : scope.filter(s=>s!==area);
      }}/> {label}</label>
    {/each}
  </fieldset>

  <div><button disabled={busy||active<0} onclick={()=>replace("one")}>Replace one</button> <button disabled={busy||active<0} onclick={()=>replace("file")}>Replace in file ({matches.filter(m=>m.file===matches[active]?.file).length})</button> <button disabled={busy||active<0} onclick={()=>replace("all")}>Replace all ({matches.length})</button></div>
  {#if !scope.length}<small role="status">Select a search area.</small>{:else if term}<small aria-live="polite">{busy ? "Searching…" : matches.length+" matches"}</small>{/if}
  {#if error}<p role="alert">{error}</p>{/if}
  <div class="results">
  {#each matches.slice(0,limit) as m,i}
    {#if i===0||matches[i-1].file!==m.file}<strong>{m.file||main}</strong>{/if}
    <button class:active={active===i} onclick={()=>{active=i;void jump(m);}}>{m.line} · {m.label||m.value}</button>
  {/each}
  {#if matches.length>limit}<button onclick={()=>limit+=100}>Show more</button>{/if}
  </div>
</section>
<style>
  section {display:grid;gap:12px;min-width:0}
  .field {display:grid;gap:6px;font-weight:600}
  .field input {box-sizing:border-box;width:100%;min-width:0;font-family:var(--mono)}
  .options, section > div:not(.results) {display:flex;align-items:center;flex-wrap:wrap;gap:8px 16px}
  fieldset {display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,160px),1fr));gap:8px 14px;border:1px solid var(--line);border-radius:6px;padding:10px 12px 12px;margin:0;min-width:0}
  legend {font-weight:600;padding:0 4px}
  label:has(input[type=checkbox]) {display:flex;align-items:center;gap:7px;line-height:1.45}
  input[type=checkbox] {margin:0}
  .results {display:grid;gap:4px;max-height:30vh;overflow:auto}
  .results:empty {display:none}
  .results strong {margin-top:6px;overflow-wrap:anywhere}
  .results button {text-align:left;overflow-wrap:anywhere}
  .results button.active {background:var(--select);border-color:var(--accent)}
</style>
