<script lang="ts">
  import {nodeKey,type OutlineNode} from './backend';
  import {searchPlan,replaceHits,removeHits,replacementPreview,cleanupEmptyControllers,searchAreas,searchTypes,pathKey,type SearchOptions,type SearchHit} from './search-plan';
  let {text,nodes,selected,current=true,onEdit,onFlags,onGo,onClose}: {text:string;nodes:OutlineNode[];current?:boolean;selected:OutlineNode|null;onEdit:(s:string)=>void;onFlags:(paths:string[])=>void;onGo:(hit:SearchHit)=>void;onClose:()=>void}=$props();
  let query=$state(''), replacement=$state(''), regex=$state(false), caseSensitive=$state(false), scope=$state('all'), areas=$state<string[]>([]), rowField=$state<'both'|'names'|'values'>('both'), byType=$state(false), types=$state<string[]>(['request']);
  let snapshot=$state(''), hits=$state<SearchHit[]>([]), chosen=$state<number[]>([]), active=$state(-1), error=$state(''), status=$state('');
  let previous=$state<{before:string;after:string}|null>(null);let previewOptions=$state<SearchOptions|null>(null);
  const criteria=$derived(JSON.stringify({query,regex,caseSensitive,scope,areas,rowField,byType,types}));
  let previewCriteria=$state("");
  const stale=$derived(!current||snapshot!==text||criteria!==previewCriteria);
  function focusDialog(node:HTMLElement) {
    node.querySelector<HTMLInputElement>('input')?.focus();
    const keydown=(event:KeyboardEvent)=>{
      if(event.key==='Escape'){event.preventDefault();event.stopPropagation();onClose();}
      if(event.key==='Tab'){
        const items=[...node.querySelectorAll<HTMLElement>('button:not(:disabled),input:not(:disabled),select:not(:disabled),[tabindex="0"]')].filter(el=>el.getClientRects().length);
        const first=items[0],last=items.at(-1);
        if(event.shiftKey&&document.activeElement===first){event.preventDefault();last?.focus();}
        else if(!event.shiftKey&&document.activeElement===last){event.preventDefault();first?.focus();}
      }
    };
    node.addEventListener('keydown',keydown);
    return {destroy(){node.removeEventListener('keydown',keydown);}};
  }
  function options():SearchOptions {return {query,regex,caseSensitive,scope:scope==='selected'?selected?.path??[]:scope==='flow'&&selected?.path[0]==='flows'?selected.path.slice(0,2):[],areas,rowField,types,byType};}
  function preview(){if(!current)return;try{const opts=options();hits=searchPlan(text,nodes,opts);snapshot=text;previewCriteria=criteria;previewOptions=opts;chosen=hits.map((_,i)=>i);active=-1;error='';status=`${hits.length} matching fields`; }catch(e){error=String(e);hits=[];}}
  function cleanup(){try{
    const next=cleanupEmptyControllers(text);previous={before:text,after:next};onEdit(next);onFlags([]);status='Empty controllers removed from the open plan. Undo is available.';error='';
  }catch(e){error=String(e);}}
  function navigate(delta:number){if(!hits.length||stale)return;active=(active+delta+hits.length)%hits.length;onGo(hits[active]);}
  function flag(){if(stale)return;onFlags([...new Set(hits.filter((_,i)=>chosen.includes(i)).map(h=>nodeKey(h.owner)))]);status='Matches flagged in the explorer';}
  function apply(all:boolean,remove:'rows'|'elements'|null=null){if(stale||!previewOptions)return;try{
    const selectedHits=hits.filter((_,i)=>all||chosen.includes(i));
    const next=remove?removeHits(text,selectedHits,remove==='rows'):replaceHits(text,selectedHits,previewOptions,replacement);
    previous={before:text,after:next};onEdit(next);onFlags([]);status=remove?'Removed selected matches. Undo is available.':'Replacement applied. Undo is available.';error='';
  }catch(e){error=String(e);}}
</script>
<div class="backdrop"><div class="search-panel" use:focusDialog role="dialog" tabindex="-1" aria-modal="true" aria-label="Search, flags and replace">
<header><strong>Search, flags and replace</strong><button class="ghost" onclick={onClose}>Close</button></header>
<div class="controls">
  <label>Find<input aria-label="Search text" bind:value={query} disabled={byType} onkeydown={e=>{if(e.key==='Enter')preview();}}/></label>
  <label>Replace with<input aria-label="Replacement text" bind:value={replacement} disabled={byType}/></label>
  <label>Scope<select bind:value={scope}><option value="all">Whole open plan</option><option value="flow" disabled={selected?.path[0]!=='flows'}>Selected flow</option><option value="selected" disabled={!selected}>Selected element and children</option></select></label>
  <fieldset class="fields"><legend>Fields (none selected means all)</legend>{#each searchAreas as a}<label><input type="checkbox" value={a} bind:group={areas}/>{a}</label>{/each}</fieldset>
  <label>Header / parameter rows<select bind:value={rowField}><option value="both">Names and values</option><option value="names">Names only</option><option value="values">Values only</option></select></label>
</div>
<div class="options"><label><input type="checkbox" bind:checked={caseSensitive}/>Case sensitive</label><label><input type="checkbox" bind:checked={regex}/>Regular expression</label><label><input type="checkbox" bind:checked={byType}/>Flag by element type</label></div>
{#if byType}<div class="types">{#each searchTypes as type}<label><input type="checkbox" value={type} bind:group={types}/>{type}</label>{/each}</div>{/if}
<div class="actions"><button class="primary" disabled={!current} onclick={preview}>Preview matches</button><button disabled={stale||!hits.length} onclick={flag}>Flag selected matches</button><button onclick={()=>onFlags([])}>Clear flags</button><button disabled={stale||!hits.length} onclick={()=>navigate(-1)}>Previous</button><button disabled={stale||!hits.length} onclick={()=>navigate(1)}>Next</button></div>
<p class="dim">{!current?'Checking the edited plan… ':''}{status}{stale&&hits.length?' · Search or plan changed; preview again before applying.':''}</p>
{#if error}<p class="error" role="alert">{error}</p>{/if}
<div class="matches"><table><thead><tr><th><input type="checkbox" aria-label="Select all matches" checked={hits.length>0&&chosen.length===hits.length} onchange={e=>chosen=e.currentTarget.checked?hits.map((_,i)=>i):[]}/></th><th>Element / field</th><th>Current value</th>{#if !byType}<th>After replacement</th>{/if}<th>Line</th></tr></thead><tbody>{#each hits as hit,i}<tr class:active={i===active}><td><input type="checkbox" aria-label={`Select match ${i+1}`} checked={chosen.includes(i)} onchange={e=>chosen=e.currentTarget.checked?[...chosen,i]:chosen.filter(j=>j!==i)}/></td><td><button class="ghost" disabled={stale} onclick={()=>{active=i;onGo(hit);}}>{hit.owner.label}</button><div class="dim">{hit.path.join(' / ')}{hit.key?' (name)':''}</div></td><td class="value">{hit.value}</td>{#if !byType}<td class="value">{previewOptions?replacementPreview(hit.value,previewOptions,replacement):hit.value}</td>{/if}<td>{hit.line}</td></tr>{/each}</tbody></table></div>
<footer><button disabled={stale||byType||!chosen.length} onclick={()=>apply(false)}>Replace selected</button><button disabled={stale||byType||!hits.length} onclick={()=>apply(true)}>Replace all matches</button><button disabled={stale||!chosen.length||!hits.some((h,i)=>chosen.includes(i)&&h.row)} onclick={()=>apply(false,'rows')}>Remove selected rows</button><button disabled={stale||!chosen.length} onclick={()=>apply(false,'elements')}>Remove selected elements</button><button onclick={cleanup}>Clean up empty controllers</button><button disabled={!previous||previous.after!==text} onclick={()=>{if(previous){onEdit(previous.before);previous=null;status='Search edit undone';}}}>Undo search edit</button></footer>
<p class="dim note">Flags are temporary and clear when the plan changes. Includes are searched as references; their separate files are not edited. Regex replacement supports $1 capture groups.</p>
</div></div>
<style>
.backdrop{position:fixed;inset:0;background:#0007;z-index:150;display:grid;place-items:center}.search-panel{width:min(1100px,95vw);max-height:90vh;background:var(--panel);border:1px solid var(--line);border-radius:10px;padding:16px;display:flex;flex-direction:column;gap:10px;box-shadow:0 12px 40px #0007}header{display:flex;justify-content:space-between;align-items:center}.controls{display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:10px}.controls label{display:flex;flex-direction:column;gap:4px}.fields{border:1px solid var(--line);display:flex;flex-wrap:wrap;gap:8px;padding:6px}.fields label{display:flex;flex-direction:row;align-items:center;font-size:12px}.options,.types,.actions,footer{display:flex;gap:8px;flex-wrap:wrap}.options label,.types label{display:flex;align-items:center;gap:5px}.types{font-size:12px}.matches{overflow:auto;min-height:100px;flex:1}table{width:100%;border-collapse:collapse;font-size:12px}th{text-align:left;position:sticky;top:0;background:var(--raised)}td,th{padding:6px;border-bottom:1px solid var(--line)}td:nth-child(2){max-width:360px;overflow-wrap:anywhere}.value{white-space:pre-wrap;overflow-wrap:anywhere;max-width:400px;font-family:var(--mono)}.active{background:var(--select)}p{margin:0;font-size:12px}.error{color:var(--bad)}.note{font-size:11px}footer{border-top:1px solid var(--line);padding-top:10px}
</style>
