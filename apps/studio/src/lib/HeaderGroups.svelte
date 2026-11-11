<script lang="ts">
  import {isMap, isSeq, parseDocument} from 'yaml';
  import HeaderTable from './HeaderTable.svelte';
  let {text, requestPath, onEdit}: {text:string; requestPath?:(string|number)[]; onEdit:(text:string)=>void} = $props();
  const doc=$derived(parseDocument(text));
  const groups=$derived.by(()=>{const map=doc.get('headerProfiles',true);return isMap(map)?map.items.map(p=>String(p.key)):[];});
  const used=$derived.by(()=>{const seq=requestPath?doc.getIn([...requestPath,'useHeaders'],true):null;return isSeq(seq)?seq.items.map(String):[];});
  let name=$state(''); let error=$state('');
  function setUsed(next:string[]) { const d=parseDocument(text); if(requestPath) { d.setIn([...requestPath,'useHeaders'],d.createNode(next));onEdit(d.toString({lineWidth:0})); } }
  function move(index:number,delta:number) {const next=[...used];[next[index],next[index+delta]]=[next[index+delta],next[index]];setUsed(next);}
  function create() {const id=name.trim();if(!id || groups.includes(id)){error='Choose a new, non-empty group name.';return;}const d=parseDocument(text);d.setIn(['headerProfiles',id],d.createNode({}));onEdit(d.toString({lineWidth:0}));name='';error='';}
</script>
{#if requestPath}
  <section><h4>Header groups, in order</h4><p class="dim">Defaults → groups from top to bottom → request headers. Later values overwrite earlier values, regardless of name casing.</p>
    <ol>{#each used as group,i}<li><span>{group}{groups.includes(group)?'':' (missing)'}</span><button class="ghost" aria-label={`Move ${group} earlier`} disabled={i===0} onclick={()=>move(i,-1)}>↑</button><button class="ghost" aria-label={`Move ${group} later`} disabled={i===used.length-1} onclick={()=>move(i,1)}>↓</button><button class="ghost" aria-label={`Remove group ${group}`} onclick={()=>setUsed(used.filter((_,j)=>j!==i))}>×</button></li>{/each}</ol>
    <select aria-label="Add predefined header group" value="" onchange={e=>{if(e.currentTarget.value)setUsed([...used,e.currentTarget.value]);e.currentTarget.value='';}}><option value="">Add predefined header group…</option>{#each groups as group}<option value={group}>{group}</option>{/each}</select>
  </section>
{/if}
<details><summary>Manage predefined header groups ({groups.length})</summary>
  <div class="create"><input aria-label="New header group name" bind:value={name} placeholder="New group name"/><button onclick={create}>Create group</button></div>
  {#if error}<p role="alert">{error}</p>{/if}
  {#each groups as group}<HeaderTable {text} path={['headerProfiles',group]} title={group} {onEdit}/>{/each}
</details>
<style>section{margin:12px 0}h4{margin:0 0 6px}p{font-size:12px}ol{padding-left:24px}li{display:flex;align-items:center;border-bottom:1px solid var(--line);padding:3px}li span{flex:1}select{width:100%}.create{display:flex;gap:8px;margin:10px 0}.create input{flex:1;min-width:0}details{margin:12px 0}summary{cursor:pointer;color:var(--accent)}</style>
