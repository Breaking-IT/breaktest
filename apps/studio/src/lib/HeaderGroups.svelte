<script lang="ts">
  // The shared header sets a request pulls in with `useHeaders`, in order. The sets themselves
  // live under Shared › Headers in the explorer (`const name = { ... }` objects of the project).
  import {isSeq, parseDocument} from 'yaml';
  import { parsed } from './yaml-cache.ts';
  import { writeYaml } from "./yaml-write.ts";
  import Dropdown from './Dropdown.svelte';
  let {text, requestPath, available, onEdit}: {text:string; requestPath:(string|number)[]; available:string[]; onEdit:(text:string)=>void} = $props();
  const doc=$derived(parsed(text));
  const used=$derived.by(()=>{const seq=doc.getIn([...requestPath,'useHeaders'],true);return isSeq(seq)?seq.items.map(String):[];});
  const rest=$derived(available.filter(g=>!used.includes(g)));
  function setUsed(next:string[]) {
    const d=parseDocument(text);
    // Written on one line: `useHeaders: [api, json]`.
    if(next.length)d.setIn([...requestPath,'useHeaders'],d.createNode(next,{flow:true}));else d.deleteIn([...requestPath,'useHeaders']);
    onEdit(writeYaml(d));
  }
  function move(index:number,delta:number) {const next=[...used];[next[index],next[index+delta]]=[next[index+delta],next[index]];setUsed(next);}
</script>
<section><h4>Shared header sets, in order</h4><p class="dim">Profile → flow overrides → these sets from top to bottom → request headers. Later values replace earlier ones, whatever the name's casing. Manage the sets under Shared › Headers in the explorer.</p>
  <ol>{#each used as group,i}<li><span>{group}{available.includes(group)?'':' (missing)'}</span><button class="ghost" aria-label={`Move ${group} earlier`} disabled={i===0} onclick={()=>move(i,-1)}>↑</button><button class="ghost" aria-label={`Move ${group} later`} disabled={i===used.length-1} onclick={()=>move(i,1)}>↓</button><button class="ghost" aria-label={`Remove set ${group}`} onclick={()=>setUsed(used.filter((_,j)=>j!==i))}>×</button></li>{/each}</ol>
  <Dropdown class="add" aria-label="Add a shared header set" value="" disabled={!rest.length} placeholder={rest.length ? 'Add a shared header set…' : 'No other shared header sets'} options={rest.map(group=>({value:group,label:group}))} onchange={group=>setUsed([...used,group])}/>
</section>
<style>section{margin:12px 0}h4{margin:0 0 6px}p{font-size:12px}ol{padding-left:24px}li{display:flex;align-items:center;border-bottom:1px solid var(--line);padding:3px}li span{flex:1}section :global(.dropdown.add){width:100%}</style>
