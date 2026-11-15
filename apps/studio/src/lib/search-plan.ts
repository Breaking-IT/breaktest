import {isMap,isSeq,isScalar,parseDocument,type Scalar} from 'yaml';
import type {OutlineNode} from './backend';
export type SearchOptions={query:string; regex:boolean; caseSensitive:boolean; scope:string[]; areas:string[]; rowField:'both'|'names'|'values'; types:string[]; byType:boolean};
export type SearchHit={path:string[]; key:boolean; value:string; line:number; owner:OutlineNode; area:string; type:string; row:string[]|null; element:string[]; scalar:Scalar};
export const searchAreas=['name','path','headers','parameters','body','variables','scripts','other'];
export const searchTypes=['request','transaction','parallel','repeat','while','if','forEach','think','csv','set','script','include','preprocessor','postprocessor','assertion','profile','headerProfile','plan'];
export const pathKey=(p:string[])=>JSON.stringify(p);
const within=(p:string[],prefix:string[])=>prefix.every((s,i)=>p[i]===s);
function pattern(options:SearchOptions):RegExp {
  return new RegExp(options.regex?options.query:options.query.replace(/[.*+?^${}()|[\]\\]/g,'\\$&'),options.caseSensitive?'g':'gi');
}
export function searchPlan(text:string,nodes:OutlineNode[],options:SearchOptions):SearchHit[] {
  if(!options.byType&&!options.query)return [];
  const re=pattern(options);const doc=parseDocument(text);if(doc.errors.length)throw new Error('Fix YAML syntax before searching plan fields.');
  const flat:OutlineNode[]=[];const flatten=(items:OutlineNode[])=>{for(const n of items){flat.push(n);flatten(n.children);}};flatten(nodes);
  const hits:SearchHit[]=[];
  function visit(value:unknown,path:string[],key=false){
    if(isScalar(value)&&value.value!==null){
      if(!within(path,options.scope))return;
      const sharedHeaders=path[0]==='shared'&&path[1]==='headers';
      const owner=flat.filter(n=>within(path,n.path)).sort((a,b)=>b.path.length-a.path.length)[0] ?? {kind:sharedHeaders?'headerProfile':'plan',path:path.slice(0,sharedHeaders?3:2),label:path.slice(0,sharedHeaders?3:2).join(' / '),detail:'',line:1,children:[]};
      const rel=path.slice(owner.path.length);let area='other';
      if(rel[0]==='name')area='name';else if(['url','path'].includes(rel[0]))area='path';
      else if(sharedHeaders||rel[0]==='headers')area='headers';
      else if(rel[0]==='query'||rel[0]==='body'&&rel[1]==='form')area='parameters';
      else if(rel[0]==='body')area='body';
      else if(rel.includes('variables')||owner.kind==='set'||rel[0]==='extract')area='variables';
      else if(owner.kind==='script'||rel.includes('before')||rel.includes('after'))area='scripts';
      let type=owner.kind;let element=/^\d+$/.test(owner.path.at(-2)??'')?owner.path.slice(0,-1):owner.path;
      const hook=['before','after','assert'].includes(rel[0])?0:-1;
      if(hook>=0){type=rel[hook]==='before'?'preprocessor':rel[hook]==='after'?'postprocessor':'assertion';element=path.slice(0,owner.path.length+hook+2);}
      const row=area==='headers'||area==='parameters'?path.slice(0, area==='headers'&&sharedHeaders?4: path.length):null;
      if(options.areas.length&&!options.areas.includes(area))return;
      if(row&&(options.rowField==='names'&&!key||options.rowField==='values'&&key))return;
      if(options.byType&&!options.types.includes(type))return;
      const string=String(value.value);re.lastIndex=0;if(!options.byType&&!re.test(string))return;
      const line=text.slice(0,value.range?.[0]??0).split('\n').length;
      hits.push({path,key,value:string,line,owner,area,type,row,element,scalar:value});return;
    }
    if(isMap(value))for(const pair of value.items){const name=String(pair.key);const child=[...path,name];
      // Only data row names are replaceable; never rename structural YAML keywords.
      if(['headers','query','form'].includes(path.at(-1)??'')||path[0]==='shared'&&path[1]==='headers'&&path.length===3)visit(pair.key,child,true);
      visit(pair.value,child);
    }
    if(isSeq(value))value.items.forEach((v,i)=>visit(v,[...path,String(i)]));
  }
  visit(doc.contents,[]);
  if(options.byType){
    for(const owner of flat)if(options.types.includes(owner.kind)&&within(owner.path,options.scope)&&!options.areas.length&&!hits.some(h=>pathKey(h.element)===pathKey(/^\d+$/.test(owner.path.at(-2)??'')?owner.path.slice(0,-1):owner.path))){
      hits.push({path:owner.path,key:false,value:owner.label,line:owner.line,owner,area:'other',type:owner.kind,row:null,element:/^\d+$/.test(owner.path.at(-2)??'')?owner.path.slice(0,-1):owner.path,scalar:doc.createNode(owner.label) as Scalar});
    }
    return [...new Map(hits.map(h=>[pathKey(h.element),h])).values()];
  }
  return hits;
}
export function replacementPreview(value:string,options:SearchOptions,replacement:string):string {
  const re=pattern(options);
  return options.regex?value.replace(re,replacement):value.replace(re,()=>replacement);
}
export function replaceHits(text:string,hits:SearchHit[],options:SearchOptions,replacement:string):string {
  if(options.byType)throw new Error('Use text search to replace values.');
  const doc=parseDocument(text);
  // Resolve all scalar identities first so renaming a row does not invalidate its value edit.
  const changes=hits.map(hit=>{
    const map=hit.key?doc.getIn(hit.path.slice(0,-1),true):null;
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
  const next=doc.toString({lineWidth:0,flowCollectionPadding:false});const parsed=parseDocument(next);if(parsed.errors.length)throw new Error('Replacement creates invalid YAML.');parsed.toJS();return next;
}
export function removeHits(text:string,hits:SearchHit[],rows:boolean):string {
  const doc=parseDocument(text);const paths=hits.map(h=>rows?h.row:h.element).filter((p):p is string[]=>!!p&&p.length>0);
  const unique=[...new Map(paths.map(p=>[pathKey(p),p])).values()].filter((p,_,all)=>!all.some(other=>other.length<p.length&&within(p,other)));
  unique.sort((a,b)=>b.length-a.length||Number(b.at(-1))-Number(a.at(-1)));
  for(const path of unique)doc.deleteIn(path);
  return doc.toString({lineWidth:0,flowCollectionPadding:false});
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
  for(const owner of [doc.get('flows',true),doc.getIn(['shared','transactions'],true)])
    if(isMap(owner))for(const pair of owner.items)if(isMap(pair.value))clean(pair.value.get('steps',true));
  return doc.toString({lineWidth:0,flowCollectionPadding:false});
}
