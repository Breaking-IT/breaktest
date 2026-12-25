<script lang="ts">
  import { formatTime } from "./date-time";
  // One conversation of the chat (a tab): its own agent process and CLI session, transcript,
  // model choice, queue, turn timer and permission requests. Every tab of the panel stays
  // mounted, so a tab that is not shown keeps working, queueing and asking.
  import catalog from "./agents.json";
  const label = (id:string) => catalog.find(a => a.id === id)?.label ?? id;
  import { onMount, tick, untrack } from 'svelte';
  // What Studio cannot confine for this agent, shown under the chat's summary line and beside the picker in Chat settings.
  const access = (id:string) => catalog.find(a => a.id === id)?.access;
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { drag } from './pointer-drag';
  import {copyText, fileReference, progressSummary, type ChatFocus, type OpenEvidence} from './chat-ux';
  import ChatReview from './ChatReview.svelte';
  import ChatMarkdown from './ChatMarkdown.svelte';
  import Dropdown from './Dropdown.svelte';
  import {emptyChat, type ChatActivity, type ChatState} from './agent-chat';
  import type {TabDraft} from "./chat-link";
  import type {TabReport} from './chat-tabs';
  import {MARK_SIGN, toolFold, toolMark, turnLayout, turnTime} from './chat-turn';
  import {CHAT_DEMO, playChatDemo, type ChatDemo} from './mock-chat';
  import {batchPrompt, delivery, draftAfterStop, editQueued, nextBatch, queueStatus, removeQueued, unreadFollowUps, type QueuedMessage} from './chat-queue';
  // Whether the agent's CLI reads messages while it works (agents.json `followUp`).
  const takesFollowUps = (id:string) => !!(catalog.find(a => a.id === id) as {followUp?:boolean}|undefined)?.followUp;
  import {backend} from './backend';
  import {catalogHint, choiceArguments, effortOptions, fullAccessKey, modelOptions, OTHER, readChoice, REFRESH, storeChoice, validModel, type ModelCatalog, type ModelChoice} from './chat-model';
  import type {Section} from './chat-view';
  // What an empty chat offers under each of Studio's tabs: the agent is told which one is shown.
  const WELCOME:Record<Section,{title:string; text:string; about:string; suggestions:[label:string, message:string][]}>={
    design:{title:'Work on this plan together', text:'Ask a question, change a request, or fix a failing check. Changes appear directly in the editor.', about:'this plan',
      suggestions:[['Explain this plan','Explain what this plan does.'],['Validate and fix failures','Validate the current plan and help me fix any failures.']]},
    run:{title:'Ask about this run', text:'The agent reads what the Run tab shows: the load, the response times, the errors and the log, of the time range you zoomed to. It can start a test here, follow it and stop it when you ask.', about:'this run',
      suggestions:[['Summarize this run','Summarize how this run is going: load, response times, errors and thresholds.'],['Explain the errors','Which errors does this run have, and what is their likely cause?'],['Run and watch a test','Start the load test selected on the Run tab, follow it, and stop it if the error rate passes 5%. Then summarize the result.']]},
    results:{title:'Ask about these results', text:'The agent reads the saved runs: the one shown here with the time range you zoomed to, a comparison, or the list. It can open a run or a comparison for you.', about:'these results',
      suggestions:[['Summarize what is shown','Summarize the results shown here: load, response times, errors and thresholds.'],['Compare with the previous run','Compare the run shown with the previous run of the same test and tell me what changed. Open the comparison.']]},
  };
  let {path, contextFocus, openEvidence, chatId, resume, locked, initialAgent, initialChoice, agents, discovering, defaultAgent, visible, panelOpen=true, section='design', preview=false, sync, undoTurn, onReport, onAgent}: {
    path:string; contextFocus:ChatFocus; openEvidence:OpenEvidence; chatId:string; locked:boolean; resume?:TabDraft; initialAgent:string; initialChoice?:ModelChoice; agents:string[]; discovering:boolean; defaultAgent:string; visible:boolean; panelOpen?:boolean; section?:Section; preview?:boolean;
    sync:()=>Promise<void>; undoTurn:(chat:string,id:string,files:string[])=>Promise<ChatState>;
    onReport:(report:TabReport)=>void; onAgent:(agent:string)=>void}=$props();
  let agent=$state(untrack(() => initialAgent));
  let appliedDefault=untrack(() => defaultAgent);
  let settingsDialog:HTMLDialogElement|undefined=$state();
  const standardAccess: Record<string,string> = {
    codex:'Codex can run commands with network access. The sandbox limits writes to the workspace and temporary folders.',
    claude:'Uses project rules, including previous approvals. Claude asks when a tool needs approval.',
    opencode:'Studio allows project tools, common shell commands and Python scripts in .bt/scratch. A script runs with your account’s access.',
    copilot:'Copilot can write in the project and use BreakTest tools. Shell commands require Full access.',
  };
  const accessKey=$derived(fullAccessKey(path,chatId,agent));
  let fullAccess=$derived(localStorage.getItem(accessKey)==='true');
  function setFullAccess(enabled:boolean){
    fullAccess=enabled;
    if(enabled)localStorage.setItem(accessKey,'true');
    else localStorage.removeItem(accessKey);
  }
  let modelError=$state('');
  let deciding=$state<string|null>(null);
  let draft=$state(''), error=$state(''), sending=$state(false);
  let composer:HTMLTextAreaElement|undefined=$state();
  async function navigate(reference:string){
    try { await openEvidence(reference); }
    catch (e) { error=String(e); }
  }
  let reviewing = $state("");
  let composerHeight=$state<number>();
  const clampHeight=(height:number)=>Math.max(52,Math.min(200,height));
  function resizeComposer(event:PointerEvent){
    if(!composer)return;
    const initial=composer.offsetHeight;
    drag(event,(_,dy)=>composerHeight=clampHeight(initial-dy));
  }
  function resizeKey(event:KeyboardEvent){
    if(!composer || (event.key!=='ArrowUp' && event.key!=='ArrowDown'))return;
    event.preventDefault();
    composerHeight=clampHeight(composer.offsetHeight+(event.key==='ArrowUp'?16:-16));
  }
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
    let value:ModelCatalog;
    try{value=await (await backend).chatModels(currentAgent, refresh);}catch{value={models:[],status:'failed'};}
    if(round===catalogRound && agent===currentAgent)offered=value;
  }
  // A new tab starts with the model of the tab it was opened from; another agent with its own.
  let seeded=untrack(() => initialChoice ? initialAgent : '');
  $effect(()=>{
    const currentAgent=agent;
    untrack(()=>{
      choice=seeded===currentAgent && initialChoice ? {...initialChoice} : readChoice(localStorage,currentAgent);seeded='';
      otherOpen=false;offered=null;if(currentAgent)void loadModels(currentAgent);
    });
  });
  function setChoice(next:ModelChoice){choice=next;storeChoice(localStorage,agent,next);}
  function pickModel(value:string){
    if(value===REFRESH){void loadModels(agent,true);return;}
    if(value===OTHER){modelError='';otherText=choice.model??'';otherOpen=true;return;}
    setChoice({...choice,model:value||undefined});
  }
  function useOther(){
    const name=otherText.trim();
    if(!validModel(name)){modelError='A model name has no spaces and only letters, digits and ._-/:@+[]=,~#; it cannot start with -.';return;}
    modelError='';otherOpen=false;setChoice({...choice,model:name});
  }
  let chat=$state<ChatState>(emptyChat('',''));
  let transcript=$state<HTMLDivElement>();
  let follow=$state(true);
  let generation=0;
  let loading=$state(false);
  let restored:Promise<void>=Promise.resolve();
  let demo:ChatDemo|null=null;
  // Messages written while the agent works; `held` after sending them failed, until the user
  // sends them. The tab is one conversation, so it has one queue.
  let queue=$state<QueuedMessage[]>([]), held=$state(false);
  let queueId=0, editing=$state(''), editText=$state('');
  let followingUp=0;
  export function transfer():TabDraft {
    if(sending || followingUp || deciding || loading)throw new Error("Chat is updating. Try moving it again in a moment.");
    return $state.snapshot({draft, screenshot, choice, queue, queueId, held, editing, editText, error});
  }
  const busy=$derived(chat.running || sending);
  const queued=$derived(queueStatus({queued:queue.length, busy, held, last:chat.turns.at(-1)?.status}));
  const mode=$derived(delivery({busy, followUp:takesFollowUps(agent), queued:queue.length, screenshot:!!screenshot}));
  // A conversation stays with its agent: the agent of a tab changes only before its first message.
  const agentFixed=$derived(chat.turns.length>0 || busy || loading);
  $effect(()=>{
    const preferred=defaultAgent;
    // A preference change applies to a tab that has nothing in it yet.
    if(preferred===appliedDefault || agentFixed || screenshot || draft.trim() || queue.length)return;
    appliedDefault=preferred;
    const next=agents.length && !agents.includes(preferred) ? agents[0] : preferred;
    if(next!==agent)untrack(()=>void pickAgent(next));
  });
  // The tab strip shows what the tab does and names it after its first message.
  $effect(()=>{
    const value={agent, running:chat.running || sending, pending:chat.pending?.length ?? 0, firstPrompt:chat.turns[0]?.prompt};
    untrack(()=>onReport(value));
  });
  $effect(()=>{
    const currentPath=path,currentChat=chatId,round=++generation,currentAgent=untrack(()=>agent);
    chat=emptyChat(currentPath,currentAgent);deciding=null;error='';loading=!preview;
    const saved=untrack(()=>resume);
    if(saved)({draft, screenshot, queue, queueId, held, editing, editText, error}=saved);
    demo=preview && CHAT_DEMO && untrack(()=>visible) ? playChatDemo(currentPath,currentAgent,value=>chat=value,()=>round===generation) : null;
    if(!preview)restored=invoke<ChatState>('agent_chat_state',{path:currentPath,chat:currentChat}).then(value=>{if(round===generation && !chat.turns.length){chat=value;agent=value.agent;}}).catch(e=>{if(round===generation){error=String(e);if(queue.length)held=true;}}).finally(()=>{if(round===generation)loading=false;});
  });
  onMount(()=>{
    if(preview)return;
    let disposed=false,unlisten:(()=>void)|undefined;
    // Every tab hears every chat's events; each takes its own conversation's.
    void listen<ChatState>('bt-agent-chat',e=>{if(e.payload.path===path&&e.payload.chat===chatId)chat=e.payload;}).then(off=>{if(disposed)off();else unlisten=off;}).catch(e=>error=String(e));
    return ()=>{disposed=true;unlisten?.();};
  });
  // An agent found once the CLIs are listed, when the tab's own is not installed.
  $effect(()=>{if(!discovering && agents.length && !agents.includes(agent) && !agentFixed)untrack(()=>void pickAgent(agents[0]));});
  /** Chooses the tab's agent, before its first message. */
  async function pickAgent(next:string){
    if(next===agent)return;
    if(agentFixed){error='This chat keeps its agent; open a new tab (+) to talk to another one.';return;}
    const previous=agent;
    agent=next;error='';
    if(preview){chat=emptyChat(path,next);onAgent(next);return;}
    try{chat=await invoke<ChatState>('agent_chat_agent',{path,chat:chatId,agent:next});onAgent(next);}
    catch(e){agent=previous;error=String(e);}
  }
  /** The agent and model choice a new tab opened from this one starts with. */
  export function current():{agent:string; choice:ModelChoice}{return {agent, choice:{...choice}};}
  export function openSettings(){if(visible && panelOpen)settingsDialog?.showModal();}
  // A modal dialog in a hidden panel would still block the window: it closes with its tab and with the panel.
  $effect(()=>{if(!visible || !panelOpen)settingsDialog?.close();});
  export function focus(){composer?.focus();}
  // A tab shown again follows its conversation from where it is.
  $effect(()=>{if(visible && follow)void tick().then(()=>{if(transcript)transcript.scrollTop=transcript.scrollHeight;});});
  // The clock of a running turn ticks while one runs; started and ended times come from the turn.
  let now=$state(Date.now());
  $effect(()=>{
    if(!chat.turns.some(turn=>turn.status==='running'))return;
    now=Date.now();
    const timer=setInterval(()=>now=Date.now(),1000);
    return ()=>clearInterval(timer);
  });
  $effect(()=>{chat.turns;chat.running;chat.pending;if(follow)void tick().then(()=>{if(transcript)transcript.scrollTop=transcript.scrollHeight;});});
  export async function importDraft(message:string):Promise<boolean> {
    const round=generation;
    await restored;
    if (round!==generation || busy || queue.length || draft || screenshot || chat.turns.length) return false;
    draft=message;
    composerHeight=200;
    void tick().then(()=>{
      composer?.focus();
      composer?.setSelectionRange(0,0);
    });
    return true;
  }
  /** Whether this tab can take a request for `chosen` now: idle, and with that agent or empty. */
  export function canTake(chosen:string):boolean{return !busy && !queue.length && !draft.trim() && !screenshot && (agent===chosen || !chat.turns.length);}
  export async function translateImport(chosen:string, message:string) {
    const round=generation;
    await restored;
    if(round!==generation)return;
    if(preview){error='Open the desktop app to translate imported scripts.';return;}
    if(sending||chat.running){error='Wait for the current chat turn to finish, then retry Translate all.';return;}
    if(agent!==chosen)await pickAgent(chosen);
    if(agent!==chosen)return;
    await send(message, null, false);
  }
  /** The composer's message: a turn of its own when the agent is idle; while it works, into the
   * running turn where the CLI reads messages then, else into the queue. */
  export async function submit(inline?:string):Promise<boolean>{
    // Inline requests leave the composer's draft and screenshot untouched.
    const composerRequest=inline===undefined;
    const text=inline ?? draft, attachment=composerRequest ? screenshot : null;
    if((!text.trim() && !attachment)||loading||(preview && !demo)||!agents.length)return false;
    const route=delivery({busy, followUp:takesFollowUps(agent), queued:queue.length, screenshot:!!attachment});
    if(route==='send')return send(text, attachment, composerRequest);
    if(composerRequest){draft='';screenshot=null;}
    follow=true;error='';
    if(route==='turn'){
      followingUp++;
      try{if(await followUp(text))return true;}finally{followingUp--;}
    }
    queue=[...queue, {id:`queued-${++queueId}`, text, screenshot:attachment}];
    return true;
  }
  async function followUp(text:string):Promise<boolean>{
    if(preview)return demo?.followUp(text) ?? false;
    try{return await invoke<boolean>('agent_follow_up',{path,chat:chatId,prompt:text});}catch(e){error=String(e);return false;}
  }
  /** Starts a turn; false when it did not start (the error says why). */
  async function send(message:string, attachment:File|null, clearDraft:boolean):Promise<boolean>{
    if((!message.trim() && !attachment)||loading||sending||chat.running)return false;
    if(preview){
      if(!demo)return false;
      demo.send(message);
      if(clearDraft){draft='';screenshot=null;}
      return true;
    }
    const currentPath=path,currentAgent=agent,round=generation,chosen={...choiceArguments(choice),fullAccess,maxSteps:agent==='opencode'?choice.maxSteps:null};
    sending=true;error='';follow=true;
    try{
      await sync();
      if(round!==generation)return false;
      const image=attachment ? await imageData(attachment) : null;
      if(round!==generation)return false;
      const state=await invoke<ChatState>('agent_send',{path:currentPath,chat:chatId,agent:currentAgent,prompt:message,image,...chosen});
      if(round!==generation)return false;
      if(chat.turns.at(-1)?.id!==state.turns.at(-1)?.id)chat=state;
      if(clearDraft){draft='';screenshot=null;}
      return true;
    }catch(e){if(round===generation)error=String(e);return false;}finally{sending=false;}
  }
  async function decide(requestId:string, decision:'once'|'always'|'deny'){
    if(deciding||preview)return;
    const currentPath=path,round=generation;
    deciding=requestId;
    try{const state=await invoke<ChatState>('agent_permission',{path:currentPath,chat:chatId,requestId,decision});if(round===generation)chat=state;}
    catch(e){if(round===generation)error=String(e);}
    finally{if(round===generation)deciding=null;}
  }
  /** Sends the queue's next messages together as one turn; held again if that fails. */
  async function sendQueued(){
    const {batch,rest}=nextBatch(queue);
    if(!batch.length)return;
    queue=rest;held=false;
    if(!await send(batchPrompt(batch), batch.find(m=>m.screenshot)?.screenshot ?? null, false)){
      queue=[...batch, ...queue];held=true;
    }
  }
  // Once the turn completed, the queue goes out on its own; after a failed or stopped turn it
  // waits for Send now, and it never goes out while one of its messages is being edited.
  // During attachment the snapshot already contains these messages. Only the window
  // that keeps the conversation after the acknowledgement may send them.
  $effect(()=>{if(!locked && queued==='ready' && !loading && !editing)untrack(()=>void sendQueued());});
  /** Stop ends the turn and returns what the agent has not read (messages sent into the turn and
   * the queue) to the message box, so nothing is sent or lost without the user seeing it. */
  async function stop(){
    const waiting=queue;
    draft=draftAfterStop(unreadFollowUps(chat.turns.at(-1)), waiting, draft);
    screenshot=screenshot ?? waiting.find(m=>m.screenshot)?.screenshot ?? null;
    queue=[];editing='';
    if(preview){demo?.stop();return;}
    try{await invoke('agent_stop',{path,chat:chatId});}catch(e){error=String(e);}
  }
  function saveEdit(id:string){queue=editQueued(queue, id, editText);editing='';}
</script>
{#snippet call(item:ChatActivity, running:boolean)}
  {@const mark=toolMark(item, running)}
  <li class="tool" title={item.label}><span class="sign mark-{mark}" aria-label={mark}>{MARK_SIGN[mark]}</span><span class="label">{item.label}</span>{#if item.note}<small class="refusal">{item.note}</small>{/if}</li>
{/snippet}
<div class="chat-tab" role="tabpanel" id="chat-panel-{chatId}" aria-labelledby="chat-tab-{chatId}" hidden={!visible}>
  <div class="chat-summary"><strong>{label(agent)}</strong>{#if choice.model}<span class="summary-model" title={choice.model}>{choice.model}</span>{/if}
    {#if fullAccess}<span class="summary-access" title="{label(agent)} runs every tool in this chat without asking, also outside the project. Change it in Chat settings.">Full access</span>{/if}
    <span class="connection-state" class:working={chat.running} class:connected={!!chat.session && !chat.running}>{discovering?'Looking for installed CLIs…':!agents.length?'No CLI detected':loading?'Restoring conversation…':chat.running?'Working…':chat.session?'Connected':'Ready'}</span></div>
  <div class="chat-focus" title={['Current Studio context',contextFocus.label,contextFocus.detail].filter(Boolean).join(' · ')}>
    <strong>{section}</strong><span>{contextFocus.label}</span>
  </div>
  {#if !fullAccess && access(agent)}<p class="hint notice">{access(agent)}</p>{/if}
  <dialog class="chat-settings" aria-label="Chat settings" bind:this={settingsDialog} onclose={()=>{otherOpen=false;modelError='';}}>
    <div class="settings-head"><h3>Chat settings</h3><button class="ghost" aria-label="Close chat settings" onclick={()=>settingsDialog?.close()}>×</button></div>
      <div class="connection"><label title={agentFixed && chat.turns.length ? 'This conversation stays with its agent: open a new tab (+) for another' : undefined}>Agent <Dropdown aria-label="Chat agent" value={agent} onchange={value=>void pickAgent(value)} placeholder="Select agent" disabled={agentFixed||!agents.length} options={agents.map(value=>({value,label:label(value)}))}/></label>
        {#if agent}<label>Model <Dropdown searchable onopen={() => void loadModels(agent,true)} class="model-pick" aria-label="Chat model" value={choice.model ?? ''} unset={!choice.model} onchange={pickModel} disabled={chat.running||sending||!agents.length||agent==='antigravity'} options={modelOptions(agent,offered,choice)}/></label>{/if}
        {#if agent==='codex'}<label>Effort <Dropdown aria-label="Reasoning effort" value={choice.effort ?? ''} unset={!choice.effort} onchange={value=>setChoice({...choice,effort:value||undefined})} disabled={chat.running||sending||!agents.length} options={effortOptions(offered,choice)}/></label>{/if}
        {#if agent}
          <label>Tool access
            <Dropdown aria-label="Tool access" value={fullAccess?'full':'standard'} disabled={busy || loading}
              options={[{value:'standard',label:'Standard'},{value:'full',label:'Full'}]} onchange={v=>setFullAccess(v==='full')}/>
          </label>
          {#if fullAccess || standardAccess[agent]}
            <p class="access-detail">{fullAccess?'Tools can run automatically, including shell commands and access to files outside the project.':standardAccess[agent]}</p>
          {/if}
        {/if}
        {#if agent==='opencode'}
          <label title="Maximum model steps per turn. Leave blank to use the OpenCode profile setting.">Max steps
            <input class="step-limit" type="number" min="1" max="4294967295" step="1" placeholder="Default" value={choice.maxSteps ?? ''} disabled={chat.running||sending||!agents.length}
              onchange={e=>{
                const input=e.currentTarget;
                if(input.reportValidity())setChoice({...choice,maxSteps:input.value===''?undefined:input.valueAsNumber});
                else input.value=choice.maxSteps?.toString()??'';
              }}/>
          </label>
        {/if}
      </div>
      {#if otherOpen}<form class="other-model" onsubmit={e=>{e.preventDefault();useOther();}}><input aria-label="Model name" placeholder="Model name, as the CLI takes it" bind:value={otherText} disabled={chat.running||sending} onkeydown={e=>{if(e.key==='Escape'){e.preventDefault();otherOpen=false;}e.stopPropagation();}}/><button type="submit" disabled={!otherText.trim()||chat.running||sending}>Use</button><button type="button" class="ghost" onclick={()=>otherOpen=false}>Cancel</button></form>{/if}
      {#if otherOpen && modelError}<p class="error" role="alert">{modelError}</p>{/if}
      {#if catalogHint(agent,offered)}<p class="hint notice">{catalogHint(agent,offered)}</p>{/if}
      {#if !fullAccess && access(agent)}<p class="hint notice">{access(agent)}</p>{/if}
  </dialog>
  <div class="transcript" role="log" aria-label="Conversation" aria-live="polite" bind:this={transcript} onscroll={e=>{const t=e.currentTarget;follow=t.scrollHeight-t.scrollTop-t.clientHeight<70;}}>
    {#if !chat.turns.length}
      <div class="welcome"><div class="mark">✦</div><h3>{WELCOME[section].title}</h3><p>{WELCOME[section].text}</p>
        {#each WELCOME[section].suggestions as [name, message] (name)}<button class="suggestion" onclick={()=>draft=message}>{name}</button>{/each}
      </div>
    {/if}
    {#each chat.turns as turn (turn.id)}
      {@const layout=turnLayout(turn)}
      {@const time=turnTime(turn,now)}
      <article class="user" aria-label="Your message"><span class="who">You</span><div class="bubble">{turn.prompt}{#if turn.screenshot}<small class="hint attached">Screenshot attached</small>{/if}</div></article>
      <article class="assistant" aria-label="{label(agent)} reply">
        <div class="agent-head"><span class="who"><b>{label(agent)}</b>{#if turn.model} · {turn.model}{/if}{#if turn.effort} · {turn.effort} reasoning{/if}</span>{#if time}<span class="time" class:live={turn.status==='running'} role={turn.status==='running'?'timer':undefined} title={turn.startedAt?`Started ${formatTime(new Date(turn.startedAt).getTime())}`:undefined}>{time}</span>{/if}</div>
        {#snippet progress()}
          {#if layout.steps.length}<ol class="steps" aria-label="Progress">
          {#each layout.steps as step, index (step.step + step.kind)}
            {#if step.kind==='message'}<li class="step note"><ChatMarkdown openEvidence={navigate} text={step.text} /></li>
            {:else if step.kind==='asked'}<li class="step asked" aria-label="Your message, read by {label(agent)}"><span class="who">You</span><div class="bubble">{step.text}</div></li>
            {:else}
              {@const fold=toolFold(step.items, turn.status==='running' && index===layout.steps.length-1)}
              <li class="step tools">
                {#if fold.earlier.length}<details open={fold.earlier.some(item=>item.note)}><summary>{fold.summary}{#if fold.failed}<span class="failed"> · {fold.failed} failed</span>{/if}</summary><ul class="calls">{#each fold.earlier as item (item.id)}{@render call(item, turn.status==='running')}{/each}</ul></details>{/if}
                {#if fold.latest}<ul class="calls latest">{@render call(fold.latest, turn.status==='running')}</ul>{/if}
              </li>
            {/if}
          {/each}
        </ol>{/if}
        {/snippet}
        {#if turn.status==='completed' && layout.steps.length}
          {@const notes=layout.steps.filter(s=>s.kind==='message').length}
          <details class="progress" open={layout.steps.some(s=>s.kind==='asked') || turn.activity.some(a=>a.note)}>
            <summary>{progressSummary(turn,notes) || 'Progress'}</summary>
            {@render progress()}
          </details>
        {:else}
          {@render progress()}
        {/if}
        {#if layout.reply}<div class="reply"><ChatMarkdown openEvidence={navigate} text={layout.reply} /></div>
          {#if turn.status!=='running'}
            <div class="reply-actions">
              <button class="ghost" title="Copy reply as Markdown" onclick={e=>copyText(e.currentTarget,layout.reply)}>Copy reply</button>
            </div>
          {/if}
        {/if}
        {#each layout.sent as text, i (i)}<div class="user sent"><span class="who">You · {turn.status==='running' ? `sent, ${label(agent)} reads it at its next step` : 'not read before the turn ended'}</span><div class="bubble">{text}</div></div>{/each}
        {#if turn.status==='running'}<div class="working-bubble" role="status"><span class="working-dots" aria-hidden="true"><i></i><i></i><i></i></span><span>Still working…</span></div>{/if}
        {#if turn.files?.length || turn.editError || turn.error || (turn.status==='stopped' && !time)}<div class="outcome">
        {#if turn.files?.length}
          <details><summary>{turn.files.length} changed {turn.files.length===1?'file':'files'}</summary>{#each turn.files as file}<button class="file-link ghost" onclick={()=>navigate(fileReference(file))}>{file}</button>{/each}</details>
          {#if turn.undone}<small>Changes undone</small>
          {:else if chat.undoable?.includes(turn.id)}
            <div class="edit-actions">
              <button onclick={()=>reviewing=turn.id}>View changes</button>
              <button class="ghost" disabled={chat.running || sending} onclick={async()=>{sending=true;try{chat=await undoTurn(chatId, turn.id, turn.files!);}catch(e){error=String(e);}finally{sending=false;}}}>Undo this turn</button>
            </div>
            {#if reviewing===turn.id && panelOpen && visible}
              <ChatReview {path} {chatId} turnId={turn.id} files={turn.files} close={()=>reviewing=""} />
            {/if}
          {:else if turn.undoNote}<small class="hint">{turn.undoNote}</small>{/if}
        {/if}
        {#if turn.editError}<p role="alert">{turn.editError}</p>{/if}
        {#if turn.error}<p class="error">{turn.error}</p>{/if}
        {#if turn.status==='stopped' && !time}<p class="hint">Stopped</p>{/if}
        </div>{/if}
      </article>
    {/each}
    {#if queue.length}<section class="queue" aria-label="Queued messages">
      <div class="queue-head"><span>{queued==='paused' ? 'Queued · held because the last turn did not complete' : queued==='waiting' && chat.running ? `Queued · sent as the next turn when ${label(agent)} finishes` : 'Queued · sending…'}</span>{#if queued==='paused'}<button class="ghost" onclick={sendQueued} disabled={busy || !!editing}>Send now</button>{/if}</div>
      {#each queue as item (item.id)}
        <article class="user queued" aria-label="Queued message"><span class="who">You · queued</span>
          {#if editing===item.id}<div class="bubble editor"><textarea aria-label="Edit queued message" rows="3" bind:value={editText} {@attach el=>{el.focus();el.setSelectionRange(el.value.length,el.value.length);}} onkeydown={e=>{if(e.key==='Enter'&&!e.shiftKey&&!e.isComposing){e.preventDefault();saveEdit(item.id);}if(e.key==='Escape')editing='';e.stopPropagation();}}></textarea><div class="queued-actions"><button onclick={()=>saveEdit(item.id)}>Save</button><button class="ghost" onclick={()=>editing=''}>Cancel</button></div></div>
          {:else}<div class="bubble">{item.text}{#if item.screenshot}<small class="hint attached">Screenshot attached</small>{/if}</div>
            <div class="queued-actions"><button class="ghost" onclick={()=>{editing=item.id;editText=item.text;}}>Edit</button><button class="ghost" onclick={()=>queue=removeQueued(queue, item.id)}>Remove</button></div>{/if}
        </article>
      {/each}
      {#if chat.running}<p class="hint queue-note">Stop returns queued messages to the message box instead of sending them.</p>{/if}
    </section>{/if}
  </div>
  {#each chat.pending ?? [] as req (req.id)}
    <div class="approval" role="alertdialog" aria-label="Permission request: {req.tool}" aria-describedby="perm-{req.id}">
      <div id="perm-{req.id}"><strong>{label(agent)} wants to use {req.tool}</strong><pre>{req.summary}</pre><small class="hint">in {req.folder}</small>{#if req.reason}<small class="hint">{req.reason}</small>{/if}</div>
      <div class="approval-actions"><button class="primary" disabled={!!deciding} onclick={()=>decide(req.id,'once')}>Allow once</button>{#if req.rule}<button disabled={!!deciding} title={req.rule} onclick={()=>decide(req.id,'always')}>Always allow for this project</button>{/if}<button class="ghost" disabled={!!deciding} onclick={()=>decide(req.id,'deny')}>Deny</button></div>
      {#if req.rule}<small class="hint">Always allow saves the rule <code>{req.rule}</code> for this project</small>{:else}<small class="hint">No rule can cover this exact command, so it can only be allowed once.</small>{/if}
    </div>
  {/each}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#if chat.storageError}<p class="error" role="alert">Chat history could not be saved: {chat.storageError}</p>{/if}
  {#if preview}<p class="hint notice">Open the desktop app to connect your installed CLI.</p>{:else if !discovering&&!agents.length}<p class="hint notice">Install and sign in to a supported CLI ({catalog.map(a=>a.label).join(', ')}), then restart Studio.</p>{/if}
  <form class="composer" onsubmit={e=>{e.preventDefault();void submit();}}>
    <button type="button" class="resize" aria-label="Resize message box" title="Drag or use ↑ and ↓ to resize. Double-click to reset."
      onpointerdown={resizeComposer} onkeydown={resizeKey} ondblclick={()=>composerHeight=undefined} onclick={e=>{if(e.detail===0)composerHeight=undefined;}}></button>
    {#if previewUrl}<div class="attachment"><img src={previewUrl} alt="Pasted screenshot"/><button type="button" disabled={sending} onclick={()=>screenshot=null}>Remove screenshot</button></div>{/if}
    <textarea bind:this={composer} style:height={composerHeight === undefined ? undefined : composerHeight+"px"} onpaste={paste} aria-label="Message" placeholder="Message about {WELCOME[section].about} or paste a screenshot…" rows="3" bind:value={draft} disabled={(preview&&!CHAT_DEMO)||!agents.length} onkeydown={e=>{if(e.key==='Enter'&&!e.shiftKey&&!e.isComposing){e.preventDefault();void submit();}e.stopPropagation();}}></textarea>
    <div class="composer-actions"><span class="hint">{mode==='turn' ? `Enter adds it to this turn: ${label(agent)} reads it at its next step` : mode==='queue' ? `Enter queues it: it is sent when ${label(agent)} finishes` : 'Enter to send · Shift+Enter for a new line'}</span><span class="grow"></span>{#if chat.running}<button type="button" onclick={stop} title={queue.length || unreadFollowUps(chat.turns.at(-1)).length ? 'Stop this turn; messages the agent has not read return to the message box' : 'Stop this turn'}>Stop</button>{/if}<button class="primary" type="submit" disabled={loading||(!draft.trim()&&!screenshot)||(preview&&!CHAT_DEMO)||!agents.length}>{sending && !chat.running && !draft.trim() ? 'Connecting…' : mode==='queue' ? 'Queue' : 'Send'}</button></div>
  </form>
</div>
<style>
.chat-focus{display:flex;align-items:center;gap:8px;padding:5px 14px;border-bottom:1px solid var(--line);font-size:11px;color:var(--dim)}
.chat-focus strong{text-transform:capitalize;color:var(--text);font-weight:500}
.chat-focus span{white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.progress{font-size:12px;color:var(--dim);margin-top:5px}
.progress summary{cursor:pointer;width:fit-content}
.progress summary:hover,.reply-actions button:hover{color:var(--text)}
.reply-actions,.edit-actions{display:flex;gap:6px;flex-wrap:wrap;margin-top:8px}
.reply-actions button{font-size:11px;color:var(--dim);padding:2px 4px}
.edit-actions{margin-top:0}.edit-actions button{font-size:12px}
.file-link{display:block;color:var(--accent);font:11px var(--mono);padding:3px 0;text-align:left;overflow-wrap:anywhere}

.tool{flex-wrap:wrap}.refusal{flex-basis:100%;padding-left:calc(1em + 6px);white-space:normal;overflow-wrap:anywhere;color:var(--dim)}.approval{flex:none;max-height:45%;overflow:auto;margin:0 12px 10px;padding:10px 12px;border:1px solid var(--accent);border-radius:9px;background:var(--raised);display:flex;flex-direction:column;gap:8px}.approval pre{margin:6px 0;max-height:120px;overflow:auto;white-space:pre-wrap;overflow-wrap:anywhere;font-family:monospace;font-size:12px;padding:8px;background:var(--bg);border:1px solid var(--line);border-radius:6px}.approval small{display:block}.approval code{font-family:monospace;overflow-wrap:anywhere}.approval-actions{display:flex;gap:6px;flex-wrap:wrap}.approval-actions button{font-size:12px}.attachment{display:flex;align-items:center;gap:8px;margin-bottom:8px}.attachment img{max-width:45%;max-height:90px;object-fit:contain}
.chat-tab{flex:1;display:flex;flex-direction:column;min-height:0}.chat-tab[hidden]{display:none}.grow{flex:1}
.chat-summary,.settings-head{display:flex;align-items:center;gap:8px}
.chat-summary{padding:7px 14px;border-bottom:1px solid var(--line);font-size:11px;background:color-mix(in srgb,var(--chat-accent) 6%,var(--panel))}
.chat-summary strong{color:var(--chat-accent)}
.connection-state{display:flex;align-items:center;gap:5px}
.connection-state:is(.connected,.working)::before{content:"";width:6px;height:6px;border-radius:50%;background:var(--ok)}
.connection-state.working::before{background:var(--chat-accent)}
@container(max-width:350px){.summary-model{display:none}.chat-summary{gap:5px;padding:6px 8px}.connection-state{flex-shrink:1}}
.summary-model{color:var(--dim);overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.summary-access{flex:none;padding:0 6px;border:1px solid var(--bad);border-radius:8px;color:var(--bad);font-weight:600;white-space:nowrap}
.connection-state{flex:none}
.chat-settings{box-sizing:border-box;width:min(440px,92vw);max-height:85vh;overflow:auto;padding:16px;background:var(--panel);color:var(--text);border:1px solid var(--line);border-radius:10px;box-shadow:0 12px 32px #0005}
.chat-settings::backdrop{background:#0006}
.settings-head{justify-content:space-between;margin-bottom:16px}
.settings-head h3{margin:0}
.connection{display:grid;gap:12px}
.connection label{display:grid;grid-template-columns:78px minmax(0,1fr);align-items:center;gap:10px;font-size:12px;color:var(--dim)}
.connection :global(.dropdown){width:100%;font-size:12px}
.access-detail{margin:0;color:var(--dim);font-size:12px;line-height:1.45}
.other-model{display:flex;gap:6px;padding:8px 12px 0;border:0}.other-model input{flex:1;min-width:0;font:inherit;font-size:12px;padding:4px 7px}.other-model button{font-size:11px}.step-limit{width:7em;font:inherit}.connection-state{font-size:10px;color:var(--dim);margin-left:auto}.transcript{flex:1;min-height:0;overflow:auto;padding:16px;scrollbar-gutter:stable}.welcome{padding:24px 4px;color:var(--dim)}.mark{color:var(--accent);font-size:24px}h3{font-size:15px;color:var(--text);font-weight:600}.welcome p{line-height:1.6}.suggestion{display:block;text-align:left;width:100%;margin:8px 0;background:var(--bg);font-size:12px}.who{font-size:11px;font-weight:600;color:var(--dim);display:block;margin-bottom:5px}article{overflow-wrap:anywhere;line-height:1.6}.user{display:flex;flex-direction:column;align-items:flex-end;margin:0 0 14px 28px}.user .who{margin-right:4px;color:var(--accent)}.bubble{white-space:pre-wrap;padding:9px 13px;border:1px solid color-mix(in srgb,var(--accent) 30%,var(--line));border-radius:12px 12px 3px 12px;background:color-mix(in srgb,var(--accent) 18%,var(--panel));color:var(--text);max-width:100%;box-sizing:border-box}.attached{display:block;margin-top:4px}.assistant{margin:0 0 26px;padding:4px 0 0}.agent-head{display:flex;align-items:baseline;gap:8px;flex-wrap:wrap;margin-bottom:6px}.agent-head .who{margin:0;font-weight:500;flex:1 1 auto;min-width:0}.agent-head .who b{color:var(--chat-accent);font-weight:600}.time{font-size:11px;color:var(--dim);font-variant-numeric:tabular-nums;white-space:nowrap;margin-left:auto}.time.live{color:var(--accent)}
.steps{list-style:none;margin:4px 0 0;padding:0 0 0 14px;border-left:1px solid var(--line);font-size:12px;color:color-mix(in srgb,var(--text) 72%,var(--dim))}.step{position:relative;padding:2px 0 6px}.step::before{content:"";position:absolute;left:-18px;top:.62em;width:7px;height:7px;border-radius:50%;background:var(--raised);border:1px solid var(--dim);box-sizing:border-box}.step.tools::before{border-radius:2px;background:var(--dim);border-color:var(--dim);transform:scale(.8)}.note :global(p){margin:0 0 .5em}.note :global(p:last-child){margin-bottom:0}.note :global(code){font-family:monospace;font-size:.9em;background:var(--bg);padding:.1em .25em;border-radius:3px}.tools summary{cursor:pointer;color:var(--dim);font-size:11px}.tools .failed{color:var(--bad)}.calls{list-style:none;margin:2px 0 0;padding:0}.latest{margin:0}details+.latest{margin-top:2px}.tool{display:flex;align-items:flex-start;gap:6px;padding:2px 0 2px 2px;font-size:11px;line-height:1.5;color:var(--dim)}.sign{flex:none;width:1em;text-align:center}.tool .label{font-family:var(--mono);overflow-wrap:anywhere;white-space:pre-wrap;display:-webkit-box;-webkit-box-orient:vertical;-webkit-line-clamp:2;line-clamp:2;overflow:hidden}.latest .tool{color:color-mix(in srgb,var(--text) 72%,var(--dim))}.mark-done{color:var(--ok)}.mark-failed{color:var(--bad)}.mark-running{color:var(--accent)}.mark-stopped{color:var(--dim)}
.reply{white-space:normal;margin-top:10px;padding-top:10px;border-top:1px solid var(--line);color:var(--text)}.agent-head+.reply{margin-top:2px;padding-top:0;border-top:0}.outcome{margin-top:10px;padding-top:8px;border-top:1px dashed var(--line);display:flex;flex-direction:column;align-items:flex-start;gap:6px;font-size:12px}.outcome details{width:100%}.outcome summary{cursor:pointer;color:var(--dim)}.outcome .error{padding:0}
.step.asked{display:flex;flex-direction:column;align-items:flex-end;padding:4px 0 10px}.step.asked::before{border-color:var(--accent);background:color-mix(in srgb,var(--accent) 30%,var(--raised))}.step.asked .who{margin:0 2px 3px}.step.asked .bubble,.user.sent .bubble{font-size:12px;padding:6px 10px}.user.sent{margin:10px 0 0 28px}.user.sent .bubble{border-style:dashed;opacity:.85}
.queue{margin:-12px 0 20px}.queue-head{display:flex;align-items:center;gap:8px;justify-content:flex-end;font-size:11px;color:var(--dim);margin-bottom:6px}.queue-head button{font-size:11px;padding:1px 7px}.user.queued{margin-bottom:8px}.user.queued .bubble{border-style:dashed;background:color-mix(in srgb,var(--accent) 5%,var(--panel))}.queued-actions{display:flex;gap:4px;margin-top:3px}.queued-actions button{font-size:11px;padding:1px 7px}.bubble.editor{width:100%}.bubble.editor textarea{min-height:54px;font-size:12px;padding:6px 8px;background:var(--panel)}.bubble.editor .queued-actions{justify-content:flex-end;margin-top:6px}.queue-note{text-align:right;margin:2px 0 0}.reply :global(p){margin:0 0 .8em}.reply :global(p:last-child){margin-bottom:0}.reply :global(h1),.reply :global(h2),.reply :global(h3){font-size:1.1em;margin:1em 0 .5em;color:var(--text)}.reply :global(ul),.reply :global(ol){padding-left:1.5em;margin:.6em 0}.reply :global(pre){overflow:auto;white-space:pre;padding:12px;background:var(--bg);border:1px solid var(--line);border-radius:6px}.reply :global(code){font-family:monospace;font-size:.9em;background:var(--bg);padding:.1em .25em;border-radius:3px}.reply :global(pre code){padding:0}.reply :global(blockquote){margin:.8em 0;padding-left:12px;border-left:3px solid var(--line);color:var(--dim)}.reply :global(table){display:block;overflow:auto;border-collapse:collapse;margin:.8em 0}.reply :global(th),.reply :global(td){border:1px solid var(--line);padding:5px 8px;text-align:left}.reply :global(a){color:var(--accent)}.reply :global(hr){border:0;border-top:1px solid var(--line);margin:1em 0}.hint{font-size:11px;color:var(--dim)}.error{color:var(--bad);font-size:12px;padding:0 12px;white-space:pre-wrap;overflow-wrap:anywhere}.notice{padding:0 12px}
.composer{
  position:relative;margin:8px 12px 12px;padding:13px 12px 10px;flex:none;
  background:var(--panel);border:1px solid var(--chat-edge);border-radius:13px;
  box-shadow:0 3px 14px #0001;
}
.composer:focus-within{border-color:var(--chat-accent);box-shadow:0 0 0 3px color-mix(in srgb,var(--chat-accent) 13%,transparent)}
.resize{
  position:absolute;top:-3px;left:50%;transform:translateX(-50%);width:64px;height:16px;
  padding:0;border:0;background:transparent;justify-content:center;cursor:ns-resize;touch-action:none;
}
.resize::before{content:"";width:32px;height:3px;border-radius:3px;background:var(--dim);opacity:.5}
.resize:is(:hover,:active,:focus-visible)::before{background:var(--chat-accent);opacity:1}
.composer textarea{resize:none;color:var(--text);background:transparent;border:0;outline:none;padding:2px;min-height:52px}
.composer button.primary{border-radius:8px;font-weight:600;padding:5px 12px}
textarea{display:block;box-sizing:border-box;width:100%;resize:vertical;min-height:70px;max-height:200px;font:inherit;padding:10px;line-height:1.5}.composer-actions{display:flex;gap:8px;align-items:center;margin-top:8px}.composer-actions .hint{font-size:10px}
.working-bubble{display:flex;align-items:center;gap:9px;width:fit-content;margin-top:10px;padding:7px 11px;border:1px solid var(--line);border-radius:12px;background:var(--panel);color:var(--dim);font-size:12px;white-space:normal}.working-dots{display:flex;gap:4px}.working-dots i{width:4px;height:4px;border-radius:50%;background:currentColor;animation:working-pulse 1.2s infinite}.working-dots i:nth-child(2){animation-delay:.2s}.working-dots i:nth-child(3){animation-delay:.4s}@keyframes working-pulse{0%,80%,100%{opacity:.3}40%{opacity:1}}@media(prefers-reduced-motion:reduce){.working-dots i{animation:none}}
</style>
