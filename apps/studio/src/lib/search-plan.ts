import {isMap,isSeq,isScalar,parseDocument,type Scalar} from 'yaml';
import { writeYaml } from "./yaml-write.ts";
import type {OutlineNode} from './backend';
export type SearchOptions={query:string; regex:boolean; caseSensitive:boolean; wholeWord?:boolean; scope:string[]; areas:string[]; rowField:'both'|'names'|'values'; types:string[]; byType:boolean; hideRecordingIds?:boolean};
/** `file` is the project file the hit is in, relative to the project folder; empty for the plan file. */
export type SearchHit={path:string[]; key:boolean; value:string; line:number; owner:OutlineNode; area:string; type:string; row:string[]|null; element:string[]; scalar:Scalar; file:string};
export const searchAreas=['name','path','headers','parameters','body','variables','scripts','other'];
export const areaLabels:Record<string,string>={name:'Names',path:'URLs / paths',headers:'Headers',parameters:'Parameters',body:'Bodies',variables:'Variables',scripts:'Scripts',other:'Other'};
export const searchTypes=['request','transaction','parallel','repeat','while','if','forEach','think','csv','set','script','include','preprocessor','postprocessor','assertion','profile','headerProfile','plan'];
/** A file of the plan with its current text (unsaved text included); empty name for the plan file. */
export type PlanFile={file:string; text:string};
/** A project's shared header set file: the whole file maps header names to values. */
export const isHeaderFile=(file:string)=>/^shared\/headers\/[^/]+\.ya?ml$/i.test(file);
export const pathKey=(p:string[])=>JSON.stringify(p);
const within=(p:string[],prefix:string[])=>prefix.every((s,i)=>p[i]===s);

/** The search as a global regular expression; throws on an invalid regular expression. */
export function pattern(options:Pick<SearchOptions,'query'|'regex'|'caseSensitive'|'wholeWord'>):RegExp {
  const source=options.regex?options.query:options.query.replace(/[.*+?^${}()|[\]\\]/g,'\\$&');
  const flags=options.caseSensitive?'g':'gi';
  if(!options.wholeWord)return new RegExp(source,flags);
  // A whole word has no letter, digit or underscore right before or after it. Letters of every
  // script need the `u` flag, which rejects escapes a plain expression allows (`\-`, `\:`):
  // such an expression gets word edges by the letters of the Latin, Greek and Cyrillic scripts.
  try { return new RegExp(`(?<![\\p{L}\\p{N}_])(?:${source})(?![\\p{L}\\p{N}_])`,flags+'u'); }
  catch(error){
    new RegExp(source,flags); // invalid either way: the expression's own error
    const word='[A-Za-z0-9_\\u00C0-\\u024F\\u0370-\\u03FF\\u0400-\\u04FF]';
    return new RegExp(`(?<!${word})(?:${source})(?!${word})`,flags);
  }
}

/** Whether `re` (global) matches some text of `value`: an empty match (`x*`, `^`) is no match. */
export function matchesText(re:RegExp,value:string):boolean {
  re.lastIndex=0;
  for(let m=re.exec(value);m;m=re.exec(value)){
    if(m[0]!==''){re.lastIndex=0;return true;}
    re.lastIndex++;
  }
  re.lastIndex=0;return false;
}

/** The elements of the outline by place, per file: the owner of a value is the deepest element
 * whose path starts its path. Built once per outline (the array), not per value. */
type OwnerIndex={own:OutlineNode[]; flat:OutlineNode[]; byPath:Map<string,OutlineNode>};
const ownerIndexes=new WeakMap<OutlineNode[],Map<string,OwnerIndex>>();
function ownerIndex(nodes:OutlineNode[],file:string,filtered:boolean):OwnerIndex {
  let perFile=ownerIndexes.get(nodes);
  if(!perFile){perFile=new Map();ownerIndexes.set(nodes,perFile);}
  const id=(filtered?'f:':'a:')+file;
  let index=perFile.get(id);
  if(!index){
    const own=filtered?nodes.filter(n=>(n.file??'')===file&&n.kind!=='file'):nodes;
    const flat:OutlineNode[]=[];const byPath=new Map<string,OutlineNode>();
    const visit=(items:OutlineNode[])=>{for(const n of items){flat.push(n);const key=pathKey(n.path);if(!byPath.has(key))byPath.set(key,n);visit(n.children);}};
    visit(own);
    index={own,flat,byPath};perFile.set(id,index);
  }
  return index;
}
function ownerOf(index:OwnerIndex,path:string[]):OutlineNode|undefined {
  for(let length=path.length;length>=0;length--){const found=index.byPath.get(pathKey(path.slice(0,length)));if(found)return found;}
}

/** Searches one file of the plan. `file` names it within a project, which tells a shared
 * header set file (its top-level keys are header names) from the others. */
export function searchPlan(text:string,nodes:OutlineNode[],options:SearchOptions,file=''):SearchHit[] {
  return searchIndexed(text,ownerIndex(nodes,file,false),options,file);
}
function searchIndexed(text:string,index:OwnerIndex,options:SearchOptions,file:string):SearchHit[] {
  if(!options.byType&&!options.query)return [];
  const headerFile=isHeaderFile(file);
  const re=pattern(options);const doc=parseDocument(text);if(doc.errors.length)throw new Error('Fix YAML syntax before searching plan fields.');
  const flat=index.flat;
  // Line numbers by offset: the line starts once, then a binary search per hit.
  let starts:number[]|null=null;
  const lineAt=(offset:number)=>{
    if(!starts){starts=[0];for(let i=text.indexOf('\n');i>=0;i=text.indexOf('\n',i+1))starts.push(i+1);}
    let low=0,high=starts.length-1;
    while(low<high){const mid=(low+high+1)>>1;if(starts[mid]<=offset)low=mid;else high=mid-1;}
    return low+1;
  };
  const hits:SearchHit[]=[];
  function visit(value:unknown,path:string[],key=false){
    if(isScalar(value)&&value.value!==null){
      if(!within(path,options.scope))return;
      // A request's recording id, hidden in the YAML editor: not found (nor replaced) unseen.
      if(options.hideRecordingIds&&(path.at(-1)==='rec'||path.at(-1)==='id')&&path.at(-2)==='request'&&/^\d+$/.test(path.at(-3)??''))return;
      const sharedHeaders=headerFile||path[0]==='shared'&&path[1]==='headers';
      const depth=headerFile?0:sharedHeaders?3:2;
      const owner=ownerOf(index,path) ?? {kind:sharedHeaders?'headerProfile':'plan',path:path.slice(0,depth),label:headerFile?file.replace(/^.*\/|\.ya?ml$/gi,''):path.slice(0,depth).join(' / ')||file||'plan',detail:'',line:1,children:[],...(file?{file}:{})};
      const rel=path.slice(owner.path.length);let area='other';
      // In a shared header set every key is a header name, also one called "name" or "url".
      if(sharedHeaders)area='headers';
      else if(rel[0]==='name')area='name';else if(['url','path'].includes(rel[0]))area='path';
      else if(rel[0]==='headers')area='headers';
      else if(rel[0]==='query'||rel[0]==='body'&&rel[1]==='form')area='parameters';
      else if(rel[0]==='body')area='body';
      else if(rel.includes('variables')||owner.kind==='set'||rel[0]==='extract')area='variables';
      else if(owner.kind==='script'||rel.includes('before')||rel.includes('after'))area='scripts';
      let type=owner.kind;let element=/^\d+$/.test(owner.path.at(-2)??'')?owner.path.slice(0,-1):owner.path;
      const hook=['before','after','assert'].includes(rel[0])?0:-1;
      if(hook>=0){type=rel[hook]==='before'?'preprocessor':rel[hook]==='after'?'postprocessor':'assertion';element=path.slice(0,owner.path.length+hook+2);}
      const row=area==='headers'||area==='parameters'?path.slice(0, area==='headers'&&sharedHeaders?depth+1: path.length):null;
      if(options.areas.length&&!options.areas.includes(area))return;
      if(row&&(options.rowField==='names'&&!key||options.rowField==='values'&&key))return;
      if(options.byType&&!options.types.includes(type))return;
      const string=String(value.value);if(!options.byType&&!matchesText(re,string))return;
      const line=lineAt(value.range?.[0]??0);
      hits.push({path,key,value:string,line,owner,area,type,row,element,scalar:value,file});return;
    }
    if(isMap(value))for(const pair of value.items){const name=String(pair.key);const child=[...path,name];
      // Only data row names are replaceable; never rename structural YAML keywords.
      if(headerFile?path.length===0:['headers','query','form'].includes(path.at(-1)??'')||path[0]==='shared'&&path[1]==='headers'&&path.length===3)visit(pair.key,child,true);
      visit(pair.value,child);
    }
    if(isSeq(value))value.items.forEach((v,i)=>visit(v,[...path,String(i)]));
  }
  visit(doc.contents,[]);
  if(options.byType){
    for(const owner of flat)if(options.types.includes(owner.kind)&&within(owner.path,options.scope)&&!options.areas.length&&!hits.some(h=>pathKey(h.element)===pathKey(/^\d+$/.test(owner.path.at(-2)??'')?owner.path.slice(0,-1):owner.path))){
      hits.push({path:owner.path,key:false,value:owner.label,line:owner.line,owner,area:'other',type:owner.kind,row:null,element:/^\d+$/.test(owner.path.at(-2)??'')?owner.path.slice(0,-1):owner.path,scalar:doc.createNode(owner.label) as Scalar,file});
    }
    return [...new Map(hits.map(h=>[pathKey(h.element),h])).values()];
  }
  return hits;
}

/** Searches every file of a plan or project. `scopeFile` limits the search to one file (with
 * `options.scope` a place inside it). A file that cannot be read as YAML is reported, not fatal. */
export function searchFiles(files:PlanFile[],nodes:OutlineNode[],options:SearchOptions,scopeFile:string|null=null):{hits:SearchHit[];errors:string[]} {
  pattern(options); // an invalid regular expression is the caller's error, once
  const hits:SearchHit[]=[];const errors:string[]=[];
  for(const {file,text} of files){
    if(scopeFile!==null&&file!==scopeFile)continue;
    try{hits.push(...searchIndexed(text,ownerIndex(nodes,file,true),scopeFile===null?{...options,scope:[]}:options,file));}
    catch(error){errors.push(`${file||'plan file'}: ${error instanceof Error?error.message:String(error)}`);}
  }
  return {hits,errors};
}

/** Search results by top-level item (a flow, test, profile, shared item or file), then by the
 * element that holds them (a request, a step), in plan order. */
export type HitElement={key:string; owner:OutlineNode; hits:SearchHit[]};
export type HitGroup={key:string; file:string; label:string; kind:string; elements:HitElement[]; count:number};
export function groupHits(hits:SearchHit[],nodes:OutlineNode[]):HitGroup[] {
  const groups=new Map<string,HitGroup>();const elements=new Map<string,HitElement>();
  for(const hit of hits){
    const top=nodes.find(n=>(n.file??'')===hit.file&&n.kind!=='file'&&within(hit.owner.path,n.path)&&(n.path.length>0||hit.file!==''));
    const key=`${hit.file}:${top?top.path.join('/'):hit.owner.path.slice(0,2).join('/')}`;
    let group=groups.get(key);
    if(!group){group={key,file:hit.file,label:top?.label??(hit.owner.path.slice(0,2).join(' / ')||hit.file||'Plan'),kind:top?.kind??hit.owner.kind,elements:[],count:0};groups.set(key,group);}
    const elementKey=`${hit.file}:${hit.owner.path.join('/')}`;
    let element=elements.get(`${key}\0${elementKey}`);
    if(!element){element={key:elementKey,owner:hit.owner,hits:[]};group.elements.push(element);elements.set(`${key}\0${elementKey}`,element);}
    element.hits.push(hit);group.count++;
  }
  return [...groups.values()];
}

export type Part={text:string; kind:'text'|'match'|'insert'};
/** The line of a hit's value that holds its first match, as parts to show: text, the match,
 * and with a `replacement` what goes in its place. `offset` is the line's index in the value. */
export function hitLine(value:string,options:SearchOptions,replacement:string|null=null,width=90):{parts:Part[];offset:number;more:number} {
  const re=pattern(options);
  const lines=value.split('\n');
  let offset=lines.findIndex(line=>matchesText(re,line));
  if(offset<0)offset=0;
  const line=lines[offset];
  const single=new RegExp(re.source,re.flags.replace('g',''));
  const parts:Part[]=[];let at=0,count=0;
  re.lastIndex=0;
  for(let m=re.exec(line);m;m=re.exec(line)){
    if(m[0]===''){re.lastIndex++;continue;}
    parts.push({text:line.slice(at,m.index),kind:'text'},{text:m[0],kind:'match'});
    if(replacement!==null)parts.push({text:options.regex?m[0].replace(single,replacement):replacement,kind:'insert'});
    at=m.index+m[0].length;count++;
  }
  parts.push({text:line.slice(at),kind:'text'});
  // Long lines are cut around the first match.
  const first=parts.findIndex(p=>p.kind==='match');
  if(first>0&&parts[first-1].text.length>width/2)parts[first-1]={text:'…'+parts[first-1].text.slice(-Math.floor(width/2)),kind:'text'};
  const last=parts.at(-1)!;if(last.text.length>width)parts[parts.length-1]={text:last.text.slice(0,width)+'…',kind:'text'};
  if(parts[0].kind==='text')parts[0]={text:parts[0].text.replace(/^\s+/,''),kind:'text'};
  re.lastIndex=0;
  const total=(value.match(re)??[]).filter(m=>m!=='').length;
  return {parts:parts.filter(p=>p.text!==''||p.kind!=='text'),offset,more:Math.max(0,total-count)};
}

/** The file line of the hit's matching line: a block scalar starts on the line after its key. */
export function hitFileLine(hit:SearchHit,offset:number):number {
  const block=hit.scalar.type==='BLOCK_LITERAL'||hit.scalar.type==='BLOCK_FOLDED';
  return hit.line+offset+(block&&offset>=0?1:0);
}

export function replacementPreview(value:string,options:SearchOptions,replacement:string):string {
  const re=pattern(options);
  // Empty matches (`x*` between letters, `^`) are not matches: nothing is inserted there.
  const one=new RegExp(re.source,re.flags.replace('g','')+'y');
  return value.replace(re,(...args)=>{
    const match=args[0] as string;if(match==='')return '';
    if(!options.regex)return replacement;
    // `$1`, `$&` and lookarounds as the expression reads them at this place in the value.
    const at=args[typeof args.at(-1)==='object'?args.length-3:args.length-2] as number;
    one.lastIndex=at;const whole=value.replace(one,replacement);
    return whole.slice(at,whole.length-(value.length-at-match.length));
  });
}
export function replaceHits(text:string,hits:SearchHit[],options:SearchOptions,replacement:string):string {
  if(options.byType)throw new Error('Use text search to replace values.');
  const doc=parseDocument(text);
  // Resolve all scalar identities first so renaming a row does not invalidate its value edit.
  const changes=hits.map(hit=>{
    const map=hit.key?doc.getIn(hit.path.slice(0,-1),true):null;
    // A header name at the top of a shared header set file: the map is the whole document.
    const scalar=hit.key&&isMap(map)?map.items.find(p=>String(p.key)===hit.path.at(-1))?.key:doc.getIn(hit.path,true);
    if(!isScalar(scalar)||String(scalar.value)!==hit.value)throw new Error('The plan changed. Preview the matches again.');
    const next=replacementPreview(hit.value,options,replacement);
    return {scalar,map,next,area:hit.area};
  });
  for(const {scalar,next} of changes){
    if(typeof scalar.value==='number'){if(!Number.isFinite(Number(next))||!next.trim())throw new Error('Replacement is not a number.');scalar.value=Number(next);}
    else if(typeof scalar.value==='boolean'){if(!['true','false'].includes(next))throw new Error('Replacement is not a boolean.');scalar.value=next==='true';}
    else scalar.value=next;
  }
  for(const {map,area} of changes)if(isMap(map)){const keys=map.items.map(p=>area==='headers'?String(p.key).toLowerCase():String(p.key));if(new Set(keys).size!==keys.length)throw new Error('Replacement creates duplicate row names.');}
  const next=writeYaml(doc);const parsed=parseDocument(next);if(parsed.errors.length)throw new Error('Replacement creates invalid YAML.');parsed.toJS();return next;
}
/** Replaces the hits in each file they are in; returns the new text of every changed file.
 * Nothing is returned when one file fails, so a replacement is all or nothing. */
export function replaceInFiles(files:PlanFile[],hits:SearchHit[],options:SearchOptions,replacement:string):Record<string,string> {
  const out:Record<string,string>={};
  for(const {file,text} of files){
    const own=hits.filter(h=>h.file===file);if(!own.length)continue;
    try{const next=replaceHits(text,own,options,replacement);if(next!==text)out[file]=next;}
    catch(error){throw new Error(`${file||'Plan file'}: ${error instanceof Error?error.message:String(error)}`);}
  }
  return out;
}
export function removeHits(text:string,hits:SearchHit[],rows:boolean):string {
  const doc=parseDocument(text);const paths=hits.map(h=>rows?h.row:h.element).filter((p):p is string[]=>!!p&&p.length>0);
  const unique=[...new Map(paths.map(p=>[pathKey(p),p])).values()].filter((p,_,all)=>!all.some(other=>other.length<p.length&&within(p,other)));
  unique.sort((a,b)=>b.length-a.length||Number(b.at(-1))-Number(a.at(-1)));
  for(const path of unique)doc.deleteIn(path);
  return writeYaml(doc);
}
/** Removes the hits' rows or elements in each file they are in. */
export function removeInFiles(files:PlanFile[],hits:SearchHit[],rows:boolean):Record<string,string> {
  const out:Record<string,string>={};
  for(const {file,text} of files){const own=hits.filter(h=>h.file===file);if(own.length)out[file]=removeHits(text,own,rows);}
  return out;
}

/** Remove only empty step controllers; never inspect arbitrary request body data. */
export function cleanupEmptyControllers(text:string):string {
  const doc=parseDocument(text);
  if(doc.errors.length)throw new Error('Fix YAML syntax before cleaning controllers.');
  function clean(sequence:unknown) {
    if(!isSeq(sequence))return;
    for(let index=sequence.items.length-1;index>=0;index--){
      const step=sequence.items[index];if(!isMap(step))continue;
      for(const kind of ['transaction','parallel','background','retry','repeat','while','if','forEach']){
        const controller=step.get(kind,true);if(!isMap(controller))continue;
        const branches=kind==='if'?['then','else']:['steps'];
        for(const branch of branches)clean(controller.get(branch,true));
        if(branches.every(branch=>{const children=controller.get(branch,true);return children==null||isSeq(children)&&children.items.length===0;}))sequence.items.splice(index,1);
        break;
      }
    }
  }
  // A plan file has its flows and shared transactions under keys; a project's flow or shared
  // transaction file is one of them, with its steps at the top.
  const top=doc.contents;
  if(isMap(top)&&top.has('steps'))clean(top.get('steps',true));
  for(const owner of [doc.get('flows',true),doc.getIn(['shared','transactions'],true)])
    if(isMap(owner))for(const pair of owner.items)if(isMap(pair.value))clean(pair.value.get('steps',true));
  return writeYaml(doc);
}
