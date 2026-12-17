<script lang="ts">
  import SettingHelp from './SettingHelp.svelte';
  import { getIn, isObject, type Json } from './form-value';
  import { editHeader, type HeaderEdit, type InheritedHeader } from './header-edit';
  import { commonHeaders } from './http-headers';
  let {data, path, title = 'Headers', help, onEdit, inherited = [], groups}: {
    data:Json; path:(string|number)[]; title?:string; help?:string; onEdit:(data:Json)=>void;
    inherited?:InheritedHeader[]; groups?:string[];
  } = $props();
  const unresolved = $derived(groups?.filter(group => !inherited.some(row => row.source === group)) ?? []);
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
  {#if !groups}<div class="heading"><strong>{title}</strong>{#if help}<SettingHelp label={title} text={help} />{/if}</div>{/if}
  {#if error}<p role="alert">{error}</p>{/if}
  <datalist id={headerNamesId}>
    {#each commonHeaders as [name]}<option value={name}></option>{/each}
  </datalist>
  <table aria-label={title} class:with-source={!!groups}>
    <thead><tr><th scope="col">Name</th><th scope="col">Value</th>{#if groups}<th scope="col" class="source">Source</th>{/if}<th scope="col" aria-label="Actions"></th></tr></thead>
    <tbody>
      {#each inherited as row}
        <tr class="shared" class:overridden={!!row.overriddenBy}>
          <td class="text">{row.name}</td>
          <td class="text">{row.value}</td>
          <td class="origin" title={"Inherited from " + row.source}>{row.source}</td>
          <td>{#if row.overriddenBy}<span class="overridden-label" title={"Overridden by " + row.overriddenBy}>Overridden</span>{/if}</td>
        </tr>
      {/each}
      {#each unresolved as group}
        <tr class="shared"><td colspan="2" class="unknown">Couldn’t resolve headers in the editor</td><td class="origin">{group}</td><td></td></tr>
      {/each}
      {#each rows as [name,value], index (name)}<tr class:local={!!groups}>
      <td><input use:focusAddedHeader list={headerNamesId} aria-label={`${title} ${name} name`} value={name} onchange={e=>change({type:'name',name,value:e.currentTarget.value})} /></td>
      <td><input aria-label={`${title} ${name} value`} {value} placeholder="Header value" onchange={e=>change({type:'value',name,value:e.currentTarget.value})} /></td>
      {#if groups}<td class="origin">Request</td>{/if}
      <td><div class="actions">
        <button class="ghost" aria-label={`Move ${name} up`} title="Move up" disabled={index === 0} onclick={()=>change({type:'move',name,by:-1})}>↑</button>
        <button class="ghost" aria-label={`Move ${name} down`} title="Move down" disabled={index === rows.length - 1} onclick={()=>change({type:'move',name,by:1})}>↓</button>
        <button class="ghost" aria-label={`Remove ${name}`} title="Remove header" onclick={()=>change({type:'remove',name})}>×</button>
      </div></td>
    </tr>{/each}</tbody>
  </table>
  {#if !rows.length && !groups?.length}<div class="empty dim">No headers defined here.</div>{/if}
  <button class="ghost add" aria-label="Add header" title="Add header" onclick={addHeader}>+</button>
</section>
<style>
  th.source {width:21%}
  .headers table.with-source th:first-child {width:24%}
  tr.shared {--source:var(--accent)}
  tr.local {--source:var(--ok)}
  .shared,.local {background:color-mix(in srgb,var(--source) 5%,transparent)}
  .shared td:first-child,.local td:first-child {box-shadow:inset 3px 0 var(--source)}
  td.origin {color:var(--source);font-size:11px;padding:5px 8px;overflow-wrap:anywhere}
  td.text {font:12px/1.5 var(--mono);padding:5px 8px;white-space:pre-wrap;overflow-wrap:anywhere;user-select:text;-webkit-user-select:text}
  .overridden .text {color:var(--dim);text-decoration:line-through}
  .overridden-label,.unknown {font-size:11px;color:var(--dim);padding:5px 8px}
.headers{margin:12px 0}.heading{display:flex;align-items:center;gap:4px;margin-bottom:6px}table{width:100%;border-collapse:collapse;table-layout:fixed}th{text-align:left;font-size:11px;color:var(--dim);background:var(--raised);padding:6px 8px}th:first-child{width:30%}th:last-child{width:82px}td{border:1px solid var(--line);padding:0}td input{width:100%;min-width:0;border:0;border-radius:0;background:transparent;padding:7px 8px;font-family:var(--mono);font-size:12px}td:focus-within{outline:1px solid var(--accent);outline-offset:-1px}.actions{display:flex;justify-content:center}.actions button{padding:2px 6px}.add{margin-top:4px}.empty{padding:9px;border:1px solid var(--line);font-size:12px}p{color:var(--bad)}
</style>
