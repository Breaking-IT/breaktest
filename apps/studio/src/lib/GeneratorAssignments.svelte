<script lang="ts">
  import Dropdown from "./Dropdown.svelte";
  import type { GeneratorSession } from "./generators.svelte";
  import { assignmentMembers, loadShares } from "./generator-selection";

  let {session:s}:{session:GeneratorSession} = $props();
  let open = $state("");
  let query = $state("");
  let region = $state("");
  let page = $state(0);
  const size = 40;
  const ids = $derived(Object.keys(s.options.targets));
  const browsers = $derived(ids.filter(id=>s.peers[id]?.browser));
  const rows = $derived(s.flows.map(flow=>{
    const eligible = flow.browser ? browsers : ids;
    const automatic = s.options.assign[flow.key] === undefined;
    const members = assignmentMembers(flow.key,eligible,s.options.assign);
    const [stage,index] = flow.key.split(":");
    const phase = stage==="flows"?"Flow":stage==="setup"?"Setup":"Teardown";
    const name = flow.name===flow.flow ? flow.flow.split("/").pop()!.replace(/\.ts#default$/,"") : flow.name;
    return { ...flow, name, phase, number:Number(index)+1, eligible, members, automatic };
  }));
  const current = $derived(rows.find(row=>row.key===open));
  const chosen = $derived(new Set(current?.members));
  const shares = $derived(loadShares(current?.members??[],s.options.targets));
  function location(id:string){
    return s.options.targets[id]?.location.trim() || (s.peers[id]??s.known[id])?.location || "Unassigned";
  }
  const regions = $derived([...new Set(current?.eligible.map(location))].sort());
  const matches = $derived((current?.eligible??[]).filter(id=>
    (!region || location(id)===region) &&
    [id,s.peers[id]?.ip,location(id)].join(" ").toLowerCase().includes(query.trim().toLowerCase())));
  const offset = $derived(Math.min(page,Math.max(0,Math.ceil(matches.length/size)-1))*size);
  function change(ids:string[], add:boolean){
    if (!current) return;
    const next = new Set(chosen);
    for(const id of ids) if(add) next.add(id); else next.delete(id);
    s.options.assign[current.key] = current.eligible.filter(id=>next.has(id));
    s.save();
  }
  function toggle(key:string){
    open = open===key ? "" : key;
    query=region="";
    page=0;
  }
</script>

<h3>Flow assignments · {s.flows.length}</h3>
<p>Flows use all compatible generators selected on Run. Setup and teardown run once on the first compatible generator unless you choose others.</p>
{#each rows as row (row.key)}
  <div class="row">
    <button type="button" class="summary" aria-expanded={open===row.key} onclick={()=>toggle(row.key)}>
      <span>{row.phase} {row.number}</span>
      <strong title={row.flow}>{row.name}</strong>
      <span>{row.browser?"Browser":"HTTP"}</span>
      <span class:bad={!row.members.length}>
        {#if !row.members.length}No generators
        {:else if !row.automatic}Custom · {row.members.length} of {row.eligible.length}
        {:else if row.phase==="Flow"}All compatible · {row.members.length}
        {:else}Once · {row.members[0]}{/if}
      </span>
      <b>{open===row.key?"Done":"Choose"}</b>
    </button>
    {#if open===row.key}
      <div class="picker">
        <div class="tools">
          <input type="search" aria-label="Search generators" placeholder="Search IP, name or location" bind:value={query} oninput={()=>page=0}/>
          <Dropdown class="location" aria-label="Filter by location" value={region} onchange={name=>{region=name;page=0}}
            options={[{value:"",label:"All locations"}, ...regions.map(name=>({value:name,label:name}))]}/>
          <button type="button" disabled={row.automatic} onclick={()=>{delete s.options.assign[row.key];s.save()}}>Reset to default</button>
        </div>
        <div class="tools">
          <button type="button" disabled={!matches.length} onclick={()=>change(matches,true)}>Select all {matches.length}</button>
          <button type="button" disabled={!matches.length} onclick={()=>change(matches,false)}>Clear matching</button>
          <small>{row.members.length} assigned{row.phase==="Flow"?"":" · Runs once per assigned generator"}</small>
        </div>
        <div class="list">
          {#each matches.slice(offset,offset+size) as id (id)}
            {@const ip=s.peers[id]?.ip}
            <label>
              <input type="checkbox" checked={chosen.has(id)} onchange={e=>change([id],e.currentTarget.checked)}/>
              <strong>{ip??id}</strong><span>{ip&&ip!==id?id:""}</span>
              <span>{location(id)}</span>
              <span>{row.phase==="Flow"?shares.get(id)??"":""}</span>
            </label>
          {:else}
            <p>No compatible generators match.</p>
          {/each}
        </div>
        {#if matches.length>size}
          <div class="tools">
            <button type="button" disabled={!offset} onclick={()=>page=offset/size-1}>Previous</button>
            {offset+1}–{Math.min(offset+size,matches.length)} of {matches.length}
            <button type="button" disabled={offset+size>=matches.length} onclick={()=>page=offset/size+1}>Next</button>
          </div>
        {/if}
      </div>
    {/if}
  </div>
{/each}

<style>
  h3{margin:12px 0 4px}p{color:var(--dim);margin:4px 0 12px}
  .row{border-top:1px solid var(--line)}
  .summary{display:grid;width:100%;grid-template-columns:6em minmax(0,1fr) 5em minmax(9em,1fr) 4em;background:none;text-align:left;border:none;padding:10px 6px}
  .summary:hover,.summary[aria-expanded=true],label:hover{background:var(--raised)}
  span,small{color:var(--dim)}b{color:var(--accent);text-align:right}.bad{color:var(--bad)}
  strong,span{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
  .picker{padding:4px 10px 10px;background:var(--bg);border-radius:6px}
  .tools{display:flex;align-items:center;gap:8px;margin:8px 0;flex-wrap:wrap}
  input[type=search]{flex:1;min-width:140px}.tools :global(.location){max-width:40%}
  .list{max-height:210px;overflow:auto}
  label{display:grid;grid-template-columns:auto 1fr 1fr 1fr 5em;gap:8px;align-items:center;padding:5px;cursor:pointer}
  label span:last-child{text-align:right}
  @media(max-width:600px){.summary{grid-template-columns:5em 1fr 4em}.summary span:nth-child(4){grid-column:2}}
</style>
