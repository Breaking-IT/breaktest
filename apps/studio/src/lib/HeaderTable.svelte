<script lang="ts">
  import { getIn, isObject, type Json } from './form-value';
  import { editHeader, type HeaderEdit } from './header-edit';
  import { commonHeaders } from './http-headers';
  let {data, path, title = 'Headers', onEdit}: {data:Json; path:(string|number)[]; title?:string; onEdit:(data:Json)=>void} = $props();
  const headerNamesId = $props.id();
  const rows = $derived.by(() => {
    const map = getIn(data, path);
    return isObject(map) ? Object.entries(map).map(([name, value]) => [name, String(value)]) : [];
  });
  let error = $state('');
  let focusNewName = false;
  function addHeader() {
    focusNewName = true;
    change({type: 'add'});
    if (error) focusNewName = false;
  }
  function focusAddedHeader(input: HTMLInputElement) {
    if (focusNewName) {
      focusNewName = false;
      input.focus();
      input.select();
    }
  }
  function change(action: HeaderEdit) { try { onEdit(editHeader(data,path,action)); error=''; } catch(e) { error=String(e); } }
</script>
<section class="headers">
  <div class="heading"><strong>{title}</strong></div>
  {#if error}<p role="alert">{error}</p>{/if}
  <datalist id={headerNamesId}>
    {#each commonHeaders as [name]}<option value={name}></option>{/each}
  </datalist>
  <table aria-label={title}>
    <thead><tr><th scope="col">Name</th><th scope="col">Value</th><th scope="col" aria-label="Actions"></th></tr></thead>
    <tbody>{#each rows as [name,value], index (name)}<tr>
      <td><input use:focusAddedHeader list={headerNamesId} aria-label={`${title} ${name} name`} value={name} onchange={e=>change({type:'name',name,value:e.currentTarget.value})} /></td>
      <td><input aria-label={`${title} ${name} value`} {value} placeholder="Header value" onchange={e=>change({type:'value',name,value:e.currentTarget.value})} /></td>
      <td><div class="actions">
        <button class="ghost" aria-label={`Move ${name} up`} title="Move up" disabled={index === 0} onclick={()=>change({type:'move',name,by:-1})}>↑</button>
        <button class="ghost" aria-label={`Move ${name} down`} title="Move down" disabled={index === rows.length - 1} onclick={()=>change({type:'move',name,by:1})}>↓</button>
        <button class="ghost" aria-label={`Remove ${name}`} title="Remove header" onclick={()=>change({type:'remove',name})}>×</button>
      </div></td>
    </tr>{/each}</tbody>
  </table>
  {#if !rows.length}<div class="empty dim">No headers defined here.</div>{/if}
  <button class="ghost add" aria-label="Add header" title="Add header" onclick={addHeader}>+</button>
</section>
<style>
.headers{margin:12px 0}.heading{display:flex;align-items:center;justify-content:space-between;margin-bottom:6px}table{width:100%;border-collapse:collapse;table-layout:fixed}th{text-align:left;font-size:11px;color:var(--dim);background:var(--raised);padding:6px 8px}th:first-child{width:30%}th:last-child{width:82px}td{border:1px solid var(--line);padding:0}td input{width:100%;min-width:0;border:0;border-radius:0;background:transparent;padding:7px 8px;font-family:var(--mono);font-size:12px}td:focus-within{outline:1px solid var(--accent);outline-offset:-1px}.actions{display:flex;justify-content:center}.actions button{padding:2px 6px}.add{margin-top:4px}.empty{padding:9px;border:1px solid var(--line);font-size:12px}p{color:var(--bad)}
</style>
