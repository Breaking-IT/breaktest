<script lang="ts">
  import { isMap } from 'yaml';
  import { parsed } from './yaml-cache.ts';
  import { editHeader, type HeaderEdit } from './header-edit';
  let {text, path, title = 'Headers', onEdit}: {text:string; path:(string|number)[]; title?:string; onEdit:(text:string)=>void} = $props();
  const rows = $derived.by(() => {
    const map = parsed(text).getIn(path, true);
    return isMap(map) ? map.items.map(p => [String(p.key), String(p.value ?? '')]) : [];
  });
  let error = $state('');
  function change(action: HeaderEdit) { try { onEdit(editHeader(text,path,action)); error=''; } catch(e) { error=String(e); } }
</script>
<section class="headers">
  <div class="heading"><strong>{title}</strong><button class="ghost" onclick={() => change({type:'add'})}>+ Add header</button></div>
  {#if error}<p role="alert">{error}</p>{/if}
  <table aria-label={title}>
    <thead><tr><th scope="col">Name</th><th scope="col">Value</th><th scope="col"><span class="dim">Remove</span></th></tr></thead>
    <tbody>{#each rows as [name,value] (name)}<tr>
      <td><input aria-label={`${title} ${name} name`} value={name} onchange={e=>change({type:'name',name,value:e.currentTarget.value})} /></td>
      <td><input aria-label={`${title} ${name} value`} {value} placeholder="Header value" onchange={e=>change({type:'value',name,value:e.currentTarget.value})} /></td>
      <td><button class="ghost" aria-label={`Remove ${name}`} onclick={()=>change({type:'remove',name})}>×</button></td>
    </tr>{/each}</tbody>
  </table>
  {#if !rows.length}<div class="empty dim">No headers defined here.</div>{/if}
</section>
<style>
.headers{margin:12px 0}.heading{display:flex;align-items:center;justify-content:space-between;margin-bottom:6px}table{width:100%;border-collapse:collapse;table-layout:fixed}th{text-align:left;font-size:11px;color:var(--dim);background:var(--raised);padding:6px 8px}th:first-child{width:30%}th:last-child{width:65px}td{border:1px solid var(--line);padding:0}td input{width:100%;min-width:0;border:0;border-radius:0;background:transparent;padding:7px 8px;font-family:var(--mono);font-size:12px}td:focus-within{outline:1px solid var(--accent);outline-offset:-1px}td:last-child{text-align:center}.empty{padding:9px;border:1px solid var(--line);font-size:12px}p{color:var(--bad)}
</style>
