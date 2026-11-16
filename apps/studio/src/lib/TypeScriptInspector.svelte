<script lang="ts">
  import type { Backend, OutlineNode } from "./backend";
  import { editTypeScriptProperty, replaceTypeScriptNode, addTypeScriptResponseRule } from "./typescript-plan";
  import RecordedMessage from "./RecordedMessage.svelte";
  import type { Recorded } from "./recorded";
  import type { ResponseActions } from "./response-actions";
  let { node, text, onEdit, api, planPath }: {node:OutlineNode|null;text:string;onEdit:(text:string)=>void;api:Backend;planPath:string}=$props();
  let recorded=$state<Recorded|null>(null),recordingError=$state('');
  const rec=$derived((node as (OutlineNode&{rec?:string})|null)?.rec);
  $effect(()=>{const id=rec;recorded=null;recordingError='';if(id)api.recordedRead(planPath,id).then(r=>{if(rec===id)recorded=r;},e=>{if(rec===id)recordingError=String(e);});});
  const responseActions:ResponseActions={add:async addition=>{try{if(!node)throw new Error('Select a request.');const result=addTypeScriptResponseRule(text,snapshot,node,addition);onEdit(result.text);return {ok:true,message:result.message};}catch(e){return {ok:false,message:String(e)};}}};
  let snapshot=$state(''), selected=$state(''), code=$state(''), error=$state(''), property=$state('name'), expression=$state('');
  $effect(()=>{const key=node?.path.join('/')??'';if(key!==selected){selected=key;snapshot=text;code=node?text.slice(Number(node.path[1]),Number(node.path[2])):'';error='';}});
  function apply(){try{if(!node)return;onEdit(replaceTypeScriptNode(text,snapshot,node,code));error='';}catch(e){error=String(e);}}
  function setProperty(){try{if(!node)return;onEdit(editTypeScriptProperty(text,snapshot,node,property,expression));error='';}catch(e){error=String(e);}}
</script>
<div class="typescript-inspector">
  {#if node}
    <h2>{node.label}</h2>
    <p>{node.kind === 'code' ? 'Edit this code directly. Its behaviour is not inferred by Studio.' : 'Changes replace only the selected source span, preserving surrounding comments and formatting.'}</p>
    {#if node.kind==='request'}
      <div class="property"><label>Request option <input bind:value={property} placeholder="name" /></label><label>TypeScript expression <input bind:value={expression} placeholder={'"Request name"'} /></label><button onclick={setProperty}>Set option</button></div>
    {/if}
    <label>Source<textarea bind:value={code} spellcheck="false" rows="18"></textarea></label>
    <button onclick={apply}>Apply source edit</button>
    {#if text!==snapshot}<p class="warning">The source changed. Select the item again before applying an edit.</p>{/if}
    {#if error}<p class="warning" role="alert">{error}</p>{/if}
    {#if rec}<h3>Recording {rec}</h3>{#if recorded}<details><summary>Recorded request</summary><RecordedMessage {recorded} side="request" /></details><details><summary>Recorded response</summary><RecordedMessage {recorded} side="response" actions={responseActions} /></details>{:else if recordingError}<p class="warning">{recordingError}</p>{:else}<p>Loading recording…</p>{/if}{/if}
  {:else}<p>Select a TypeScript request, transaction or code node.</p>{/if}
</div>
<style>
  .typescript-inspector{padding:24px;overflow:auto;height:100%;box-sizing:border-box}h2{font-size:18px}p{color:var(--dim);line-height:1.5}label{display:block;font-size:12px;margin:12px 0}textarea,input{display:block;box-sizing:border-box;width:100%;background:var(--panel);color:var(--text);border:1px solid var(--line);border-radius:5px;padding:9px;font-family:var(--mono)}textarea{resize:vertical;line-height:1.5}.warning{color:var(--warn)}button{padding:8px 12px}.property{padding:8px 12px;background:var(--raised);border-radius:6px}
</style>
