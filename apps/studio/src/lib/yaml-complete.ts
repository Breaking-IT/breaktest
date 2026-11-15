// Completion in the YAML editor, driven by the plan's JSON schemas: keys, step kinds and list
// items with a description and an inserted skeleton, enum values, names of things defined in
// the project, and `${...}` variables and functions.
import {templateFunctions, templatePrefix} from './template-functions.ts';
import {isMap,isSeq,isScalar,parseDocument} from 'yaml';
import {snippet, type Completion, type CompletionContext, type CompletionResult} from '@codemirror/autocomplete';
import {entry, entrySample, isArray, itemSample, keyOptions, plainOf, sample, schemaFor, schemasAt, variants, field, type KeyOption, type Schema} from './yaml-schema.ts';
import {buildIndex, namesOf, refKindFor, type RefKind} from './yaml-refs.ts';
import {indentWidth} from './yaml-indent.ts';

export type CompletionOptions = {
  /** The open file, relative to the project ('' or absent: the plan); picks the schema. */
  file?: string;
  /** Names defined elsewhere in the project (header sets, flows, …; 'file' for paths). */
  names?: (kind: RefKind) => string[];
  /** Variables defined elsewhere in the project (CSV columns, profile files). */
  variables?: () => string[];
};
/** A completion with what it would insert, for the info panel and for tests. */
export type PlanCompletion = Completion & {description?: string; template?: string};

function find(value:unknown,predicate:(v:any)=>boolean,path:string[]=[]):string[]|null {
  if(predicate(value))return path;
  if(isMap(value))for(const p of value.items){if(predicate(p.key))return [...path,String(p.key)]; const found=find(p.value,predicate,[...path,String(p.key)]);if(found)return found;}
  if(isSeq(value))for(let i=0;i<value.items.length;i++){const found=find(value.items[i],predicate,[...path,String(i)]);if(found)return found;}
  return null;
}
export function variableNames(text:string,position:number,contextPath?:string[]):string[] {
  const doc=parseDocument(text);const root=doc.toJS() ?? {};const names=new Set<string>();
  for(const profile of Object.values(root.profiles ?? {}) as any[])for(const name of Object.keys(profile?.variables ?? {}))names.add(name);
  const transactions=root.shared?.transactions ?? {};
  const path=contextPath??find(doc.contents,v=>isScalar(v)&&!!v.range&&position>=v.range[0]&&position<=v.range[1]);
  const visited = new Set<string>();
  function steps(items:any[]) {for(const item of items ?? []){
    if(!item||typeof item!=='object')continue;
    for(const name of Object.keys(item.set ?? {}))names.add(name);
    for(const name of Object.keys(item.request?.extract ?? {}))names.add(name);
    for(const name of item.csv?.variables ?? [])names.add(String(name));
    if(item.forEach?.as)names.add(item.forEach.as);
    if(item.repeat?.index)names.add(item.repeat.index);
    if(item.counter?.variable)names.add(item.counter.variable);
    if(item.random?.variable)names.add(item.random.variable);
    for(const [name,extract] of Object.entries(item.request?.extract ?? {}) as [string,any][])if((extract.which ?? extract.match)==='all'){names.add(name+'_count'); if(extract.compat==='jmeterNames')names.add(name+'_matchNr');}
    if(item.call && transactions[item.call] && !visited.has(item.call)){visited.add(item.call);steps(transactions[item.call].steps);}
    for(const script of [item.script,...(item.request?.before??[]).map((h:any)=>h.script),...(item.request?.after??[]).map((h:any)=>h.script)]) {
      for(const match of String(script?.inline??'').matchAll(/vars\.(?:set|put)\(\s*["']([^"']+)["']/g))names.add(match[1]);
    }
    for(const value of Object.values(item) as any[]){if(Array.isArray(value)){steps(value);}else if(value&&typeof value==='object'){steps(value.steps);steps(value.then);steps(value.else); for(const option of value.options ?? [])steps(option.steps);}}
  }}
  const flows=path?.[0]==='flows'?[root.flows?.[path[1]]]:Object.values(root.flows ?? {});
  for(const flow of flows as any[]){for(const name of Object.keys(flow?.overrides?.variables ?? {}))names.add(name);steps(flow?.setup);steps(flow?.steps);steps(flow?.teardown);}
  if(path?.[0]==='shared'&&path[1]==='transactions')steps(transactions[path[2]]?.steps);
  // A flow or shared transaction file of a project: its steps (and a flow's overrides) are at the top.
  if(!root.flows&&!root.shared){for(const name of Object.keys(root.overrides?.variables ?? {}))names.add(name);steps(root.setup);steps(root.steps);steps(root.teardown);}
  return [...names].sort();
}

/** The info panel of a completion: its description and the text it inserts. */
function infoPanel(description:string,sampleText:string) {
  return () => {
    const box=document.createElement('div');box.className='cm-bt-completion-info';
    if(description){const p=document.createElement('p');p.textContent=description;box.append(p);}
    if(sampleText.trim()){const pre=document.createElement('pre');pre.textContent=sampleText.replace(/^\n/,'');box.append(pre);}
    return box;
  };
}
function option(o:KeyOption,template:string,boost=0):PlanCompletion {
  const text=plainOf(template);
  return {label:o.key,type:o.step?'type':'property',detail:o.type,boost:o.step?boost+1:boost,description:o.description,template,
    info:typeof document==='undefined'?o.description:infoPanel(o.description,text),apply:snippet(template)};
}
const pad=(n:number)=>' '.repeat(Math.max(0,n));
/** `key: value` for a key at column `rel` (relative to the line's indentation). */
function keyTemplate(root:Schema,o:KeyOption,unit:string,rel:number):string {
  const lines=entry(o.key,sample(root,o.schema,unit),unit);
  return lines.map((line,i)=>(i?'\n'+pad(rel):'')+line).join('');
}

export function yamlSuggestions(text:string,position:number,options:CompletionOptions={}):CompletionResult|null {
  const before=text.slice(0,position);const line=before.slice(before.lastIndexOf('\n')+1);
  const variable=templatePrefix(line);
  if(variable){let names:string[];try{names=[...new Set([...variableNames(text,position),...(options.variables?.()??[])])].sort();}catch{return null;}
    const to=position+(text.slice(position).match(/^[\w.-]*/)?.[0].length??0);
    return {from:position-variable[1].length,to,options:[...names.map(label=>({label,type:'variable',detail:'Plan variable',apply:label+(text[to]==='}'?'':'}')})), ...templateFunctions.map(fn=>({label:fn.name,type:'function',detail:fn.signature,info:fn.description,apply:(view:any,_completion:any,from:number,end:number)=>{const insert=fn.name+'()'+(text[end]==='}'?'':'}');view.dispatch({changes:{from,to:end,insert},selection:{anchor:from+fn.name.length+1}});}}))],validFor:/[\w.-]*/};
  }
  if(/^\s*#/.test(line))return null;
  // Other files open as text too (scripts, CSV): only YAML gets the plan's schema.
  if(options.file&&!/\.ya?ml$/i.test(options.file))return null;
  const root=schemaFor(options.file,text);
  const unit=pad(indentWidth(text));
  const key=line.match(/^\s*(?:-\s*)?([\w]*)$/);
  const word=line.match(/[\w.-]*$/)?.[0] ?? '';
  const from=position-word.length;
  const baseIndent=line.match(/^ */)![0].length;
  let doc, path:string[]|null;
  if(key){
    const end=text.indexOf('\n',position);const tail=text.slice(position,end<0?text.length:end);
    const marked=text.slice(0,from)+'__completion__: null'+text.slice(end<0?text.length:end);
    doc=parseDocument(marked);path=find(doc.contents,v=>isScalar(v)&&v.value==='__completion__');
    if(!path)return null;
    const parent=path.slice(0,-1);const mapping=doc.getIn(parent,true);const existing=isMap(mapping)?mapping.items.map(p=>String(p.key)):[];
    const rel=(from-(position-line.length))-baseIndent;
    const hasColon=/^\s*:/.test(tail.slice(text.slice(position).match(/^\w*/)![0].length));
    // The first key of a new list item may insert the whole item (a stage, a test's flow entry).
    const newItem=/-\s*\w*$/.test(line)&&existing.every(k=>k==='__completion__')&&/^\d+$/.test(parent.at(-1)??'');
    const listItems=newItem?schemasAt(root,parent.slice(0,-1)).filter(isArray).map(s=>s.items):[];
    const result:PlanCompletion[]=keyOptions(root,schemasAt(root,parent)).filter(o=>!existing.includes(o.key))
      .map(o=>{
        if(hasColon)return {label:o.key,type:o.step?'type':'property',detail:o.type,info:o.description,description:o.description,apply:o.key};
        const whole=listItems.map(items=>itemSample(items,o.key,unit)).find(Boolean);
        return option(o,whole?whole.map((l,i)=>(i?'\n'+pad(rel):'')+l).join(''):keyTemplate(root,o,unit,rel));
      });
    return {from,options:result,validFor:/^\w*$/};
  }
  // Empty values have no scalar range. Insert a temporary value at the cursor so
  // schema and reference completion also works immediately after ':' or '['.
  const marked=text.slice(0,position)+'__completion__'+text.slice(position);
  doc=parseDocument(marked);path=find(doc.contents,v=>isScalar(v)&&typeof v.value==='string'&&v.value.includes('__completion__')&&!!v.range&&position>=v.range[0]&&position<=v.range[1]);
  if(!path)return null;
  const kind=refKindFor(path.map(p=>/^\d+$/.test(p)?Number(p):p));
  let references:string[]=[];
  if(kind&&kind!=='function'&&kind!=='expression'){
    try{references=kind==='variable'?variableNames(text,position):namesOf(buildIndex({'':text}),kind);}catch{references=[];}
    references=[...new Set([...references,...(options.names?.(kind)??[])])];
  }
  const property=/^\d+$/.test(path.at(-1)??'')?path.at(-2):path.at(-1);
  const at=schemasAt(root,path);
  const labels=property==='method'?['GET','POST','PUT','PATCH','DELETE','HEAD','OPTIONS']:kind?references:at.flatMap(s=>s.enum ?? (s.const !== undefined ? [s.const] : null) ?? ([s.type].flat().includes('boolean')?['true','false']:[])).map(String);
  if(labels.length)return {from,options:[...new Set(labels)].map(label=>({label,type:kind?'variable':'enum'})),validFor:/[\w.\/-]*/};
  return structure(root,at,line,position,word,unit,text);
}

/** After `key: ` with a list or mapping value: the items or keys it may hold, inserted on the
 * lines below with their skeleton. */
function structure(root:Schema,at:Schema[],line:string,position:number,word:string,unit:string,text:string):CompletionResult|null {
  const m=line.match(/^( *)((?:- +)*)([^\s#{}\[\],'"][^#{}\[\]]*?):( *)([\w.-]*)$/);
  if(!m||m[5]!==word)return null;
  const base=m[1].length,keyCol=base+m[2].length,rel=keyCol-base,u=unit.length;
  const typed=word.toLowerCase();
  const keep=(o:KeyOption)=>o.key.toLowerCase().startsWith(typed);
  let result:PlanCompletion[]=[];
  const lists=at.filter(isArray).map(s=>s.items??{});
  const items=lists.flatMap(s=>variants(root,s));
  if(items.length){
    result=keyOptions(root,items).filter(keep).map(o=>{
      const lines=lists.map(l=>itemSample(l,o.key,unit)).find(Boolean)??entry(o.key,sample(root,o.schema,unit),unit);
      return option(o,'\n'+pad(rel+u)+'- '+lines.map((l,i)=>(i?'\n'+pad(rel+u+2):'')+l).join(''));
    });
  }
  const objects=at.filter(s=>s.properties||(s.oneOf??s.anyOf)?.some((v:Schema)=>v.properties||v.$ref));
  if(!result.length&&!items.length&&objects.length){
    result=keyOptions(root,objects).filter(keep).map(o=>option(o,'\n'+pad(rel+u)+keyTemplate(root,o,unit,rel+u)));
  }
  const values=at.filter(s=>!s.properties&&s.additionalProperties&&typeof s.additionalProperties==='object').map(s=>s.additionalProperties);
  const maps=values.flatMap(s=>variants(root,s));
  if(!result.length&&!items.length&&maps.some(s=>s.properties)){
    // A whole new entry first (`tests:` gets a test with a flow and a stage), then its keys one by one.
    const whole=values.map(v=>entrySample(root,v,unit)).find(Boolean);
    const first:PlanCompletion[]=whole&&whole.label.startsWith(typed)
      ?[option({key:whole.label,schema:{},description:whole.description,type:'new entry',step:false},'\n'+pad(rel+u)+entry(field('name'),whole.sample,unit).map((l,i)=>(i?'\n'+pad(rel+u):'')+l).join(''),1)]:[];
    result=[...first,...keyOptions(root,maps).filter(keep).map(o=>option(o,'\n'+pad(rel+u)+field('name')+':\n'+pad(rel+2*u)+keyTemplate(root,o,unit,rel+2*u)))];
  }
  if(!result.length)return null;
  // Replace the spaces after the colon too, so the skeleton starts on the next line.
  const after=text.slice(position).match(/^[\w.-]*/)![0].length;
  return {from:position-word.length-m[4].length,to:position+after,options:result,filter:false};
}

export function planCompletion(options:()=>CompletionOptions={}=()=>({})) {
  return (context:CompletionContext):CompletionResult|null => yamlSuggestions(context.state.doc.toString(),context.pos,options());
}
