<script lang="ts">
  // The shared header sets a request pulls in with `useHeaders`, in order. The sets themselves
  // live under Shared › Headers in the explorer (`const name = { ... }` objects of the project).
  import { deleteIn, getIn, setIn, type Json } from './form-value';
  import Dropdown from './Dropdown.svelte';
  let {inherited, data, requestPath, available, onEdit}: {inherited:Record<string,[string,string][]>; data:Json; requestPath:(string|number)[]; available:string[]; onEdit:(data:Json)=>void} = $props();
  const used=$derived.by(()=>{const list=getIn(data,[...requestPath,'useHeaders']);return Array.isArray(list)?list.map(String):[];});
  const rest=$derived(available.filter(g=>!used.includes(g)));
  function setUsed(next:string[]) {
    const at=[...requestPath,'useHeaders'];
    onEdit(next.length?setIn(data,at,next):deleteIn(data,at));
  }
  function move(index:number,delta:number) {const next=[...used];[next[index],next[index+delta]]=[next[index+delta],next[index]];setUsed(next);}
</script>
<section><h4>Shared header sets, in order</h4><p class="dim">Profile → flow overrides → these sets from top to bottom → request headers. Later values replace earlier ones, whatever the name's casing. Manage the sets under Shared › Headers in the explorer.</p>
  <ol>{#each used as group,i}<li style:--group-color={["var(--accent)","var(--warn)","var(--ok)"][i%3]}><div class="group"><span>{group}{available.includes(group) || inherited[group]?.length ? '' : ' (unresolved)'}</span><button class="ghost" aria-label={`Move ${group} earlier`} disabled={i===0} onclick={()=>move(i,-1)}>↑</button><button class="ghost" aria-label={`Move ${group} later`} disabled={i===used.length-1} onclick={()=>move(i,1)}>↓</button><button class="ghost" aria-label={`Remove set ${group}`} onclick={()=>setUsed(used.filter((_,j)=>j!==i))}>×</button></div>{#if inherited[group]?.length}<dl>{#each inherited[group] as [name,value]}<div><dt>{name}</dt><dd>{value}</dd></div>{/each}</dl>{/if}</li>{/each}</ol>
  <Dropdown class="add" aria-label="Add a shared header set" value="" disabled={!rest.length} placeholder={rest.length ? 'Add a shared header set…' : 'No other shared header sets'} options={rest.map(group=>({value:group,label:group}))} onchange={group=>setUsed([...used,group])}/>
</section>
<style>section{margin:12px 0}h4{margin:0 0 6px}p{font-size:12px}ol{padding-left:24px}li{list-style:none;border-left:3px solid var(--group-color);padding-left:8px;margin-bottom:6px}dl{margin:3px 0;color:var(--dim);font-family:var(--mono);font-size:12px}dl div{display:grid;grid-template-columns:minmax(9ch,30%) 1fr;gap:8px;padding:3px}dt,dd{margin:0;overflow-wrap:anywhere}.group{display:flex;align-items:center;border-bottom:1px solid var(--line);padding:3px}li span{flex:1}section :global(.dropdown.add){width:100%}</style>
