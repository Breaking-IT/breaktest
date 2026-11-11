<script lang="ts">
  import {parseDocument, isSeq} from 'yaml';
  import SchemaForm from './SchemaForm.svelte';
  import {editFormValue, addFormItem, type FormPath} from './form-schema';
  let {text,path,onEdit}:{text:string;path:FormPath;onEdit:(text:string)=>void}=$props();
  const doc=$derived(parseDocument(text));
  const stages=$derived(doc.getIn([...path,'stages'],true));
  const open=$derived(doc.getIn([...path,'model'])==='open' || (isSeq(stages) && stages.items.some(s=>s && typeof s==='object' && 'get' in s && ((s as any).get('rate')!==undefined || (s as any).get('rampRate')!==undefined))));
  const kinds=$derived(open?['rate','rampRate','hold']:['rampTo','hold']);
  const titles:Record<string,string>={rampTo:'Ramp users',hold:'Hold steady',rate:'Arrival rate',rampRate:'Ramp arrival rate'};
  let error=$state('');
  function act(fn:()=>string){try{onEdit(fn());error='';}catch(e){error=String(e);}}
  function seed(kind:string){return kind==='hold'?{hold:'1m'}:kind==='rampTo'?{rampTo:10,over:'1m'}:kind==='rate'?{rate:'10/s',for:'1m'}:{rampRate:'20/s',over:'1m'};}
  function add(kind:string){act(()=>{
    let next=text;
    if(!isSeq(stages)){const fresh=parseDocument(next);for(const key of ['users','rampUp','duration','rate'])fresh.deleteIn([...path,key]);next=fresh.toString({lineWidth:0});}
    return addFormItem(next,[...path,'stages'],seed(kind));
  });}
</script>
<section class="schedule">
  <h4>Load schedule</h4>
  <p class="hint">Build a ramp and hold schedule. Adding the first stage replaces users, ramp-up, duration and arrival rate above. Choose the workload model before adding stages.</p>
  {#if isSeq(stages)}
    {#each stages.items as stage,i (i)}
      {@const current=stage && typeof stage==='object' && 'get' in stage ? ['rampTo','hold','rate','rampRate'].find(k=>(stage as any).get(k)!==undefined) ?? 'hold' : 'hold'}
      <div class="stage">
        <header><strong>{i+1}. {titles[current]}</strong><button class="ghost" onclick={()=>act(()=>editFormValue(text,[...path,'stages',i],undefined,true))}>Remove stage</button></header>
        <SchemaForm {text} path={[...path,'stages',i]} {onEdit} only={current==='hold'?['hold']:current==='rate'?['rate','for']:[current,'over']}/>
      </div>
    {/each}
    <button class="ghost" onclick={()=>act(()=>editFormValue(text,[...path,'stages'],undefined,true))}>Use a fixed workload instead</button>
  {/if}
  <div class="actions">{#each kinds as kind}<button class="ghost" onclick={()=>add(kind)}>+ {titles[kind]}</button>{/each}</div>
  {#if error}<p class="error" role="alert">{error}</p>{/if}
</section>
<style>
.schedule{margin-top:16px;border-top:1px solid var(--line);padding-top:12px}h4{margin:0;font-size:13px}.hint{font-size:11px;line-height:1.5;color:var(--dim)}.stage{padding:10px;border:1px solid var(--line);border-radius:6px;margin:10px 0}header{display:flex;justify-content:space-between;align-items:center;font-size:12px}.actions{display:flex;flex-wrap:wrap;gap:8px;margin-top:10px}.actions button{color:var(--accent)}.error{color:var(--bad)}
</style>
