<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import type { PermissionSettings } from './agent-chat';
  let {path, onClose}: {path:string; onClose:()=>void}=$props();
  let settings=$state<PermissionSettings|null>(null), allow=$state<string[]>([]), deny=$state<string[]>([]);
  let allowText=$state(''), denyText=$state(''), error=$state(''), busy=$state(false), saved=$state(false);
  function apply(value:PermissionSettings){settings=value;allow=[...value.allow];deny=[...value.deny];}
  onMount(()=>{
    let alive=true;busy=true;
    invoke<PermissionSettings>('agent_permissions_load',{path}).then(v=>{if(alive)apply(v);}).catch(e=>{if(alive)error=String(e);}).finally(()=>{if(alive)busy=false;});
    return ()=>{alive=false;};
  });
  function add(list:string[], text:string):string[]{const rule=text.trim();return !rule||list.includes(rule)?list:[...list,rule];}
  function addAllow(){allow=add(allow,allowText);allowText='';saved=false;}
  function addDeny(){deny=add(deny,denyText);denyText='';saved=false;}
  async function save(){
    if(busy)return;
    busy=true;error='';saved=false;
    try{apply(await invoke<PermissionSettings>('agent_permissions_save',{path,allow,deny}));saved=true;}catch(e){error=String(e);}finally{busy=false;}
  }
</script>
<div class="perms" role="region" aria-label="Claude Code permissions">
  <div class="top"><strong>Permissions</strong><span class="grow"></span><button class="ghost" onclick={onClose}>Close</button></div>
  <p class="hint">Rules for Claude Code chats in this project. Allow rules run without asking; deny rules are always refused; anything else asks you in the chat. Changes apply from the next message.</p>
  <p class="hint">Rule syntax is Claude Code's: <code>Tool</code> or <code>Tool(pattern)</code>, e.g. <code>Bash(npm test *)</code>, <code>Edit(./data/**)</code>.</p>
  {#if settings}
    <h4>Built in</h4>
    {#each settings.builtIn as b}<div class="row"><code>{b.rule}</code><span class="badge {b.effect}">{b.effect}</span><small class="hint">{b.note}</small></div>{/each}
    {#each [{title:'Always allow',kind:'allow'},{title:'Always deny',kind:'deny'}] as sec}
      {@const list=sec.kind==='allow'?allow:deny}
      <h4>{sec.title}</h4>
      {#each list as rule (rule)}<div class="row"><code>{rule}</code><span class="grow"></span><button class="ghost" aria-label="Remove {rule}" disabled={busy} onclick={()=>{if(sec.kind==='allow')allow=allow.filter(r=>r!==rule);else deny=deny.filter(r=>r!==rule);saved=false;}}>×</button></div>{:else}<p class="hint">No rules.</p>{/each}
      <form onsubmit={e=>{e.preventDefault();if(sec.kind==='allow')addAllow();else addDeny();}}>
        {#if sec.kind==='allow'}<input aria-label="New allow rule" placeholder="Bash(npm test *)" bind:value={allowText} disabled={busy} onkeydown={e=>e.stopPropagation()}/>{:else}<input aria-label="New deny rule" placeholder="Bash(curl *)" bind:value={denyText} disabled={busy} onkeydown={e=>e.stopPropagation()}/>{/if}
        <button type="submit" disabled={busy||!(sec.kind==='allow'?allowText:denyText).trim()}>Add</button>
        {#if sec.kind==='deny'}<button type="button" class="ghost" disabled={busy} onclick={()=>{deny=[...settings!.defaultDeny];saved=false;}}>Reset to defaults</button>{/if}
      </form>
    {/each}
    <div class="actions"><button class="primary" disabled={busy} onclick={save}>{busy?'Saving…':'Save'}</button>{#if saved}<small class="hint" role="status">Saved</small>{/if}</div>
    <small class="hint">Stored in {settings.store} · project folder {settings.root}</small>
  {:else if busy}<p class="hint">Loading…</p>{/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
</div>
<style>
.perms{flex:1;min-height:0;overflow:auto;padding:12px 16px;display:flex;flex-direction:column;gap:6px}.top{display:flex;align-items:center;gap:8px}.top strong{font-size:13px}.grow{flex:1}h4{margin:12px 0 2px;font-size:11px;text-transform:uppercase;letter-spacing:.06em;color:var(--dim)}.hint{font-size:11px;color:var(--dim);margin:0;overflow-wrap:anywhere}.row{display:flex;align-items:center;gap:8px;flex-wrap:wrap;padding:4px 0;border-bottom:1px solid var(--line)}code{font-family:monospace;font-size:12px;overflow-wrap:anywhere}.badge{font-size:10px;padding:1px 6px;border-radius:8px;border:1px solid var(--line);color:var(--dim)}.badge.allow{color:var(--accent);border-color:var(--accent)}.badge.deny{color:var(--bad);border-color:var(--bad)}form{display:flex;gap:6px;padding:6px 0 0;border:0}form input{flex:1;min-width:0;font:inherit;font-size:12px;padding:4px 7px}form button,.row button{font-size:11px}.actions{display:flex;align-items:center;gap:10px;margin-top:12px}.error{color:var(--bad);font-size:12px;white-space:pre-wrap;overflow-wrap:anywhere;margin:0}
</style>
