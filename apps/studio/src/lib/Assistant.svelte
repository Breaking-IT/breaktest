<script lang="ts">
  import catalog from "./agents.json";
  const label = (id:string) => catalog.find(a => a.id === id)?.label ?? id;
  import { onMount, tick, untrack } from 'svelte';
  // What Studio cannot confine for this agent, shown beside the picker.
  const access = (id:string) => catalog.find(a => a.id === id)?.access;
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import ChatMarkdown from './ChatMarkdown.svelte';
  import Dropdown from './Dropdown.svelte';
  import AgentPermissions from './AgentPermissions.svelte';
  import {emptyChat, type ChatState} from './agent-chat';
  import {backend} from './backend';
  import {catalogHint, choiceArguments, effortOptions, modelOptions, OTHER, readChoice, REFRESH, storeChoice, validModel, type ModelCatalog, type ModelChoice} from './chat-model';
  let {path, defaultAgent, preview=false, sync, onClose, undoTurn}: {path:string; defaultAgent:string; preview?:boolean; sync:()=>Promise<void>; onClose:()=>void; undoTurn:(agent:string,id:string,files:string[])=>Promise<ChatState>}=$props();
  let agent=$state(untrack(() => defaultAgent));
  let appliedDefault=untrack(() => defaultAgent);
  let permsOpen=$state(false), deciding=$state<string|null>(null);
  let agents=$state<string[]>([]), draft=$state(''), error=$state(''), sending=$state(false), fresh=$state(false);
  let screenshot=$state<File|null>(null);
  let previewUrl=$state('');
  $effect(()=>{
    const url=screenshot ? URL.createObjectURL(screenshot) : '';
    previewUrl=url;
    return ()=>{if(url)URL.revokeObjectURL(url);};
  });
  function paste(event:ClipboardEvent){
    const file=Array.from(event.clipboardData?.files ?? []).find(file=>file.type.startsWith('image/'));
    if(!file)return;
    event.preventDefault();
    if(!['image/png','image/jpeg','image/webp'].includes(file.type)){error='Paste a PNG, JPEG or WebP screenshot.';return;}
    if(file.size>16*1024*1024){error='Screenshot exceeds 16 MiB.';return;}
    screenshot=file;error='';
  }
  function imageData(file:File):Promise<string>{
    return new Promise((resolve,reject)=>{
      const reader=new FileReader();
      reader.onload=()=>resolve(String(reader.result).split(',')[1]);
      reader.onerror=()=>reject(reader.error);
      reader.readAsDataURL(file);
    });
  }
  // The model (and Codex's effort) chosen for the agent, and what its CLI offers.
  let choice=$state<ModelChoice>({}), offered=$state<ModelCatalog|null>(null);
  let otherOpen=$state(false), otherText=$state('');
  let catalogRound=0;
  async function loadModels(currentAgent:string, refresh=false){
    const round=++catalogRound;
    offered=null;
    let value:ModelCatalog;
    try{value=await (await backend).chatModels(currentAgent, refresh);}catch{value={models:[],status:'failed'};}
    if(round===catalogRound && agent===currentAgent)offered=value;
  }
  $effect(()=>{
    const currentAgent=agent;
    untrack(()=>{choice=readChoice(localStorage,currentAgent);otherOpen=false;offered=null;if(currentAgent)void loadModels(currentAgent);});
  });
  function setChoice(next:ModelChoice){choice=next;storeChoice(localStorage,agent,next);}
  function pickModel(value:string){
    if(value===REFRESH){void loadModels(agent,true);return;}
    if(value===OTHER){otherText=choice.model??'';otherOpen=true;return;}
    setChoice({...choice,model:value||undefined});
  }
  function useOther(){
    const name=otherText.trim();
    if(!validModel(name)){error='A model name has no spaces and only letters, digits and ._-/:@+[]=,~#; it cannot start with -.';return;}
    error='';otherOpen=false;setChoice({...choice,model:name});
  }
  let discovering=$state(true);
  let chat=$state<ChatState>(emptyChat('',''));
  let transcript:HTMLDivElement;
  let follow=$state(true);
  let generation=0;
  let loading=$state(false);
  let restored:Promise<void>=Promise.resolve();
  $effect(()=>{
    const preferred=defaultAgent;
    // A preference change can wait for a turn or a draft in the current chat.
    if(preferred===appliedDefault || chat.running || sending || screenshot || draft.trim())return;
    appliedDefault=preferred;
    agent=agents.length && !agents.includes(preferred) ? agents[0] : preferred;
  });
  $effect(()=>{
    const currentPath=path,currentAgent=agent,round=++generation;
    chat=emptyChat(currentPath,currentAgent);fresh=false;permsOpen=false;deciding=null;error='';draft='';screenshot=null;loading=!preview;
    if(!preview)restored=invoke<ChatState>('agent_chat_state',{path:currentPath,agent:currentAgent}).then(value=>{if(round===generation && !chat.turns.length)chat=value;}).catch(e=>{if(round===generation)error=String(e);}).finally(()=>{if(round===generation)loading=false;});
  });
  onMount(()=>{
    if(preview){agents=catalog.map(a=>a.id);discovering=false;return;}
    let disposed=false,unlisten:(()=>void)|undefined;
    void invoke<string[]>('agent_list').then(found=>{agents=found;if(found.length&&!found.includes(agent))agent=found[0];}).catch(e=>error=String(e)).finally(()=>discovering=false);
    void listen<ChatState>('bt-agent-chat',e=>{if(e.payload.path===path&&e.payload.agent===agent){chat=e.payload;fresh=false;}}).then(off=>{if(disposed)off();else unlisten=off;}).catch(e=>error=String(e));
    return ()=>{disposed=true;unlisten?.();};
  });
  $effect(()=>{chat.turns;chat.running;chat.pending;if(follow)void tick().then(()=>{if(transcript)transcript.scrollTop=transcript.scrollHeight;});});
  export async function translateImport(project:string, chosen:string, message:string) {
    if(path!==project)return;
    if(sending||chat.running){error='Wait for the current chat turn to finish, then retry Translate all.';return;}
    if(agent!==chosen && (draft.trim() || screenshot)){error='Send or clear your draft before switching the chat agent for translation.';return;}
    agent=chosen;
    await tick();
    const round=generation;
    await restored;
    if(path!==project || agent!==chosen || round!==generation)return;
    if(preview){error='Open the desktop app to translate imported scripts.';return;}
    if(chat.running||sending){error='Wait for the current chat turn to finish, then retry Translate all.';return;}
    await send(message, true);
  }
  async function send(message=draft, preserveDraft=false){
    const attachment=preserveDraft ? null : screenshot;
    if((!message.trim() && !attachment)||loading||sending||chat.running||preview)return;
    const currentPath=path,currentAgent=agent,round=generation,chosen=choiceArguments(choice);
    sending=true;error='';follow=true;
    try{
      await sync();
      if(round!==generation)return;
      const image=attachment ? await imageData(attachment) : null;
      if(round!==generation)return;
      const state=await invoke<ChatState>('agent_send',{path:currentPath,agent:currentAgent,prompt:message,newChat:fresh,image,...chosen});
      if(round===generation){if(chat.turns.at(-1)?.id!==state.turns.at(-1)?.id)chat=state;if(!preserveDraft){draft='';screenshot=null;}fresh=false;}
    }catch(e){if(round===generation)error=String(e);}finally{sending=false;}
  }
  async function decide(requestId:string, decision:'once'|'always'|'deny'){
    if(deciding||preview)return;
    const currentPath=path,currentAgent=agent,round=generation;
    deciding=requestId;
    try{const state=await invoke<ChatState>('agent_permission',{path:currentPath,agent:currentAgent,requestId,decision});if(round===generation)chat=state;}
    catch(e){if(round===generation)error=String(e);}
    finally{if(round===generation)deciding=null;}
  }
  async function stop(){try{await invoke('agent_stop',{path,agent});}catch(e){error=String(e);}}
  async function reset(){
    if(chat.running||sending)return;
    const round=++generation; sending=true; loading=false; error='';
    try {
      const value=preview?emptyChat(path,agent):await invoke<ChatState>('agent_new_chat',{path,agent});
      if(round===generation){chat=value;fresh=false;draft='';screenshot=null;}
    }catch(e){if(round===generation)error=String(e);}finally{sending=false;}
  }
</script>
<section class="agent-chat" aria-label="Agent chat">
  <header><strong>Chat</strong><span class="grow"></span>{#if agent==='claude'&&!preview}<button class="ghost" onclick={()=>permsOpen=!permsOpen} aria-pressed={permsOpen} title="Rules for what Claude Code may run in this project">Permissions</button>{/if}<button class="ghost" onclick={reset} disabled={chat.running||sending} title="Start a new conversation">New chat</button><button class="ghost" onclick={onClose} aria-label="Hide chat">×</button></header>
  <div class="connection"><label>Agent <Dropdown aria-label="Chat agent" bind:value={agent} placeholder="Select agent" disabled={chat.running||sending||!agents.length} options={agents.map(value=>({value,label:label(value)}))}/></label>
    {#if agent}<label>Model <Dropdown class="model-pick" aria-label="Chat model" value={choice.model ?? ''} unset={!choice.model} onchange={pickModel} disabled={chat.running||sending||!agents.length||agent==='antigravity'} options={modelOptions(agent,offered,choice)}/></label>{/if}
    {#if agent==='codex'}<label>Effort <Dropdown aria-label="Reasoning effort" value={choice.effort ?? ''} unset={!choice.effort} onchange={value=>setChoice({...choice,effort:value||undefined})} disabled={chat.running||sending||!agents.length} options={effortOptions(offered,choice)}/></label>{/if}
    <span class="connection-state">{discovering?'Looking for installed CLIs…':!agents.length?'No CLI detected':loading?'Restoring conversation…':chat.running?'Working…':chat.session&&!fresh?'Conversation connected':'Ready'}</span></div>
  {#if otherOpen}<form class="other-model" onsubmit={e=>{e.preventDefault();useOther();}}><input aria-label="Model name" placeholder="Model name, as the CLI takes it" bind:value={otherText} disabled={chat.running||sending} onkeydown={e=>{if(e.key==='Escape')otherOpen=false;e.stopPropagation();}}/><button type="submit" disabled={!otherText.trim()||chat.running||sending}>Use</button><button type="button" class="ghost" onclick={()=>otherOpen=false}>Cancel</button></form>{/if}
  {#if catalogHint(agent,offered)}<p class="hint notice">{catalogHint(agent,offered)}</p>{/if}
  {#if access(agent)}<p class="hint notice">{access(agent)}</p>{/if}
  {#if permsOpen&&agent==='claude'&&!preview}<AgentPermissions {path} onClose={()=>permsOpen=false}/>{:else}
  <div class="transcript" role="log" aria-label="Conversation" aria-live="polite" bind:this={transcript} onscroll={()=>follow=transcript.scrollHeight-transcript.scrollTop-transcript.clientHeight<70}>
    {#if !chat.turns.length}
      <div class="welcome"><div class="mark">✦</div><h3>Work on this plan together</h3><p>Ask a question, change a request, or fix a failing check. Changes appear directly in the editor.</p>
        <button class="suggestion" onclick={()=>draft='Explain what this plan does.'}>Explain this plan</button>
        <button class="suggestion" onclick={()=>draft='Validate the current plan and help me fix any failures.'}>Validate and fix failures</button>
      </div>
    {/if}
    {#each chat.turns as turn (turn.id)}
      <article class="user"><span class="who">You</span><div>{turn.prompt}</div>{#if turn.screenshot}<small class="hint">Screenshot attached</small>{/if}</article>
      <article class="assistant"><span class="who">{label(agent)} · {turn.model ?? (turn.status === 'running' ? 'Awaiting model' : 'Model unreported')} · {turn.effort ? turn.effort + ' reasoning' : 'Reasoning unreported'}</span>
        {#if turn.activity.length}<details class="activity" open={turn.status==="running"||turn.activity.some(item=>item.note)}><summary>{turn.activity.length} tool {turn.activity.length===1?'call':'calls'}</summary>{#each turn.activity as item}<div><span>{item.status==='running'&&turn.status==='running'?'◌':item.status==='failed'?'!':'✓'}</span> {item.label}{#if item.note}<small class="note">{item.note}</small>{/if}</div>{/each}</details>{/if}
        {#if turn.text}<div class="reply"><ChatMarkdown text={turn.text} /></div>{/if}
        {#if turn.status==='running'}<div class="working-bubble" role="status"><span class="working-dots" aria-hidden="true"><i></i><i></i><i></i></span><span>Still working…</span></div>{/if}
        {#if turn.files?.length}
          <details><summary>{turn.files.length} changed {turn.files.length===1?'file':'files'}</summary>{#each turn.files as file}<div>{file}</div>{/each}</details>
          {#if turn.undone}<small>Changes undone</small>
          {:else if chat.undoable?.includes(turn.id)}<button disabled={chat.running || sending} onclick={async()=>{sending=true;try{chat=await undoTurn(agent, turn.id, turn.files!);}catch(e){error=String(e);}finally{sending=false;}}}>Undo this turn</button>{/if}
        {/if}
        {#if turn.editError}<p role="alert">{turn.editError}</p>{/if}
        {#if turn.error}<p class="error">{turn.error}</p>{/if}
        {#if turn.status==='stopped'}<p class="hint">Stopped</p>{/if}
      </article>
    {/each}
  </div>
  {/if}
  {#each chat.pending ?? [] as req (req.id)}
    <div class="approval" role="alertdialog" aria-label="Permission request: {req.tool}" aria-describedby="perm-{req.id}">
      <div id="perm-{req.id}"><strong>{label(agent)} wants to use {req.tool}</strong><pre>{req.summary}</pre><small class="hint">in {req.folder}</small>{#if req.reason}<small class="hint">{req.reason}</small>{/if}</div>
      <div class="approval-actions"><button class="primary" disabled={!!deciding} onclick={()=>decide(req.id,'once')}>Allow once</button>{#if req.rule}<button disabled={!!deciding} title={req.rule} onclick={()=>decide(req.id,'always')}>Always allow for this project</button>{/if}<button class="ghost" disabled={!!deciding} onclick={()=>decide(req.id,'deny')}>Deny</button></div>
      {#if req.rule}<small class="hint">Always allow saves the rule <code>{req.rule}</code> under Permissions</small>{:else}<small class="hint">No rule can cover this exact command, so it can only be allowed once.</small>{/if}
    </div>
  {/each}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#if chat.storageError}<p class="error" role="alert">Chat history could not be saved: {chat.storageError}</p>{/if}
  {#if preview}<p class="hint notice">Open the desktop app to connect your installed CLI.</p>{:else if !discovering&&!agents.length}<p class="hint notice">Install and sign in to a supported CLI ({catalog.map(a=>a.label).join(', ')}), then restart Studio.</p>{/if}
  <form onsubmit={e=>{e.preventDefault();void send();}}>
    {#if previewUrl}<div class="attachment"><img src={previewUrl} alt="Pasted screenshot"/><button type="button" disabled={sending} onclick={()=>screenshot=null}>Remove screenshot</button></div>{/if}
    <textarea onpaste={paste} aria-label="Message" placeholder="Message about this plan or paste a screenshot…" rows="3" bind:value={draft} disabled={sending||preview||!agents.length} onkeydown={e=>{if(e.key==='Enter'&&!e.shiftKey&&!e.isComposing){e.preventDefault();void send();}e.stopPropagation();}}></textarea>
    <div class="composer-actions"><span class="hint">Enter to send · Shift+Enter for a new line</span><span class="grow"></span>{#if chat.running}<button type="button" onclick={stop}>Stop</button>{:else}<button class="primary" type="submit" disabled={loading||sending||(!draft.trim()&&!screenshot)||preview||!agents.length}>{sending?'Connecting…':'Send'}</button>{/if}</div>
  </form>
</section>
<style>
.note{display:block;white-space:normal;overflow-wrap:anywhere;padding-left:16px;color:var(--dim)}.approval{flex:none;max-height:45%;overflow:auto;margin:0 12px 10px;padding:10px 12px;border:1px solid var(--accent);border-radius:9px;background:var(--raised);display:flex;flex-direction:column;gap:8px}.approval pre{margin:6px 0;max-height:120px;overflow:auto;white-space:pre-wrap;overflow-wrap:anywhere;font-family:monospace;font-size:12px;padding:8px;background:var(--bg);border:1px solid var(--line);border-radius:6px}.approval small{display:block}.approval code{font-family:monospace;overflow-wrap:anywhere}.approval-actions{display:flex;gap:6px;flex-wrap:wrap}.approval-actions button{font-size:12px}.attachment{display:flex;align-items:center;gap:8px;margin-bottom:8px}.attachment img{max-width:45%;max-height:90px;object-fit:contain}
.agent-chat{height:100%;display:flex;flex-direction:column;min-height:0;background:var(--panel);font-size:13px}header{height:37px;display:flex;align-items:center;gap:8px;padding:0 12px;border-bottom:1px solid var(--line);background:var(--raised);flex:none}header strong{font-size:11px;text-transform:uppercase;letter-spacing:.06em;color:var(--dim)}header button{font-size:11px;padding:2px 5px}.grow{flex:1}.connection{padding:10px 12px;display:flex;align-items:center;gap:10px;border-bottom:1px solid var(--line);flex-wrap:wrap}.connection label{display:flex;gap:7px;align-items:center;font-size:11px;color:var(--dim)}.connection :global(.dropdown){font-size:12px}.connection :global(.model-pick){max-width:200px}.other-model{display:flex;gap:6px;padding:8px 12px 0;border:0}.other-model input{flex:1;min-width:0;font:inherit;font-size:12px;padding:4px 7px}.other-model button{font-size:11px}.connection-state{font-size:10px;color:var(--dim);margin-left:auto}.transcript{flex:1;min-height:0;overflow:auto;padding:16px;scrollbar-gutter:stable}.welcome{padding:24px 4px;color:var(--dim)}.mark{color:var(--accent);font-size:24px}h3{font-size:15px;color:var(--text);font-weight:600}.welcome p{line-height:1.6}.suggestion{display:block;text-align:left;width:100%;margin:8px 0;background:var(--bg);font-size:12px}.who{font-size:11px;font-weight:600;color:var(--dim);display:block;margin-bottom:7px}article{margin-bottom:20px;overflow-wrap:anywhere;white-space:pre-wrap;line-height:1.6}.user{padding:11px 13px;border:1px solid var(--line);border-radius:9px;background:var(--bg)}.assistant{padding:0 3px}.reply{white-space:normal}.reply :global(p){margin:0 0 .8em}.reply :global(p:last-child){margin-bottom:0}.reply :global(h1),.reply :global(h2),.reply :global(h3){font-size:1.1em;margin:1em 0 .5em;color:var(--text)}.reply :global(ul),.reply :global(ol){padding-left:1.5em;margin:.6em 0}.reply :global(pre){overflow:auto;white-space:pre;padding:12px;background:var(--bg);border:1px solid var(--line);border-radius:6px}.reply :global(code){font-family:monospace;font-size:.9em;background:var(--bg);padding:.1em .25em;border-radius:3px}.reply :global(pre code){padding:0}.reply :global(blockquote){margin:.8em 0;padding-left:12px;border-left:3px solid var(--line);color:var(--dim)}.reply :global(table){display:block;overflow:auto;border-collapse:collapse;margin:.8em 0}.reply :global(th),.reply :global(td){border:1px solid var(--line);padding:5px 8px;text-align:left}.reply :global(a){color:var(--accent)}.reply :global(hr){border:0;border-top:1px solid var(--line);margin:1em 0}.activity{font-size:11px;color:var(--dim);margin:8px 0;white-space:normal}.activity summary{cursor:pointer}.activity div{padding:3px 0}.hint{font-size:11px;color:var(--dim)}.error{color:var(--bad);font-size:12px;padding:0 12px;white-space:pre-wrap;overflow-wrap:anywhere}.notice{padding:0 12px}form{padding:12px;border-top:1px solid var(--line);flex:none}textarea{display:block;box-sizing:border-box;width:100%;resize:vertical;min-height:70px;max-height:200px;font:inherit;padding:10px;line-height:1.5}.composer-actions{display:flex;gap:8px;align-items:center;margin-top:8px}.composer-actions .hint{font-size:10px}
.working-bubble{display:flex;align-items:center;gap:9px;width:fit-content;margin-top:12px;padding:9px 12px;border:1px solid var(--line);border-radius:12px;background:var(--raised);color:var(--dim);font-size:12px;white-space:normal}.working-dots{display:flex;gap:4px}.working-dots i{width:4px;height:4px;border-radius:50%;background:currentColor;animation:working-pulse 1.2s infinite}.working-dots i:nth-child(2){animation-delay:.2s}.working-dots i:nth-child(3){animation-delay:.4s}@keyframes working-pulse{0%,80%,100%{opacity:.3}40%{opacity:1}}@media(prefers-reduced-motion:reduce){.working-dots i{animation:none}}
</style>
