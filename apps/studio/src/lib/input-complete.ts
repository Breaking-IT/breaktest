import {templateFunctions, templatePrefix} from './template-functions.ts';
import {isMap,isSeq,isScalar,parseDocument} from 'yaml';
type Options={text:string;path?:string[]};
// The form fields of a step complete `${…}` with the variables its form model (the step as the
// forms show it, typescript-forms.ts) defines, and with the template functions.
function find(value:unknown,predicate:(v:any)=>boolean,path:string[]=[]):string[]|null {
  if(predicate(value))return path;
  if(isMap(value))for(const p of value.items){if(predicate(p.key))return [...path,String(p.key)]; const found=find(p.value,predicate,[...path,String(p.key)]);if(found)return found;}
  if(isSeq(value))for(let i=0;i<value.items.length;i++){const found=find(value.items[i],predicate,[...path,String(i)]);if(found)return found;}
  return null;
}
/** The variables the form model `text` defines, before `position` or for the item at `contextPath`. */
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

type Suggestion={label:string;value:string;cursor:number};
export function variableInputSuggestions(options:Options,value:string,position:number):Suggestion[] {
  const prefix=value.slice(0,position),match=templatePrefix(prefix);
  if(!match)return [];
  const start=position-match[1].length;
  const end=position+(value.slice(position).match(/^[\w.-]*/)?.[0].length??0);
  const suffix=value.slice(end),brace=suffix.startsWith('}')?'':'}';
  const variables = variableNames(options.text,options.text.length,options.path).filter(name=>name.startsWith(match[1])).map(label=>({
    label,value:value.slice(0,start)+label+brace+suffix,cursor:start+label.length+1,
  }));
  const functions = templateFunctions.filter(fn=>fn.name.startsWith(match[1])).map(fn=>({label:fn.signature,value:value.slice(0,start)+fn.name+'()'+brace+suffix,cursor:start+fn.name.length+1}));
  return [...variables,...functions];
}
/** A webview-independent popup shared by Inspector input and textarea fields. */
export function inputCompletions(host:HTMLElement,options:Options) {
  let current=options,active=0,items:Suggestion[]=[];
  let input:HTMLInputElement|HTMLTextAreaElement|null=null;
  const popup=document.createElement('div');
  popup.id=`bt-variables-${crypto.randomUUID()}`;
  popup.className='variable-suggestions';popup.setAttribute('role','listbox');popup.setAttribute('aria-label','Variable and function suggestions');
  popup.hidden=true;document.body.append(popup);
  function close(){popup.hidden=true;items=[];if(input){input.removeAttribute('aria-controls');input.removeAttribute('aria-expanded');input.removeAttribute('aria-activedescendant');}input=null;}
  function choose(index:number){
    if(!input||!items[index])return;
    const field=input,item=items[index];close();field.value=item.value;
    field.dispatchEvent(new Event('input',{bubbles:true}));field.dispatchEvent(new Event('change',{bubbles:true}));
    close();field.focus();if(field instanceof HTMLTextAreaElement||field.type!=='url')field.setSelectionRange(item.cursor,item.cursor);
  }
  function render(){
    if(!input)return;
    popup.replaceChildren();
    items.forEach((item,index)=>{const option=document.createElement('button');option.type='button';option.tabIndex=-1;option.id=`${popup.id}-${index}`;option.setAttribute('role','option');option.setAttribute('aria-selected',String(index===active));option.textContent=item.label;option.onmousedown=e=>e.preventDefault();option.onclick=()=>choose(index);popup.append(option);});
    input.setAttribute('aria-controls',popup.id);input.setAttribute('aria-expanded','true');input.setAttribute('aria-activedescendant',`${popup.id}-${active}`);
    const rect=input.getBoundingClientRect();popup.style.left=`Math.max(8,Math.min(rect.left,window.innerWidth-260))}px`;popup.style.width=`${Math.max(220,Math.min(rect.width,420))}px`;
    if(rect.bottom+180>window.innerHeight){popup.style.bottom=`${window.innerHeight-rect.top+4}px`;popup.style.top='auto';}else{popup.style.top=`${rect.bottom+4}px`;popup.style.bottom='auto';}
    popup.hidden=false;
    popup.children[active]?.scrollIntoView({block:'nearest'});
  }
  function suggest(event:Event){
    const field=event.target;
    if(!(field instanceof HTMLTextAreaElement)&&!(field instanceof HTMLInputElement&&['text','url','search'].includes(field.type)))return;
    let next:Suggestion[];try{next=variableInputSuggestions(current,field.value,field.selectionStart??field.value.length);}catch{close();return;}
    close();if(!next.length)return;input=field;items=next;active=0;render();
  }
  function keydown(event:KeyboardEvent){
    if(!input||!items.length||event.target!==input)return;
    if(['ArrowDown','ArrowUp','Enter','Escape','Tab'].includes(event.key)){
      if(event.key==='Tab'){close();return;}
      event.preventDefault();event.stopPropagation();
      if(event.key==='Escape')close();
      else if(event.key==='Enter')choose(active);
      else{active=(active+(event.key==='ArrowDown'?1:-1)+items.length)%items.length;render();}
    }
  }
  host.addEventListener('input',suggest);host.addEventListener('focusin',suggest);host.addEventListener('focusout',close);host.addEventListener('keydown',keydown,true);
  window.addEventListener('resize',close);
  return {update(next:Options){current=next;},destroy(){close();host.removeEventListener('input',suggest);host.removeEventListener('focusin',suggest);host.removeEventListener('focusout',close);host.removeEventListener('keydown',keydown,true);window.removeEventListener('resize',close);popup.remove();}};
}
