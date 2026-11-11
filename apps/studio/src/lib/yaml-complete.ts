import {isMap,isSeq,isScalar,parseDocument} from 'yaml';
import schema from '../../../../schemas/plan.schema.json' with {type:'json'};
import type {CompletionContext, CompletionResult} from '@codemirror/autocomplete';
type Schema=Record<string,any>;
function variants(value:Schema):Schema[] {
  if(value.$ref) return variants(value.$ref.split('/').slice(1).reduce((v:any,k:string)=>v?.[k],schema) ?? {});
  return [value,...(value.anyOf ?? value.oneOf ?? []).flatMap(variants)];
}
function schemasAt(path:string[]):Schema[] {
  let values:Schema[]=[schema];
  for(const key of path) values=values.flatMap(variants).flatMap(s=>s.properties?.[key] ? [s.properties[key]] : /^\d+$/.test(key)&&s.items ? [s.items] : s.additionalProperties && typeof s.additionalProperties==='object' ? [s.additionalProperties] : []);
  return values.flatMap(variants);
}
function find(value:unknown,predicate:(v:any)=>boolean,path:string[]=[]):string[]|null {
  if(predicate(value))return path;
  if(isMap(value))for(const p of value.items){if(predicate(p.key))return [...path,String(p.key)]; const found=find(p.value,predicate,[...path,String(p.key)]);if(found)return found;}
  if(isSeq(value))for(let i=0;i<value.items.length;i++){const found=find(value.items[i],predicate,[...path,String(i)]);if(found)return found;}
  return null;
}
export function variableNames(text:string,position:number,contextPath?:string[]):string[] {
  const doc=parseDocument(text);const root=doc.toJS() ?? {};const names=new Set<string>();
  for(const profile of Object.values(root.profiles ?? {}) as any[])for(const name of Object.keys(profile?.variables ?? {}))names.add(name);
  const path=contextPath??find(doc.contents,v=>isScalar(v)&&!!v.range&&position>=v.range[0]&&position<=v.range[1]);
  function steps(items:any[]) {for(const item of items ?? []){
    if(!item||typeof item!=='object')continue;
    for(const name of Object.keys(item.set ?? {}))names.add(name);
    for(const name of Object.keys(item.request?.extract ?? {}))names.add(name);
    for(const name of item.csv?.variables ?? [])names.add(String(name));
    if(item.forEach?.as)names.add(item.forEach.as);
    for(const script of [item.script,...(item.request?.before??[]).map((h:any)=>h.script),...(item.request?.after??[]).map((h:any)=>h.script)]) {
      for(const match of String(script?.inline??'').matchAll(/vars\.(?:set|put)\(\s*["']([^"']+)["']/g))names.add(match[1]);
    }
    for(const value of Object.values(item) as any[]){if(value&&typeof value==='object'){steps(value.steps);steps(value.then);steps(value.else);}}
  }}
  const flows=path?.[0]==='flows'?[root.flows?.[path[1]]]:Object.values(root.flows ?? {});
  for(const flow of flows as any[])steps(flow?.steps);
  return [...names].sort();
}
export function yamlSuggestions(text:string,position:number):CompletionResult|null {
  const before=text.slice(0,position);const line=before.slice(before.lastIndexOf('\n')+1);
  const variable=line.match(/(?<!\$)\$\{([\w.-]*)$/);
  if(variable){let names:string[];try{names=variableNames(text,position);}catch{return null;}
    const to=position+(text.slice(position).match(/^[\w.-]*/)?.[0].length??0);
    return {from:position-variable[1].length,to,options:names.map(label=>({label,type:'variable',detail:'Plan variable',apply:label+(text[to]==='}'?'':'}')})),validFor:/[\w.-]*/};
  }
  if(/^\s*#/.test(line))return null;
  const key=line.match(/^\s*(?:-\s*)?([\w]*)$/);
  const word=line.match(/[\w.-]*$/)?.[0] ?? '';
  const from=position-word.length;
  let doc, path:string[]|null;
  if(key){
    const end=text.indexOf('\n',position);const tail=text.slice(position,end<0?text.length:end);
    const marked=text.slice(0,from)+'__completion__: null'+text.slice(end<0?text.length:end);
    doc=parseDocument(marked);path=find(doc.contents,v=>isScalar(v)&&v.value==='__completion__');
    if(!path)return null;
    const parent=path.slice(0,-1);const mapping=doc.getIn(parent,true);const existing=isMap(mapping)?mapping.items.map(p=>String(p.key)):[];
    const options=new Map<string,any>();
    for(const s of schemasAt(parent))for(const [label,child] of Object.entries(s.properties ?? {}) as [string,Schema][]){if(!existing.includes(label))options.set(label,{label,type:'property',detail:variants(child).find(v=>v.description)?.description,apply:label+(/^\s*:/.test(tail)?'':': ')});}
    return {from,options:[...options.values()],validFor:/\w*/};
  }
  // Empty values have no scalar range. Insert a temporary value at the cursor so
  // schema and reference completion also works immediately after ':' or '['.
  const marked=text.slice(0,position)+'__completion__'+text.slice(position);
  doc=parseDocument(marked);path=find(doc.contents,v=>isScalar(v)&&typeof v.value==='string'&&v.value.includes('__completion__')&&!!v.range&&position>=v.range[0]&&position<=v.range[1]);
  if(!path)return null;
  let root:any;try{root=doc.toJS();}catch{return null;}
  const property=/^\d+$/.test(path.at(-1)??'')?path.at(-2):path.at(-1);
  const reference=property==='useHeaders'?'headerProfiles':property==='flow'?'flows':property==='profile'?'profiles':null;
  const labels=property==='method'?['GET','POST','PUT','PATCH','DELETE','HEAD','OPTIONS']:reference?Object.keys(root?.[reference] ?? {}):schemasAt(path).flatMap(s=>s.enum ?? ([s.type].flat().includes('boolean')?['true','false']:[])).map(String);
  return labels.length?{from,options:[...new Set(labels)].map(label=>({label,type:reference?'variable':'enum'})),validFor:/[\w.-]*/}:null;
}
export function planCompletion(context:CompletionContext):CompletionResult|null {
  return yamlSuggestions(context.state.doc.toString(),context.pos);
}
