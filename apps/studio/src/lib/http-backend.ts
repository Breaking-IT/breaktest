import type { EngineEvent, Transport } from "./backend.ts";
/** Browser bridge uses the same command/argument contract as Tauri. */
export async function httpBackend(): Promise<Transport | null> {
  let session:{path:string|null;root:string};
  try { const r=await fetch('/api/session'); if(!r.ok)return null; session=await r.json(); if(!('root' in session))return null; }catch{return null;}
  const revisions=new Map<string,string>();
  const command=async(name:string,args:unknown={})=>{const r=await fetch(`/api/${name}`,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(args)});const result=await r.json();if(!r.ok)throw new Error(result.error??`Command ${name} failed`);return result;};
  const readFile=async(path:string,trackRevision=true)=>{const text=await command('read_file',{path});if(trackRevision)revisions.set(path,text);return text;};
  const handlers=new Map<string,Set<(payload:any)=>void>>();let cursor=0,polling=false;
  function listen(event:string,handler:(payload:any)=>void){if(!handlers.has(event))handlers.set(event,new Set());handlers.get(event)!.add(handler);if(!polling){polling=true;void poll();}}
  let fastUntil=0;
  async function poll(){while(polling){try{const r=await fetch(`/api/events?after=${cursor}`);if(r.ok){const batch=await r.json();cursor=batch.cursor;for(const e of batch.events??[]){if(e.payload?.type==="rawPoints" || e.payload?.type==="runClock") fastUntil=Date.now()+1500;for(const handler of handlers.get(e.event)??[])handler(e.payload); }}}catch{} await new Promise(resolve=>setTimeout(resolve,Date.now()<fastUntil?40:250));}}
  const pick=(label:string,suggested='')=>Promise.resolve(window.prompt(label,suggested));
  // A data file comes from the browser's file picker: the server reads only the project's files.
  const chooseDataFile=()=>new Promise<{name:string;text:string}|null>((resolve)=>{
    const input=document.createElement('input');input.type='file';input.accept='.csv,.tsv,.txt,.json,.xml,.yaml,.yml';
    input.onchange=()=>{const file=input.files?.[0];if(!file){resolve(null);return;}file.text().then((text)=>resolve({name:file.name,text}),()=>resolve(null));};
    input.addEventListener('cancel',()=>resolve(null));input.click();
  });
  const target:Record<string,unknown>={
    initialPath:async()=>session.path,pickPlan:(defaultPath?:string)=>pick('Plan path',defaultPath||session.path||''),pickFolder:(defaultPath?:string,title='Project folder')=>pick(title,defaultPath||session.root),pickSavePlan:(suggested:string)=>pick('Save plan as',suggested),pickSavePack:(suggested:string)=>pick('Export pack as',suggested),exportPack:(plan:string,out:string,includeData:boolean)=>command('export_pack',{plan,out,includeData}),
    createProject:(parent:string,name:string)=>command("create_project",{parent,name}),
    configurationCheck:(plan:string,buffers:Record<string,string>)=>command("configuration_check",{plan,buffers}),
    readFile,
    save:async(path:string,text:string)=>{await command('save_plan',{path,text,expected:revisions.get(path)??null});revisions.set(path,text);},
    enableEditorSupport:(dir:string)=>command("enable_editor_support",{dir}),
    listFiles:(dir:string)=>command('list_files',{dir}),deleteFile:async(path:string)=>{await command('delete_file',{path});revisions.delete(path);},confirm:async(message:string)=>window.confirm(message),
    start:(path:string,test:string|null,validate:boolean,csv:string|null,onError:string|null,thinkTime=false,flow:string|null=null,parallel=false)=>command('start',{proxy:localStorage.getItem('bt-proxy')||null,flow,parallel,path,test,validate,csv,onError,thinkTime,insecure:false}),stop:(force=false)=>command('stop',{force}),
    onEvent:(handler:(event:EngineEvent)=>void)=>listen('bt-event',handler),onLog:(handler:(line:string)=>void)=>listen('bt-log',handler),onExit:(handler:(code:number|null)=>void)=>listen('bt-exit',handler),
    pickCsv:()=>pick('CSV file path'),chooseDataFile,pickHar:()=>pick('HAR file path'),pickJmx:()=>pick('JMX file path'),pickRules:()=>pick('Rules file path'),
    jmxImport:(path:string,manifest?:string)=>command('jmx_import',{path,manifest}),agents:()=>command('agent_list'),translateScript:(request:unknown)=>command('translate_script',{request}),harAnalyze:(path:string)=>command('har_analyze',{path}),harImport:(path:string,out:string,options:unknown)=>command('har_import',{path,out,options}),curlImport:(text:string,out:string,name:string)=>command('curl_import',{text,out,name}),
    recordStart:(port:number,include:string,exclude:string)=>command('record_start',{port,include,exclude}),recordMark:(name:string)=>command('record_mark',{name}),recordStatus:()=>command('record_status'),recordStop:()=>command('record_stop'),recordCancel:()=>command('record_cancel'),
    recordedRead:(plan:string,id:string)=>command('recorded_read',{plan,id}),recordedStatus:(plan:string,buffers:Record<string,string>)=>command('recorded_status',{plan,buffers}),recordedClean:(plan:string,buffers:Record<string,string>)=>command('recorded_clean',{plan,buffers}),
    ruleFiles:(project:string|null)=>command('rules_files',{project}),rulesLoad:(project:string|null)=>command('rules_load',{project}),rulesSave:(scope:string,project:string|null,data:unknown)=>command('rules_save',{scope,project,data}),rulesTest:(rule:unknown,sample:string)=>command('rules_test',{rule,sample}),
    harCorrelations:(path:string,options:unknown)=>command('har_correlations',{path,options}),harImportProject:(path:string,manifest:string,flow:string,options:unknown)=>command('har_import_project',{path,manifest,flow,options}),
  };
  return target as unknown as Transport;
}
