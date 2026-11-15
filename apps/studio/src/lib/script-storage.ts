import {isMap,isSeq,parseDocument} from 'yaml';
import { writeYaml } from "./yaml-write.ts";
/** Inline executable script references only; request JSON fields are data. */
export async function inlineScriptFiles(text:string,read:(reference:string)=>Promise<string>):Promise<string> {
  const doc=parseDocument(text);if(doc.errors.length)throw new Error('Fix YAML syntax before inlining scripts.');
  const refs:{node:any;file:string}[]=[];
  const script=(value:unknown)=>{if(isMap(value)&&typeof value.get('file')==='string')refs.push({node:value,file:String(value.get('file'))});};
  function steps(value:unknown){if(!isSeq(value))return;for(const step of value.items){if(!isMap(step))continue;
    script(step.get('script',true));
    const request=step.get('request',true);
    if(isMap(request))for(const phase of ['before','after']){const hooks=request.get(phase,true);if(isSeq(hooks))for(const hook of hooks.items)if(isMap(hook))script(hook.get('script',true));}
    for(const kind of ['transaction','parallel','background','retry','repeat','while','if','forEach']){const group=step.get(kind,true);if(isMap(group))for(const branch of ['steps','then','else'])steps(group.get(branch,true));}
  }}
  const flows=doc.get('flows',true);if(isMap(flows))for(const pair of flows.items)if(isMap(pair.value))steps(pair.value.get('steps',true));
  const cache=new Map<string,Promise<string>>();
  const sources=await Promise.all(refs.map(({file})=>{if(!cache.has(file))cache.set(file,read(file));return cache.get(file)!;}));
  refs.forEach(({node},index)=>{node.delete('file');node.set('inline',sources[index]);});
  return writeYaml(doc);
}
