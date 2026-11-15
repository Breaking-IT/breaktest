<script lang="ts">
  import {parseDocument, type Document} from 'yaml';
  import { parsed as sharedParse } from './yaml-cache.ts';
  import { writeYaml } from "./yaml-write.ts";
  import SchemaForm from './SchemaForm.svelte';
  import {arrayItemSeed, schemaAt, schemaVariants, formVariants, formDefault, variantIndex, variantLabel, initialValue, fieldLabel, fieldValue, editFormValue, addFormItem, renameFormKey, type FormSchema, type FormPath} from './form-schema';
  let {text, path, onEdit, definition, label = '', required = false, only, exclude = [], depth = 0, document, bare = false, inDetails = false, inherited}: {inherited?:any; text:string; path:FormPath; onEdit:(text:string)=>void; definition?:FormSchema; label?:string; required?:boolean; only?:string[]; exclude?:string[]; depth?:number; document?:Document; bare?:boolean; inDetails?:boolean} = $props();
  const spec = $derived(definition ?? schemaAt(path));
  const parsed = $derived(document ?? sharedParse(text));
  const value = $derived.by(()=>{
    const found=parsed.getIn(path);
    if(found!==undefined || !path.includes('extract'))return found;
    if(path.at(-1)==='which')return parsed.getIn([...path.slice(0,-1),'match']);
    if(path.at(-1)==='from'){const old=parsed.getIn([...path.slice(0,-1),'source']);return old==='responseHeaders'?'headers':old;}
    return found;
  });
  const plain: any = $derived(value && typeof value === 'object' && 'toJSON' in value ? (value as {toJSON:()=>unknown}).toJSON() : value);
  const variants = $derived(formVariants(spec, path, plain));
  const index = $derived(variantIndex(spec, plain, variants));
  const active = $derived(variants[index] ?? {});
  // A value this field takes when it is not set: what a profile gives a flow's override, else the
  // engine's default.
  const inheritedScalar = $derived(inherited !== undefined && inherited !== null && typeof inherited !== 'object');
  const fallback = $derived(inheritedScalar ? inherited : formDefault(path, active));
  const types = $derived([active.type].flat());
  const object = $derived(types.includes('object') || !!active.properties);
  const array = $derived(types.includes('array'));
  const extractor = $derived(!!active.properties?.xpath && !!active.properties?.which);
  const assertion = $derived(!!active.properties?.not && !!active.properties?.status);
  const extractorKinds = ['whole','regex','jsonpath','header','css','xpath','boundary'];
  const extractionKind = $derived(extractorKinds.find(k=>k !== 'whole' && plain?.[k] !== undefined) ?? 'whole');
  const fields = $derived(Object.entries(active.properties ?? {}).filter(([key]) => (!only || only.includes(key)) && !exclude.includes(key) && (!extractor || visibleExtract(key)) && (!assertion || key === 'in' || plain?.[key] !== undefined)) as [string, FormSchema][]);
  const dynamic = $derived(active.additionalProperties && typeof active.additionalProperties === 'object' ? active.additionalProperties : null);
  const keys = $derived(plain && typeof plain === 'object' && !Array.isArray(plain) ? Object.keys(plain).filter(k => !(k in (active.properties ?? {})) && !(path.includes('extract') && ['match','source'].includes(k) && active.properties?.which)) : []);
  const choices = $derived([...new Set((variants.every(v=>v.enum || v.const !== undefined || v.type==='boolean') ? variants : [active]).flatMap(v => v.enum ?? (v.const !== undefined ? [v.const] : null) ?? ([v.type].flat().includes('boolean') ? [true,false] : []))) ]);
  const mixed = $derived(variants.length > 1 && !variants.every(v => !v.properties && !['object','array'].includes(v.type) && (v.enum || v.const !== undefined || v.type === 'boolean')));
  const scalarOf = (s:FormSchema, v:unknown) => (v === undefined || v === null || typeof v !== 'object') && schemaVariants(s).every(x => !x.properties && ![x.type].flat().some(t => ['object','array'].includes(t)));
  let error = $state('');
  let expanded: Record<string,boolean> = $state({});
  let itemsExpanded: Record<number,boolean> = $state({});
  function act(fn:()=>string) { try {onEdit(fn()); error = '';} catch (e) {error = e instanceof Error ? e.message : String(e);} }
  function visibleExtract(key:string):boolean {
    if(extractorKinds.includes(key))return key===extractionKind;
    if(key==='group')return ['regex','css'].includes(extractionKind);
    if(['namespaces','fragment'].includes(key))return extractionKind==='xpath';
    if(key==='source')return false;
    return true;
  }
  function selectExtractor(kind:string){act(()=>{
    const next=parseDocument(text);
    for(const key of extractorKinds.filter(k=>k!=='whole'))next.deleteIn([...path,key]);
    if(kind==='whole')next.setIn([...path,'from'],next.getIn([...path,'from']) ?? 'body');
    else next.setIn([...path,kind],kind==='boundary'?next.createNode({left:'',right:''}):'');
    return writeYaml(next);
  });}
  function addCheck(key:string){if(!key)return;act(()=>editFormValue(text,[...path,key],key==='not'?{status:500}:key==='status'?200:initialValue(active.properties[key])));}
  function change(raw:string) {act(()=>editFormValue(text,path,fieldValue(raw,active)));}
  function addKey() {let key='variable', i=2; while (plain && key in plain) key=`variable${i++}`; act(()=>editFormValue(text,[...path,key],initialValue(dynamic ?? {})));}
</script>

{#snippet control()}
  {#if choices.length}
    <select class:unset={plain === undefined} aria-label={label || 'Value'} value={plain === undefined ? '' : String(plain)} onchange={e=>e.currentTarget.value === '' ? act(()=>editFormValue(text,path,undefined,true)) : change(e.currentTarget.value)}>
      <option value="">{required ? 'Choose…' : fallback === undefined ? 'Default' : `${inheritedScalar ? 'From profile' : 'Default'} (${fallback})`}</option>{#each choices as choice}<option value={String(choice)}>{String(choice)}</option>{/each}
    </select>
  {:else}
    <input aria-label={label || 'Value'} value={plain === undefined || plain === null ? '' : String(plain)} placeholder={fallback === undefined ? '' : String(fallback)} onchange={e=>e.currentTarget.value === '' && !required && plain !== undefined ? act(()=>editFormValue(text,path,undefined,true)) : change(e.currentTarget.value)}/>
  {/if}
{/snippet}
{#if bare}
  {@render control()}{#if error}<p role="alert" class="error">{error}</p>{/if}
{:else if !object && !array && !mixed}
  <div class="row">
    {#if label}<span class="name" class:set={plain !== undefined}>{label}{#if required}<i title="Required">*</i>{/if}</span>{/if}
    <div class="control" class:wide={!label}>
      {@render control()}
      {#if active.description}<p class="hint">{active.description}</p>{/if}
      {#if error}<p role="alert" class="error">{error}</p>{/if}
    </div>
  </div>
{:else}
<div class="schema-field" class:nested={depth > 0}>
  {#if depth > 0 && label && (!inDetails || (plain !== undefined && !required))}
    <div class="heading">{#if !inDetails}<strong>{label}</strong>{#if required}<span class="dim">required</span>{/if}{/if}
      {#if plain !== undefined && !required}<button class="ghost" aria-label={`Reset ${label}`} title="Remove this setting from the plan" onclick={()=>act(()=>editFormValue(text,path,undefined,true))}>Reset</button>{/if}
    </div>
  {/if}
  {#if active.description && depth > 0}<p class="hint">{active.description}</p>{/if}
  {#if mixed}
    <div class="row"><span class="name">Value type</span><div class="control"><select aria-label={`${label} value type`} value={index} onchange={e=>act(()=>editFormValue(text,path,initialValue(variants[Number(e.currentTarget.value)])))}>{#each variants as variant, i}<option value={i}>{variantLabel(variant)}</option>{/each}</select></div></div>
  {/if}
  {#if object}
    {#if extractor}
      <div class="row"><span class="name">Extract using</span><div class="control"><select aria-label="Extract using" value={extractionKind} onchange={e=>selectExtractor(e.currentTarget.value)}>{#each extractorKinds as kind}<option value={kind}>{({whole:'Whole source',regex:'Regular expression',jsonpath:'JSONPath',header:'Header',css:'CSS selector',xpath:'XPath',boundary:'Left / right boundaries'} as Record<string,string>)[kind]}</option>{/each}</select></div></div>
    {/if}
    {#if assertion}
      <div class="row"><span class="name">Add a check</span><div class="control"><select aria-label="Add a check" value="" onchange={e=>addCheck(e.currentTarget.value)}><option value="">Choose a check…</option>{#each Object.keys(active.properties).filter(k=>k!=='in' && plain?.[k]===undefined) as key}<option value={key}>{fieldLabel(key)}</option>{/each}</select></div></div>
    {/if}
    {#each fields as [key, child] (key)}
      {@const childObject = schemaVariants(child).some(v => v.properties || ['object','array'].includes(v.type))}
      {#if childObject}
        <details open={expanded[key] ?? (plain?.[key] !== undefined && !['steps','setup','teardown'].includes(key))} ontoggle={e=>expanded[key]=e.currentTarget.open}>
          <summary>{fieldLabel(key)}{#if plain?.[key] !== undefined}<span class="configured">configured</span>{/if}</summary>
          {#if expanded[key] ?? (plain?.[key] !== undefined && !['steps','setup','teardown'].includes(key))}
          <SchemaForm {text} document={parsed} path={[...path,key]} {onEdit} definition={child} label={fieldLabel(key)} required={(active.required ?? []).includes(key)} depth={depth+1} inDetails/>
          {/if}
        </details>
      {:else}
        <SchemaForm {text} document={parsed} path={[...path,key]} {onEdit} definition={child} label={fieldLabel(key)} required={(active.required ?? []).includes(key)} depth={depth+1} inherited={inherited && typeof inherited === 'object' ? inherited[key] : undefined}/>
      {/if}
    {/each}
    {#each keys as key (key)}
      {#if scalarOf(dynamic ?? {type:typeof plain[key]}, plain[key])}
        <div class="map-row"><input class="mono" aria-label={`${label} entry name`} value={key} onchange={e=>act(()=>renameFormKey(text,path,key,e.currentTarget.value))}/><SchemaForm {text} document={parsed} path={[...path,key]} {onEdit} definition={dynamic ?? {type:typeof plain[key]}} label={key} required depth={depth+1} bare/><button class="ghost remove" aria-label={`Remove ${key}`} title="Remove" onclick={()=>act(()=>editFormValue(text,[...path,key],undefined,true))}>✕</button></div>
      {:else}
        <div class="map-key"><input aria-label={`${label} entry name`} value={key} onchange={e=>act(()=>renameFormKey(text,path,key,e.currentTarget.value))}/><button class="ghost" aria-label={`Remove ${key}`} onclick={()=>act(()=>editFormValue(text,[...path,key],undefined,true))}>Remove</button></div>
        <SchemaForm {text} document={parsed} path={[...path,key]} {onEdit} definition={dynamic ?? {type:typeof plain[key]}} label={key} required depth={depth+1}/>
      {/if}
    {/each}
    {#if dynamic}<button class="ghost add" onclick={addKey}>+ Add {label || 'variable'}</button>{/if}
    {#if !fields.length && !dynamic}<p class="hint">No settings. Add child steps from the outline.</p>{/if}
  {:else if array}
    {#each (Array.isArray(plain) ? plain : []) as item, i (i)}
      {#if scalarOf(active.items ?? {}, item)}
        <div class="map-row list"><SchemaForm {text} document={parsed} path={[...path,i]} {onEdit} definition={active.items ?? {}} label={`${label} ${i+1}`} required depth={depth+1} bare/><button class="ghost remove" aria-label={`Remove item ${i+1}`} title="Remove" onclick={()=>act(()=>editFormValue(text,[...path,i],undefined,true))}>✕</button></div>
      {:else}
      <details open={itemsExpanded[i] ?? false} ontoggle={e=>itemsExpanded[i]=e.currentTarget.open}><summary>{label || 'Item'} {i + 1}{#if item && typeof item === 'object'} — {Object.keys(item).filter(k=>k !== 'steps').join(', ')}{:else if item !== undefined} — {String(item)}{/if}</summary>
        {#if itemsExpanded[i]}
        <SchemaForm {text} document={parsed} path={[...path,i]} {onEdit} definition={active.items ?? {}} label={`${label} ${i+1}`} required depth={depth+1} inDetails/>
        <button class="ghost" onclick={()=>act(()=>editFormValue(text,[...path,i],undefined,true))}>Remove item {i+1}</button>
        {/if}
      </details>
      {/if}
    {/each}
    <button class="ghost add" onclick={()=>{itemsExpanded[Array.isArray(plain) ? plain.length : 0]=true; act(()=>addFormItem(text,path,arrayItemSeed(path, active.items ?? {})));}}>+ Add {label || 'item'}</button>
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
  .control{min-width:0}.control.wide{grid-column:1 / -1}
  .control :global(input),.control :global(select){width:100%;max-width:440px;min-width:0}
  .heading{display:flex;gap:8px;align-items:baseline;margin-bottom:4px;font-size:12px}.heading button{margin-left:auto;font-size:11px;padding:1px 5px}
  .hint{color:var(--dim);font-size:11px;line-height:1.4;margin:3px 0 0;white-space:normal;max-width:560px}
  .schema-field>.hint{margin:0 0 6px}
  .dim,.configured{color:var(--dim);font-size:10px}.configured{margin-left:10px;font-weight:400}
  details{border:1px solid var(--line);border-radius:6px;padding:6px 10px;margin:8px 0}summary{cursor:pointer;font-size:12px;font-weight:600}
  .map-key{display:flex;gap:8px;align-items:center}.map-key input{flex:1;min-width:0}
  .map-row{display:grid;grid-template-columns:minmax(110px,190px) minmax(0,1fr) 28px;gap:6px 12px;align-items:center;margin:5px 0}
  .map-row.list{grid-template-columns:minmax(0,1fr) 28px}
  .map-row :global(input),.map-row :global(select){width:100%;min-width:0}
  .remove{padding:0;justify-content:center;color:var(--dim);height:26px}
  .add{color:var(--accent);font-size:12px;padding-left:0}.error{color:var(--bad);font-size:12px;margin:3px 0 0}
  @container (max-width: 520px){.row{grid-template-columns:minmax(0,1fr)}.name{padding-top:0}}
</style>
