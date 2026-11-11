import {templateFunctions, templatePrefix} from './template-functions.ts';
import {variableNames} from './yaml-complete.ts';
type Options={text:string;path?:string[]};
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
