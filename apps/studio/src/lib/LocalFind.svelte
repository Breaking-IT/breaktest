<script lang="ts">
  import { tick, type Snippet } from "svelte";
  import { pattern } from "./plan-flags";

  let {label, editable=false, scoped=true, children}: {label:string; editable?:boolean; /** Off: Find goes to the search around it. */ scoped?:boolean; children:Snippet} = $props();
  let content:HTMLDivElement;
  let input=$state<HTMLInputElement>();
  let opened=$state(false), term=$state(""), replacement=$state(""), at=$state(0);
  type Hit = {node:Text | HTMLTextAreaElement; start:number; end:number};
  let hits=$state.raw<Hit[]>([]);
  let matchCase=$state(false), wholeWord=$state(false);
  let mirror:HTMLDivElement | undefined;
  const highlightName = "studio-find-active";
  let previous:HTMLElement | null;
  let activeRange:Range | undefined;
  let pendingScan=0;
  function clearMark() {
    mirror?.remove();
    mirror=undefined;
    if (activeRange) {
      if (typeof Highlight !== "undefined") CSS.highlights.get(highlightName)?.delete(activeRange);
      else {
        const selection = window.getSelection();
        if (selection?.rangeCount && selection.getRangeAt(0) === activeRange) selection.removeAllRanges();
      }
    }
    activeRange=undefined;
  }
  // Native textarea selections disappear when the search input takes focus. Mirror the
  // field's text layout to paint a match without changing its selection or edit caret.
  function paintField(field:HTMLTextAreaElement, hit:Hit, reveal:boolean) {
    const layer=document.createElement("div");
    layer.className="find-mirror";
    layer.setAttribute("aria-hidden","true");
    const style=getComputedStyle(field);
    for (const key of ["font","letter-spacing","line-height","text-indent","text-transform","tab-size","white-space","overflow-wrap","word-break","padding","direction","text-align"]) {
      layer.style.setProperty(key,style.getPropertyValue(key));
    }
    const mark=document.createElement("mark");
    mark.textContent=field.value.slice(hit.start,hit.end);
    layer.append(field.value.slice(0,hit.start),mark,field.value.slice(hit.end)+"\u200b");
    content.appendChild(layer);
    mirror=layer;
    sizeMirror(field);
    if (reveal) {
      const box=layer.getBoundingClientRect(), match=mark.getBoundingClientRect();
      if (match.top<box.top || match.bottom>box.bottom) field.scrollTop+=match.top-box.top-(box.height-match.height)/2;
      if (match.left<box.left || match.right>box.right) field.scrollLeft+=match.left-box.left;
      syncScroll(field);
    }
  }
  function syncScroll(field:HTMLTextAreaElement) {
    if (mirror) {mirror.scrollTop=field.scrollTop; mirror.scrollLeft=field.scrollLeft;}
  }
  function sizeMirror(field:HTMLTextAreaElement) {
    if (!mirror) return;
    Object.assign(mirror.style,{
      left:(field.offsetLeft+field.clientLeft)+"px", top:(field.offsetTop+field.clientTop)+"px",
      width:field.clientWidth+"px", height:field.clientHeight+"px",
    });
    syncScroll(field);
  }
  function show(reveal:boolean) {
    clearMark();
    const hit=hits[at];
    if (!hit) return;
    if (hit.node instanceof HTMLTextAreaElement) {
      paintField(hit.node,hit,reveal);
      return;
    }
    const range=document.createRange();
    range.setStart(hit.node,hit.start);
    range.setEnd(hit.node,hit.end);
    activeRange=range;
    if (typeof Highlight !== "undefined") {
      if (!CSS.highlights.has(highlightName)) CSS.highlights.set(highlightName,new Highlight());
      CSS.highlights.get(highlightName)!.add(range);
    } else if (reveal) {
      const selection=window.getSelection();
      selection?.removeAllRanges(); selection?.addRange(range);
    }
    if (!reveal) return;
    for (let parent=hit.node.parentElement;parent;parent=parent.parentElement) {
      if (parent.scrollHeight<=parent.clientHeight || !/auto|scroll/.test(getComputedStyle(parent).overflowY)) continue;
      const match=range.getBoundingClientRect(), box=parent.getBoundingClientRect();
      if (match.top < box.top+48 || match.bottom > box.bottom) parent.scrollTop+=match.top-box.top-parent.clientHeight/2;
    }
  }
  function scan(reveal=false, replaced?:{start:number; end:number}) {
    const found:Hit[]=[];
    if (term) {
      const re=pattern({query:term, regex:false, caseSensitive:matchCase, wholeWord});
      const add=(node:Hit["node"],text:string) => {
        for (const match of text.matchAll(re)) found.push({node,start:match.index,end:match.index+match[0].length});
      };
      const field=editable && content.querySelector("textarea");
      if (field) add(field,field.value);
      else {
        const walker=document.createTreeWalker(content,NodeFilter.SHOW_TEXT);
        while(walker.nextNode()) {
          const node=walker.currentNode as Text;
          re.lastIndex=0;
          if(re.test(node.data) && node.parentElement?.getClientRects().length && !node.parentElement.closest("button,script,style,[role=search],.find-mirror")) {
            re.lastIndex=0;
            add(node,node.data);
          }
        }
      }
    }
    hits=found;
    at=Math.min(at,Math.max(0,hits.length-1));
    if (replaced) {
      const next=hits.findIndex(hit=>hit.start>=replaced.end);
      at=next<0 ? hits.findIndex(hit=>hit.end<=replaced.start) : next;
    }
    show(reveal);
  }
  async function open() {
    if (!opened) {
      previous=document.activeElement as HTMLElement;
      const field=content.querySelector("textarea");
      const sel=window.getSelection();
      const selected=field ? field.value.slice(field.selectionStart,field.selectionEnd) :
        sel?.anchorNode && content.contains(sel.anchorNode) && content.contains(sel.focusNode) ? sel.toString() : "";
      if (selected) term=selected;
      opened=true; at=0;
    }
    await tick(); input?.focus(); input?.select(); scan(true);
  }
  function close() {
    opened=false; clearMark();
    (previous?.isConnected ? previous : content.parentElement)?.focus({preventScroll:true});
  }
  function step(delta:number) {
    if (pendingScan) {
      cancelAnimationFrame(pendingScan);
      pendingScan=0;
      scan();
    }
    if (!hits.length) return;
    if (at<0) at=delta>0 ? 0 : hits.length-1;
    else at=(at+delta+hits.length)%hits.length;
    show(true);
  }
  function replace(all:boolean) {
    const field=content.querySelector("textarea");
    if (!field) return;
    scan();
    if (!hits.length || (!all && at<0)) return;
    const targets=all ? hits : [hits[at]];
    const start=targets[0].start;
    let offset=start;
    const parts=[];
    for (const hit of targets) { parts.push(field.value.slice(offset,hit.start),replacement); offset=hit.end; }
    const inserted = parts.join("");
    field.setRangeText(inserted,start,offset,"end");
    field.dispatchEvent(new Event("input",{bubbles:true}));
    field.dispatchEvent(new Event("change",{bubbles:true}));
    scan(true,{start,end:start+inserted.length});
  }
  function listen(node:HTMLElement) {
    node.addEventListener("studio-find",open);
    return {destroy(){node.removeEventListener("studio-find",open);clearMark();}};
  }
  $effect(()=>{
    if (!opened) return;
    const field=editable ? content.querySelector("textarea") : null;
    const refresh=()=>scan();
    const scroll=()=>{if (field) syncScroll(field);};
    const resize=new ResizeObserver(()=>{if (field) sizeMirror(field);});
    const observer=new MutationObserver(()=>{
      if (!pendingScan) pendingScan=requestAnimationFrame(()=>{pendingScan=0; refresh();});
    });
    if (field) {
      resize.observe(field);
      field.addEventListener("scroll",scroll);
      field.addEventListener("input",refresh);
    } else observer.observe(content,{subtree:true,characterData:true,childList:true});
    return ()=>{
      cancelAnimationFrame(pendingScan); pendingScan=0;
      observer.disconnect(); resize.disconnect();
      field?.removeEventListener("scroll",scroll); field?.removeEventListener("input",refresh);
    };
  });
</script>
<div data-local-find={scoped ? "" : undefined} use:listen tabindex="-1">
  {#if opened}
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions (Escape closes search from every control in the bar.) -->
    <div class="bar" role="search" aria-label={'Find in '+label} onkeydown={e=>{
      if(e.key==="Escape"){e.preventDefault();e.stopPropagation();close();}
      else if(e.key==="Enter" && e.target===input){e.preventDefault();step(e.shiftKey?-1:1);}
    }}>
      <div class="row"><input bind:this={input} aria-label={'Find in '+label} placeholder={'Find in '+label} value={term} oninput={e=>{term=e.currentTarget.value;at=0;scan(true);}}/>
      <span role="status">{at>=0 && hits.length ? (at+1)+" of "+hits.length : hits.length+" matches"}</span>
      <button disabled={!hits.length} onclick={()=>step(-1)}>Previous</button><button disabled={!hits.length} onclick={()=>step(1)}>Next</button>
      <button aria-label="Close local search" onclick={close}>×</button></div>
      {#if editable}<div class="row"><input aria-label="Replacement" placeholder="Replace with" bind:value={replacement}/>
        <button disabled={!hits.length || at<0} onclick={()=>replace(false)}>Replace</button><button disabled={!hits.length} onclick={()=>replace(true)}>Replace all</button>
        <label><input type="checkbox" checked={matchCase} onchange={e=>{matchCase=e.currentTarget.checked;at=0;scan(true);}}/> Match case</label>
        <label><input type="checkbox" checked={wholeWord} onchange={e=>{wholeWord=e.currentTarget.checked;at=0;scan(true);}}/> Whole word</label>
      </div>{/if}
    </div>
  {/if}
  <div class:field-content={editable} bind:this={content}>{@render children()}</div>
</div>
<style>
  .bar { position:sticky;top:0;z-index:2;display:grid;gap:4px;padding:6px 8px;background:var(--panel);border-bottom:1px solid var(--line) }
  .row {display:flex;align-items:center;flex-wrap:wrap;gap:4px 6px}
  .row > input {box-sizing:border-box;width:clamp(100px,36%,260px);min-width:0;height:25px}
  .field-content {position:relative}
  .field-content :global(.find-mirror) {position:absolute;box-sizing:border-box;overflow:hidden;pointer-events:none;color:transparent;background:transparent;user-select:none}
  .field-content :global(.find-mirror mark) {background:#ffd373;color:#201600}
  .row label {display:inline-flex;align-items:center;gap:4px}
  .bar span {color:var(--dim);font-variant-numeric:tabular-nums}
  :global(::highlight(studio-find-active)) {background:#ffd373;color:#201600}
</style>
