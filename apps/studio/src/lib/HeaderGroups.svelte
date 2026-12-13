<script lang="ts">
  import { deleteIn, setIn, type Json } from './form-value';
  import Dropdown from './Dropdown.svelte';
  let {used, data, requestPath, available, onEdit}: {used:string[]; data:Json; requestPath:(string|number)[]; available:string[]; onEdit:(data:Json)=>void} = $props();
  const rest=$derived(available.filter(g=>!used.includes(g)));
  function setUsed(next:string[]) {
    const at=[...requestPath,'useHeaders'];
    onEdit(next.length?setIn(data,at,next):deleteIn(data,at));
  }
  function move(index:number,delta:number) {const next=[...used];[next[index],next[index+delta]]=[next[index+delta],next[index]];setUsed(next);}
</script>

{#if used.length || rest.length}
  <section aria-label="Shared header sets">
    {#each used as group,i}
      <div class="group">
        <span title={group}>{group}</span>
        <button class="ghost" aria-label={`Move ${group} earlier`} disabled={i===0} onclick={()=>move(i,-1)}>←</button>
        <button class="ghost" aria-label={`Move ${group} later`} disabled={i===used.length-1} onclick={()=>move(i,1)}>→</button>
        <button class="ghost" aria-label={`Remove set ${group}`} onclick={()=>setUsed(used.filter((_,j)=>j!==i))}>×</button>
      </div>
    {/each}
    {#if rest.length}
      <Dropdown aria-label="Add a shared header set" value="" placeholder="Add header set…" options={rest.map(group=>({value:group,label:group}))} onchange={group=>setUsed([...used,group])}/>
    {/if}
  </section>
{/if}
<style>
  section {display:flex;align-items:center;gap:6px;flex-wrap:wrap;margin-top:12px}
  .group {display:flex;align-items:center;max-width:100%;border:1px solid var(--line);border-radius:6px;background:var(--raised);font-size:12px;padding:2px 3px 2px 9px}
  span {overflow:hidden;white-space:nowrap;text-overflow:ellipsis;margin-right:6px;color:var(--accent)}
  button {padding:2px 4px}
</style>
