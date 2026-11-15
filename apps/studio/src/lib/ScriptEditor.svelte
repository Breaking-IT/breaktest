<script lang="ts">
  import {parseDocument} from 'yaml';
  import { parsed } from './yaml-cache.ts';
  import { writeYaml } from "./yaml-write.ts";
  import type {Backend} from './backend';
  let {text,path,planPath,api,onEdit}:{text:string;path:(string|number)[];planPath:string;api:Backend;onEdit:(text:string)=>void}=$props();
  const spec=$derived(parsed(text).getIn(path));
  const reference=$derived(String((spec as any)?.get?.('file')??''));
  const inline=$derived(String((spec as any)?.get?.('inline')??''));
  let saving=$state(false);
  let code=$state(''),original=$state(''),loaded=$state(false),error=$state(''),status=$state('');
  $effect(()=>{
    const file=reference,source=inline,plan=planPath;
    let cancelled=false;error='';status='';loaded=false;
    if(!file){code=source;original=source;loaded=true;}
    else api.readScript(plan,file).then(value=>{if(!cancelled){code=value;original=value;loaded=true;}}).catch(e=>{if(!cancelled)error=String(e);});
    return ()=>{cancelled=true;};
  });
  // Studio wrote this script file (an agent translation): show the new text unless edited here.
  $effect(()=>{
    const file=reference,plan=planPath;
    const reload=(e:Event)=>{if(file&&(e as CustomEvent<string>).detail===file&&code===original)api.readScript(plan,file).then(value=>{code=value;original=value;}).catch(()=>{});};
    window.addEventListener('bt-script-written',reload);
    return ()=>window.removeEventListener('bt-script-written',reload);
  });
  function setSpec(next:{inline:string}|{file:string}) {const doc=parseDocument(text);doc.setIn(path,doc.createNode(next));onEdit(writeYaml(doc));}
  async function save(){if(saving)return;saving=true;try{if(reference){await api.writeScript(planPath,reference,code,original);original=code;status='Script file saved';}else setSpec({inline:code});error='';}catch(e){error=String(e);}finally{saving=false;}}
  /** Script files always live in `scripts/` next to the plan, whichever folder the dialog ended in. */
  const scriptsPath=(picked:string)=>`scripts/${picked.split(/[\\/]/).pop()}`;
  async function asFile(){try{const picked=await api.pickSaveScript(planPath);if(picked){const ref=await api.writeScript(planPath,scriptsPath(picked),code,null);setSpec({file:ref});}error='';}catch(e){error=String(e);}}
</script>
<section class="script-editor">
  <div class="storage"><strong>{reference?'Referenced JavaScript':'Inline JavaScript'}</strong><span class="dim">{reference||'Stored inside this YAML plan'}</span></div>
  {#if reference}<label>File reference<input aria-label="JavaScript file reference" value={reference} onchange={e=>setSpec({file:e.currentTarget.value})}/></label>{/if}
  <textarea class="mono" aria-label="JavaScript source" spellcheck="false" rows="12" bind:value={code} disabled={!loaded||saving} onchange={save}></textarea>
  <div class="actions"><button disabled={!loaded||saving} onclick={save}>{reference?'Save script file':'Apply inline script'}</button>{#if reference}<button disabled={!loaded||saving} onclick={()=>setSpec({inline:code})}>Store inline in YAML</button>{:else}<button disabled={!loaded||saving} onclick={asFile}>Save as file reference…</button>{/if}</div>
  {#if error}<p class="bad" role="alert">{error}</p>{/if}{#if status}<p class="dim" role="status">{status}</p>{/if}
  <small class="dim">Edits apply when you leave the code field. Moving inline keeps the original file on disk.</small>
</section>
<style>.script-editor{margin:10px 0}.storage{display:flex;flex-direction:column;gap:4px;margin-bottom:8px}label{display:flex;gap:8px;align-items:center;margin:8px 0}input{flex:1;min-width:0}textarea{width:100%;tab-size:2;font-family:var(--mono);line-height:1.5;padding:10px;resize:vertical}.actions{display:flex;flex-wrap:wrap;gap:8px;margin:8px 0}small,p{font-size:11px}</style>
