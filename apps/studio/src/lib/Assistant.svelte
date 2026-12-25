<script lang="ts">
  import { formatDate } from "./date-time";
  // The chat panel: a strip of tabs, each a conversation of its own (ChatTab.svelte) with its own
  // agent process. Every open tab stays mounted, so tabs work at the same time; the strip shows
  // which one works, waits for a permission answer or finished while it was not shown. The panel
  // is the same beside Design, Run and Results (ChatDock.svelte): the conversations go along.
  import catalog from "./agents.json";
  import { onMount, tick, untrack } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import ChatTab from './ChatTab.svelte';
  import Dropdown from './Dropdown.svelte';
  import {backend} from './backend';
  import type {ChatTransfer, TabDraft} from "./chat-link";
  import type {ChatState} from './agent-chat';
  import {fullAccessKey, type ModelChoice} from './chat-model';
  import {becomesUnread, closedChats, closeQuestion, emptyIndex, neighbour, previewIndex, tabShortcut, tabStatus, tabTitle, type ChatEntry, type ChatIndex, type TabAction, type TabReport} from './chat-tabs';
  const label = (id:string) => catalog.find(a => a.id === id)?.label ?? id;
  // `section`: the tab of Studio the panel is beside (Design, Run or Results).
  let {path, contextFocus, openEvidence, defaultAgent, section='design', open=true, preview=false, sync, onClose, undoTurn, onDetach, onAttach, resume, locked=false}: {contextFocus:import("./chat-ux").ChatFocus; openEvidence:import("./chat-ux").OpenEvidence; locked?:boolean; onDetach?:()=>void; onAttach?:()=>void; resume?:ChatTransfer; path:string; defaultAgent:string; open?:boolean /* the panel is shown by its dock */; section?:import('./chat-view').Section; preview?:boolean; sync:()=>Promise<void>; onClose:()=>void; undoTurn:(chat:string,id:string,files:string[])=>Promise<ChatState>}=$props();
  let index=$state<ChatIndex>(emptyIndex());
  let tabs=$state<Record<string, ReturnType<typeof ChatTab>>>({});
  let reports=$state<Record<string, TabReport>>({}), unread=$state<Record<string, boolean>>({});
  // The agent and model a new tab starts with: those of the tab it was opened from.
  let seeds=$state<Record<string, {agent:string; choice?:ModelChoice}>>({});
  let agents=$state<string[]>([]), discovering=$state(true), error=$state(''), loading=$state(true);
  let drafts=$state.raw<Record<string,TabDraft>>({});
  let renaming=$state(''), renameText=$state('');
  let generation=0, previewIds=0;
  // The host replaces its context whenever editor focus changes. Only a different
  // project should reload the tab strip and each conversation's draft.
  const projectPath=$derived(path);
  const active=$derived(index.active);
  const entry=(id:string) => index.chats.find(c => c.id === id);
  const title=(id:string) => tabTitle(entry(id), reports[id]?.firstPrompt);
  const status=(id:string) => tabStatus({running:!!reports[id]?.running, pending:reports[id]?.pending ?? 0, unread:!!unread[id]});
  const agentOf=(id:string) => reports[id]?.agent ?? entry(id)?.agent ?? defaultAgent;
  const closed=$derived(closedChats(index));
  // The tab shown is read, however it came to be shown (picked, a neighbour closed, reopened).
  $effect(()=>{if(active && unread[active])unread[active]=false;});
  const STATUS_TEXT={permission:'waiting for your answer', working:'working', unread:'finished, not read yet', idle:''};
  onMount(()=>{
    if(preview){agents=catalog.map(a=>a.id);discovering=false;return;}
    void invoke<string[]>('agent_list').then(found=>agents=found).catch(e=>error=String(e)).finally(()=>discovering=false);
  });
  /** The agent of a tab opened without another to start from. */
  const startAgent=() => agents.length && !agents.includes(defaultAgent) ? agents[0] : defaultAgent;
  // The project's tabs, as they were when it was last open; at least one.
  $effect(()=>{
    const current=projectPath, round=++generation;
    untrack(()=>{
      index=emptyIndex();reports={};unread={};seeds={};renaming='';error='';loading=true;
      if(resume){
        index=resume.index;unread=resume.unread;drafts={...resume.tabs};loading=false;
        return;
      }
      if(preview){void addTab(startAgent()).finally(()=>loading=false);return;}
      void invoke<ChatIndex>('agent_chats',{path:current}).then(async value=>{
        if(round!==generation)return;
        index=value;
        if(!value.open.length)await addTab(startAgent());
      }).catch(e=>{if(round===generation)error=String(e);}).finally(()=>{if(round===generation)loading=false;});
    });
  });
  /** Opens a new tab beside the active one; returns its id. */
  async function addTab(agent:string, choice?:ModelChoice):Promise<string|null>{
    const round=generation;
    try{
      let next:ChatIndex;
      if(preview){
        const now=Date.now();
        const added:ChatEntry={id:`preview-${++previewIds}`, title:'', agent, created:now, updated:now};
        next=previewIndex(index,{add:added});
      }else next=await invoke<ChatIndex>('agent_chat_new',{path,agent});
      if(round!==generation || !next.active)return null;
      seeds[next.active]={agent, choice};
      index=next;error='';
      await tick();
      tabs[next.active]?.focus();
      return next.active;
    }catch(e){error=String(e);return null;}
  }
  /** "+": a new chat with the agent and model of the tab shown. */
  function newTab(){
    const from=active ? tabs[active]?.current() : undefined;
    void addTab(from?.agent ?? startAgent(), from?.choice);
  }
  async function activate(id:string, focus=true){
    if(!index.open.includes(id))return;
    index.active=id;
    if(!preview)void invoke('agent_chat_activate',{path,chat:id}).catch(()=>{});
    if(focus){await tick();tabs[id]?.focus();}
  }
  /** Closes a tab, after asking when its agent still works; the agent is stopped. */
  async function closeTab(id:string){
    const question=closeQuestion(title(id), label(agentOf(id)), status(id));
    if(question && !(await (await backend).confirm(question)))return;
    const round=generation;
    try{
      const next=preview ? previewIndex(index,{close:id}) : await invoke<ChatIndex>('agent_chat_close',{path,chat:id});
      if(round!==generation)return;
      index=next;
      // A forgotten chat takes its remembered access level along.
      if(!next.chats.some(c=>c.id===id)){
        for(const {id:provider} of catalog)localStorage.removeItem(fullAccessKey(path,id,provider));
      }
      delete reports[id];delete unread[id];delete seeds[id];delete drafts[id];
      if(!next.open.length)await addTab(startAgent());
      else if(next.active){await tick();tabs[next.active]?.focus();}
    }catch(e){error=String(e);}
  }
  async function reopen(id:string){
    try{index=await invoke<ChatIndex>('agent_chat_reopen',{path,chat:id});error='';await tick();if(index.active)tabs[index.active]?.focus();}
    catch(e){error=String(e);}
  }
  function startRename(id:string){renaming=id;renameText=entry(id)?.renamed ? entry(id)!.title : title(id);}
  async function rename(id:string){
    if(renaming!==id)return;
    renaming='';
    const text=renameText.trim();
    if(preview){const e=entry(id);if(e){e.title=text;e.renamed=!!text;}return;}
    try{index=await invoke<ChatIndex>('agent_chat_rename',{path,chat:id,title:text});}catch(e){error=String(e);}
  }
  function report(id:string, value:TabReport){
    const previous=reports[id];
    if(becomesUnread({wasRunning:!!previous?.running, running:value.running, seen:id===index.active}))unread[id]=true;
    reports[id]=value;
  }
  function onAgent(id:string, agent:string){const e=entry(id);if(e)e.agent=agent;}
  function run(action:TabAction){
    if(action==='new')newTab();
    else if(action==='close'){if(active)void closeTab(active);}
    else{const next=neighbour(index.open, active, action==='next' ? 1 : -1);if(next)void activate(next);}
  }
  function keys(event:KeyboardEvent){
    const action=tabShortcut(event);
    if(!action || event.isComposing)return;
    event.preventDefault();event.stopPropagation();
    // Under Chat settings (a modal) the tab shortcuts do nothing, and go nowhere else either.
    if(event.target instanceof Element && event.target.closest("dialog"))return;
    run(action);
  }
  export function transfer():ChatTransfer {
    if(loading)throw new Error("Wait for Chat to load before moving it.");
    return {
      index:$state.snapshot(index), unread:$state.snapshot(unread),
      tabs:Object.fromEntries(index.open.map(id=>[id,tabs[id].transfer()])),
    };
  }
  export async function askAgent(message:string) {
    return active ? tabs[active]?.submit(message) ?? false : false;
  }
  /** Keep existing conversations, drafts and queued work intact. */
  export async function importDraft(message:string) {
    if (loading || locked) return false;
    const current = active ? tabs[active] : undefined;
    const round = generation;
    if (await current?.importDraft(message)) return true;
    if (generation !== round) return false;
    const from = current?.current();
    const id = await addTab(from?.agent ?? startAgent(), from?.choice);
    return id ? tabs[id]?.importDraft(message) ?? false : false;
  }
  /** Translate all of an import: in the tab shown when it can take it, else in a new tab. */
  export async function translateImport(project:string, chosen:string, message:string) {
    if(path!==project)return;
    let id=active && tabs[active]?.canTake(chosen) ? active : await addTab(chosen);
    if(!id)return;
    await tick();
    await tabs[id]?.translateImport(chosen, message);
  }
</script>
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<section class="agent-chat" inert={locked} aria-label="Agent chat" onkeydowncapture={keys}>
  <header>
    <span class="chat-icon" title="Agent chat">
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <path d="M7 4h10a4 4 0 0 1 4 4v6a4 4 0 0 1-4 4h-7l-6 4v-5a4 4 0 0 1-1-3V8a4 4 0 0 1 4-4Z" />
        <path d="M8 9h8M8 13h5" />
      </svg>
    </span>
    <div class="tabs" role="tablist" aria-label="Chats">
      {#each index.open as id (id)}
        {@const state=status(id)}
        <div class="tab" class:active={id===active} class:unread={state==='unread'} title="{title(id)} · {label(agentOf(id))}{STATUS_TEXT[state] ? ` · ${STATUS_TEXT[state]}` : ''} (double-click to rename)">
          {#if renaming===id}
            <input class="rename" aria-label="Chat name" placeholder={tabTitle(undefined, reports[id]?.firstPrompt)} bind:value={renameText} maxlength="80" {@attach el=>{el.focus();el.select();}}
              onblur={()=>void rename(id)} onkeydown={e=>{if(e.key==='Enter'){e.preventDefault();void rename(id);}else if(e.key==='Escape'){e.preventDefault();renaming='';}e.stopPropagation();}}/>
          {:else}
            <button role="tab" id="chat-tab-{id}" aria-controls="chat-panel-{id}" aria-selected={id===active} class="pick" onclick={()=>void activate(id)} ondblclick={()=>startRename(id)}
              onkeydown={e=>{if(e.key==='F2'){e.preventDefault();startRename(id);}else if(e.key==='ArrowRight'||e.key==='ArrowLeft'){e.preventDefault();const next=neighbour(index.open,id,e.key==='ArrowRight'?1:-1);if(next){void activate(next,false);void tick().then(()=>document.getElementById(`chat-tab-${next}`)?.focus());}}}}>
              {#if state==='working'}<span class="state spinner" role="img" aria-label="Working"></span>{:else if state==='permission'}<span class="state ask" role="img" aria-label="Waiting for your answer">!</span>{:else if state==='unread'}<span class="state dot" role="img" aria-label="Unread"></span>{/if}
              <span class="name">{title(id)}</span>
            </button>
          {/if}
          <button class="ghost close" aria-label="Close {title(id)}" title="Close chat (⌘W)" onclick={()=>void closeTab(id)}>×</button>
        </div>
      {/each}
    </div>
    <button class="ghost add" onclick={newTab} disabled={loading} aria-label="New chat" title="New chat with this agent and model (⌘T)">+</button>
    {#if !preview && closed.length}<Dropdown class="history" aria-label="Reopen a closed chat" title="Reopen a closed chat" value="" placeholder="Closed" onchange={id=>void reopen(id)}
      options={closed.map(c=>({value:c.id, label:c.title || 'Chat without a message', hint:`${label(c.agent)} · ${formatDate(new Date(c.updated).getTime())}`}))}/>{/if}
    <button class="ghost settings-button" aria-label="Chat settings" aria-haspopup="dialog" title="Chat settings" disabled={!active} onclick={()=>active && tabs[active]?.openSettings()}><span aria-hidden="true">⚙</span></button>
    {#if onAttach}
      <button class="ghost" onclick={onAttach} title="Return chat to Studio" aria-label="Attach chat">Attach</button>
    {:else}
      {#if onDetach}
        <button class="ghost" onclick={onDetach} disabled={loading} title="Detach chat into a separate window" aria-label="Detach chat">
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" aria-hidden="true">
            <path d="M7 3H2v11h11V9M9 2h5v5M14 2 7 9" />
          </svg>
        </button>
      {/if}
      <button class="ghost" onclick={onClose} aria-label="Hide chat">×</button>
    {/if}
  </header>
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#each index.open as id (id)}
    <ChatTab bind:this={tabs[id]} path={projectPath} chatId={id} initialAgent={seeds[id]?.agent ?? entry(id)?.agent ?? startAgent()} resume={drafts[id]} initialChoice={drafts[id]?.choice ?? seeds[id]?.choice}
      {agents} {discovering} {defaultAgent} {locked} visible={id===active} panelOpen={open} {section} {contextFocus} {openEvidence} {preview} {sync} {undoTurn}
      onReport={value=>report(id, value)} onAgent={agent=>onAgent(id, agent)}/>
  {/each}
</section>
<style>
.agent-chat{
  --chat-accent:color-mix(in srgb,var(--accent) 62%,var(--variable));
  --chat-edge:color-mix(in srgb,var(--chat-accent) 24%,var(--line));
  --chat-bg:color-mix(in srgb,var(--chat-accent) 5%,var(--bg));
  height:100%;display:flex;flex-direction:column;min-height:0;font-size:13px;
  background:linear-gradient(155deg,color-mix(in srgb,var(--chat-accent) 9%,var(--bg)),var(--chat-bg) 48%,var(--bg));container-type:inline-size;
}
.chat-icon{display:grid;place-items:center;flex:none;width:36px;color:var(--chat-accent)}
header{
  height:40px;display:flex;align-items:stretch;gap:3px;padding:0 6px;
  border-bottom:1px solid var(--chat-edge);flex:none;
  background:linear-gradient(110deg,color-mix(in srgb,var(--chat-accent) 22%,var(--panel)),color-mix(in srgb,var(--accent) 9%,var(--raised)));
}
header>button{align-self:center;font-size:11px;padding:2px 5px}
header :global(.history){align-self:center;font-size:11px;max-width:110px}
@container(max-width:350px){.chat-icon{display:none}header :global(.history){max-width:62px}}
.settings-button{width:28px;height:28px;display:grid;place-items:center;font-size:17px;line-height:1}
.add{font-size:16px!important;line-height:1;padding:0 7px!important}
.tabs{flex:1 1 auto;min-width:0;display:flex;align-items:stretch;overflow-x:auto;scrollbar-width:none}
.tabs::-webkit-scrollbar{display:none}
.tab{position:relative;display:flex;align-items:center;flex:0 1 auto;min-width:64px;max-width:170px;border-right:1px solid var(--line);color:var(--dim)}
.tab.active{background:color-mix(in srgb,var(--chat-accent) 12%,var(--panel));color:var(--text);font-weight:600}
.tab.active::after{content:"";position:absolute;left:0;right:0;bottom:0;height:2px;background:var(--chat-accent)}
.tab:hover{color:var(--text)}
.pick{flex:1;min-width:0;display:flex;align-items:center;gap:6px;height:100%;padding:0 4px 0 10px;border:0;border-radius:0;background:none;color:inherit;font-size:12px;cursor:pointer}
.name{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.unread .name{font-weight:600;color:var(--text)}
.close{flex:none;font-size:13px;line-height:1;padding:1px 4px;margin-right:4px;opacity:.55}
.tab:hover .close,.tab.active .close{opacity:1}
.rename{flex:1;min-width:0;margin:0 4px 0 8px;font:inherit;font-size:12px;padding:2px 5px}
.state{flex:none;width:9px;height:9px;box-sizing:border-box;border-radius:50%}
.spinner{border:1.5px solid color-mix(in srgb,var(--accent) 25%,transparent);border-top-color:var(--accent);animation:spin .8s linear infinite}
.dot{background:var(--accent)}
.ask{width:13px;height:13px;display:grid;place-items:center;font-size:9px;font-weight:700;background:var(--accent);color:var(--panel)}
@keyframes spin{to{transform:rotate(360deg)}}
@media(prefers-reduced-motion:reduce){.spinner{animation:none;border-color:var(--accent)}}
.error{color:var(--bad);font-size:12px;padding:6px 12px 0;margin:0;white-space:pre-wrap;overflow-wrap:anywhere}
</style>
