<script lang="ts">
  import {parseDocument} from 'yaml';
  import { parsed } from './yaml-cache.ts';
  import { writeYaml } from "./yaml-write.ts";
  import Dropdown from './Dropdown.svelte';
  let {text,path,label,onEdit,optional=false}:{text:string;path:(string|number)[];label:string;onEdit:(text:string)=>void;optional?:boolean}=$props();
  const value=$derived(parsed(text).getIn(path));
  const plain=$derived(value&&typeof value==='object'&&'toJSON' in value?(value as any).toJSON():value);
  const mode=$derived(plain==null?'none':typeof plain==='string'?'fixed':plain.random?'random':plain.gaussian?'gaussian':'fixed');
  function change(next:unknown){const doc=parseDocument(text);if(next==null)doc.deleteIn(path);else doc.setIn(path,doc.createNode(next));onEdit(writeYaml(doc));}
</script>
<section class="delay-editor"><h4>{label}</h4>
<label>Mode<Dropdown aria-label={`${label} mode`} value={mode} unset={mode==='none'} onchange={v=>change(v==='none'?null:v==='fixed'?'1s':{[v]:{min:'1s',max:'3s'}})} options={[...(optional?[{value:'none',label:'Disabled'}]:[]),{value:'fixed',label:'Fixed'},{value:'random',label:'Random',hint:'uniform between min and max'},{value:'gaussian',label:'Gaussian',hint:'normal around the middle'}]}/></label>
{#if mode==='fixed'}<label>Duration<input aria-label={`${label} duration`} value={typeof plain==='string'?plain:plain?.fixed??''} placeholder="1s" onchange={e=>change(e.currentTarget.value.trim()||'1s')}/></label>
{:else if mode==='random'||mode==='gaussian'}{#each ['min','max'] as bound}<label>{bound==='min'?'Minimum':'Maximum'}<input aria-label={`${label} ${bound}`} value={plain?.[mode]?.[bound]??''} onchange={e=>change({[mode]:{...plain[mode],[bound]:e.currentTarget.value}})}/></label>{/each}{/if}
<small class="dim">Durations include units, e.g. 2s, 500ms or a variable such as {'${thinkMin}'} that holds one. Validate skips waits.</small></section>
<style>.delay-editor{padding:12px 0;border-bottom:1px solid var(--line)}h4{margin:0 0 8px}label{display:grid;grid-template-columns:minmax(110px,190px) minmax(0,440px);align-items:center;gap:12px;margin:6px 0;font-size:12px}input{min-width:0}small{font-size:11px}</style>
