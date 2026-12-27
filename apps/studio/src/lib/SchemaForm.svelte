<script lang="ts">
  import SettingHelp from './SettingHelp.svelte';
  import { deleteIn, getIn, setIn, type Json } from './form-value';
  import SchemaForm from './SchemaForm.svelte';
  import Dropdown from './Dropdown.svelte';
  import {arrayItemSeed, schemaAt, schemaVariants, formDefault, variantIndex, variantLabel, initialValue, fieldLabel, propertyLabel, fieldValue, editFormValue, addFormItem, renameFormKey, type FormSchema, type FormPath} from './form-schema';
  let {data, path, onEdit, definition, label = '', required = false, only, exclude = [], depth = 0, bare = false, inDetails = false, inherited, tooltips = false}: {tooltips?:boolean; inherited?:any; data:Json; path:FormPath; onEdit:(data:Json)=>void; definition?:FormSchema; label?:string; required?:boolean; only?:string[]; exclude?:string[]; depth?:number; bare?:boolean; inDetails?:boolean} = $props();
  const spec = $derived(definition ?? schemaAt(path));
  // The value at `path`; an extractor's old spellings (`match`, `source`) show as the new ones.
  const plain: any = $derived.by(()=>{
    const found=getIn(data,path);
    if(found!==undefined || !path.includes('extract'))return found;
    if(path.at(-1)==='which')return getIn(data,[...path.slice(0,-1),'match']);
    if(path.at(-1)==='from'){const old=getIn(data,[...path.slice(0,-1),'source']);return old==='responseHeaders'?'headers':old;}
    return found;
  });
  const variants = $derived(schemaVariants(spec));
  const index = $derived(variantIndex(spec, plain, variants));
  const active = $derived(variants[index] ?? {});
  const help = $derived(tooltips && label && active.description ? active.description.replaceAll("`", "") : "");
  // A value this field takes when it is not set: what a profile gives a flow's override, else the
  // engine's default.
  const inheritedScalar = $derived(inherited !== undefined && inherited !== null && typeof inherited !== 'object');
  const fallback = $derived(inheritedScalar ? inherited : formDefault(path, active));
  const defaultLabel = $derived(fallback == null ? '' : `${fallback} (default)`);
  const suffixField = $derived(path.at(-2) === "request" && path.at(-1) === "preflightSuffix");
  const types = $derived([active.type].flat());
  const object = $derived(types.includes('object') || !!active.properties);
  const array = $derived(types.includes('array'));
  const extractor = $derived(!!active.properties?.xpath && !!active.properties?.which);
  const assertion = $derived(!!active.properties?.not && !!active.properties?.status);
  const extractorKinds = ['whole','regex','jsonpath','header','css','xpath','boundary'];
  const extractionKind = $derived(extractorKinds.find(k=>k !== 'whole' && plain?.[k] !== undefined) ?? 'whole');
  const fields = $derived(Object.entries(active.properties ?? {}).filter(([key]) => (!only || only.includes(key)) && !exclude.includes(key) && (!extractor || visibleExtract(key)) && (!assertion || key === 'in' || plain?.[key] !== undefined)) as [string, FormSchema][]);
  const dynamic = $derived(active.additionalProperties && typeof active.additionalProperties === 'object' ? active.additionalProperties : null);
  // Older projects can still contain legacy HTTP settings.
  const httpOptions = $derived(spec.$ref === '#/$defs/HttpSettings' || spec.$ref === '#/$defs/Request' || path.length === 1 && path[0] === 'request');
  const keys = $derived(plain && typeof plain === 'object' && !Array.isArray(plain) ? Object.keys(plain).filter(k => !exclude.includes(k) && !(httpOptions && (k === 'response' || k === 'keepAlive')) && !(k in (active.properties ?? {})) && !(path.includes('extract') && ['match','source'].includes(k) && active.properties?.which)) : []);
  const choices = $derived([...new Set((variants.every(v=>v.enum || v.const !== undefined || v.type==='boolean') ? variants : [active]).flatMap(v => v.enum ?? (v.const !== undefined ? [v.const] : null) ?? ([v.type].flat().includes('boolean') ? [true,false] : []))) ]);
  const mixed = $derived(variants.length > 1 && !variants.every(v => !v.properties && !['object','array'].includes(v.type) && (v.enum || v.const !== undefined || v.type === 'boolean')));
  const scalarOf = (s:FormSchema, v:unknown) => (v === undefined || v === null || typeof v !== 'object') && schemaVariants(s).every(x => !x.properties && ![x.type].flat().some(t => ['object','array'].includes(t)));
  let error = $state('');
  let expanded: Record<string,boolean> = $state({});
  let itemsExpanded: Record<number,boolean> = $state({});
  function act(fn:()=>Json) { try {onEdit(fn()); error = '';} catch (e) {error = e instanceof Error ? e.message : String(e);} }
  function visibleExtract(key:string):boolean {
    if(extractorKinds.includes(key))return key===extractionKind;
    if(key==='group')return ['regex','css'].includes(extractionKind);
    if(['namespaces','fragment'].includes(key))return extractionKind==='xpath';
    if(key==='source')return false;
    return true;
  }
  function selectExtractor(kind:string){act(()=>{
    let next=data;
    for(const key of extractorKinds.filter(k=>k!=='whole'))next=deleteIn(next,[...path,key]);
    if(kind==='whole')return setIn(next,[...path,'from'],getIn(next,[...path,'from']) ?? 'body');
    return setIn(next,[...path,kind],kind==='boundary'?{left:'',right:''}:'');
  });}
  function addCheck(key:string){if(!key)return;act(()=>editFormValue(data,[...path,key],key==='not'?{status:500}:key==='status'?200:initialValue(active.properties[key])));}
  function change(raw:string) {act(()=>editFormValue(data,path,fieldValue(raw,active)));}
  function addKey() {let key='variable', i=2; while (plain && key in plain) key=`variable${i++}`; act(()=>editFormValue(data,[...path,key],initialValue(dynamic ?? {})));}
</script>

{#snippet control()}
  {#if choices.length}
    <Dropdown unset={plain === undefined} aria-label={label || 'Value'} value={plain === undefined ? '' : String(plain)} onchange={v=>v === '' ? act(()=>editFormValue(data,path,undefined,true)) : change(v)}
      options={[{value:'',label:required ? 'Choose…' : defaultLabel || 'Default'}, ...choices.map(choice=>({value:String(choice),label:String(choice)}))]}/>
  {:else}
    <input aria-label={label || 'Value'} value={String(plain ?? (suffixField ? fallback : '') ?? '')} placeholder={suffixField ? 'Combined timing' : defaultLabel} onchange={e=>e.currentTarget.value === '' && !suffixField && !required && plain !== undefined ? act(()=>editFormValue(data,path,undefined,true)) : change(e.currentTarget.value)}/>
  {/if}
{/snippet}
{#if bare}
  {@render control()}{#if error}<p role="alert" class="error">{error}</p>{/if}
{:else if !object && !array && !mixed}
  <div class="row">
    {#if label}<span class="name" class:with-help={!!help} class:set={plain !== undefined}>
      <span>{label}{#if required}<i title="Required">*</i>{/if}</span>
      {#if help}<SettingHelp {label} text={help} />{/if}
    </span>{/if}
    <div class="control" class:wide={!label}>
      {@render control()}
      {#if active.description && !help}<p class="hint">{active.description}</p>{/if}
      {#if error}<p role="alert" class="error">{error}</p>{/if}
    </div>
  </div>
{:else}
<div class="schema-field" class:nested={depth > 0}>
  {#if depth > 0 && label && (!inDetails || (plain !== undefined && !required))}
    <div class="heading">{#if !inDetails}<strong>{label}</strong>{#if required}<span class="dim">required</span>{/if}{/if}
      {#if plain !== undefined && !required}<button class="ghost" aria-label={`Reset ${label}`} title="Remove this setting from the plan" onclick={()=>act(()=>editFormValue(data,path,undefined,true))}>Reset</button>{/if}
    </div>
  {/if}
  {#if active.description && depth > 0}<p class="hint">{active.description}</p>{/if}
  {#if mixed}
    <div class="row"><span class="name">Value type</span><div class="control"><Dropdown aria-label={`${label} value type`} value={String(index)} onchange={v=>act(()=>editFormValue(data,path,initialValue(variants[Number(v)])))} options={variants.map((variant,i)=>({value:String(i),label:variantLabel(variant)}))}/></div></div>
  {/if}
  {#if object}
    {#if extractor}
      <div class="row"><span class="name">Extract using</span><div class="control"><Dropdown aria-label="Extract using" value={extractionKind} onchange={v=>selectExtractor(v)} options={extractorKinds.map(kind=>({value:kind,label:({whole:'Whole source',regex:'Regular expression',jsonpath:'JSONPath',header:'Header',css:'CSS selector',xpath:'XPath',boundary:'Left / right boundaries'} as Record<string,string>)[kind]}))}/></div></div>
    {/if}
    {#if assertion}
      <div class="row"><span class="name">Add a check</span><div class="control"><Dropdown aria-label="Add a check" value="" placeholder="Choose a check…" onchange={v=>addCheck(v)} options={Object.keys(active.properties).filter(k=>k!=='in' && plain?.[k]===undefined).map(key=>({value:key,label:fieldLabel(key)}))}/></div></div>
    {/if}
    {#each fields as [key, child] (key)}
      {@const childObject = schemaVariants(child).some(v => v.properties || ['object','array'].includes(v.type))}
      {#if childObject}
        <details open={expanded[key] ?? (plain?.[key] !== undefined && !['setup','teardown'].includes(key))} ontoggle={e=>expanded[key]=e.currentTarget.open}>
          <summary>{propertyLabel(key, child)}{#if plain?.[key] !== undefined}<span class="configured">configured</span>{/if}</summary>
          {#if expanded[key] ?? (plain?.[key] !== undefined && !['setup','teardown'].includes(key))}
          <SchemaForm {tooltips} {data} path={[...path,key]} {onEdit} definition={child} label={propertyLabel(key, child)} required={(active.required ?? []).includes(key)} depth={depth+1} inDetails/>
          {/if}
        </details>
      {:else}
        <SchemaForm {tooltips} {data} path={[...path,key]} {onEdit} definition={child} label={propertyLabel(key, child)} required={(active.required ?? []).includes(key)} depth={depth+1} inherited={inherited && typeof inherited === 'object' ? inherited[key] : undefined}/>
      {/if}
    {/each}
    {#each keys as key (key)}
      {#if scalarOf(dynamic ?? {type:typeof plain[key]}, plain[key])}
        <div class="map-row"><input class="mono" aria-label={`${label} entry name`} value={key} onchange={e=>act(()=>renameFormKey(data,path,key,e.currentTarget.value))}/><SchemaForm {tooltips} {data} path={[...path,key]} {onEdit} definition={dynamic ?? {type:typeof plain[key]}} label={key} required depth={depth+1} bare/><button class="ghost remove" aria-label={`Remove ${key}`} title="Remove" onclick={()=>act(()=>editFormValue(data,[...path,key],undefined,true))}>✕</button></div>
      {:else}
        <div class="map-key"><input aria-label={`${label} entry name`} value={key} onchange={e=>act(()=>renameFormKey(data,path,key,e.currentTarget.value))}/><button class="ghost" aria-label={`Remove ${key}`} onclick={()=>act(()=>editFormValue(data,[...path,key],undefined,true))}>Remove</button></div>
        <SchemaForm {tooltips} {data} path={[...path,key]} {onEdit} definition={dynamic ?? {type:typeof plain[key]}} label={key} required depth={depth+1}/>
      {/if}
    {/each}
    {#if dynamic}<button class="ghost add" onclick={addKey}>+ Add {label || 'variable'}</button>{/if}
    {#if !fields.length && !dynamic}<p class="hint">No settings.</p>{/if}
  {:else if array}
    {#each (Array.isArray(plain) ? plain : []) as item, i (i)}
      {#if scalarOf(active.items ?? {}, item)}
        <div class="map-row list"><SchemaForm {tooltips} {data} path={[...path,i]} {onEdit} definition={active.items ?? {}} label={`${label} ${i+1}`} required depth={depth+1} bare/><button class="ghost remove" aria-label={`Remove item ${i+1}`} title="Remove" onclick={()=>act(()=>editFormValue(data,[...path,i],undefined,true))}>✕</button></div>
      {:else}
      <details open={itemsExpanded[i] ?? false} ontoggle={e=>itemsExpanded[i]=e.currentTarget.open}><summary>{label || 'Item'} {i + 1}{#if item && typeof item === 'object'} — {Object.keys(item).join(', ')}{:else if item !== undefined} — {String(item)}{/if}</summary>
        {#if itemsExpanded[i]}
        <SchemaForm {tooltips} {data} path={[...path,i]} {onEdit} definition={active.items ?? {}} label={`${label} ${i+1}`} required depth={depth+1} inDetails/>
        <button class="ghost" onclick={()=>act(()=>editFormValue(data,[...path,i],undefined,true))}>Remove item {i+1}</button>
        {/if}
      </details>
      {/if}
    {/each}
    <button class="ghost add" onclick={()=>{itemsExpanded[Array.isArray(plain) ? plain.length : 0]=true; act(()=>addFormItem(data,path,arrayItemSeed(path, active.items ?? {})));}}>+ Add {label || 'item'}</button>
  {:else}
    <div class="row"><span class="name">Value</span><div class="control">{@render control()}</div></div>
  {/if}
  {#if error}<p role="alert" class="error">{error}</p>{/if}
</div>
{/if}
<style>
  .schema-field{min-width:0;margin:6px 0}.nested{padding:2px 0}
  .row{display:grid;grid-template-columns:minmax(110px,190px) minmax(0,1fr);gap:4px 12px;align-items:start;margin:6px 0;min-width:0}
  .name{padding-top:6px;font-size:12px;color:var(--text);overflow-wrap:anywhere}.name.set{color:var(--text)}.name i{color:var(--warn);font-style:normal;margin-left:3px}
  .name.with-help{display:flex;align-items:center;gap:4px;padding-top:0;min-height:29px}
  .control{min-width:0}.control.wide{grid-column:1 / -1}
  .control :global(input),.control :global(.dropdown){width:100%;max-width:440px;min-width:0}
  .heading{display:flex;gap:8px;align-items:baseline;margin-bottom:4px;font-size:12px}.heading button{margin-left:auto;font-size:11px;padding:1px 5px}
  .hint{color:var(--dim);font-size:11px;line-height:1.4;margin:3px 0 0;white-space:normal;max-width:560px}
  .schema-field>.hint{margin:0 0 6px}
  .dim,.configured{color:var(--dim);font-size:10px}.configured{margin-left:10px;font-weight:400}
  details{border:1px solid var(--line);border-radius:6px;padding:6px 10px;margin:8px 0}summary{cursor:pointer;font-size:12px;font-weight:600}
  .map-key{display:flex;gap:8px;align-items:center}.map-key input{flex:1;min-width:0}
  .map-row{display:grid;grid-template-columns:minmax(110px,190px) minmax(0,1fr) 28px;gap:6px 12px;align-items:center;margin:5px 0}
  .map-row.list{grid-template-columns:minmax(0,1fr) 28px}
  .map-row :global(input),.map-row :global(.dropdown){width:100%;min-width:0}
  .remove{padding:0;justify-content:center;color:var(--dim);height:26px}
  .add{color:var(--accent);font-size:12px;padding-left:0}.error{color:var(--bad);font-size:12px;margin:3px 0 0}
  @container (max-width: 520px){.row{grid-template-columns:minmax(0,1fr)}.name{padding-top:0}}
</style>
