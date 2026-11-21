<script lang="ts">
  import type { Snippet } from "svelte";
  import { onMount } from "svelte";
  import Dropdown from "./Dropdown.svelte";
  let { outline, editor, results, chat, showChat = false, flagCount, onFlags }: { outline: Snippet; editor: Snippet; results: Snippet; chat?: Snippet; showChat?: boolean; flagCount: number; onFlags: () => void } = $props();
  let chatWidth = $state(360);
  type Dock = "bottom" | "right" | "floating" | "hidden";
  let dock = $state<Dock>("bottom");
  let sidebar = $state(280);
  let resultSize = $state(320);
  let outlineRight = $state(false);
  let x = $state(360), y = $state(150);
  let host: HTMLDivElement;
  onMount(() => {
    try {
      const saved = JSON.parse(localStorage.getItem("bt-workspace") ?? "null");
      if (saved) {
        if (["bottom", "right", "floating", "hidden"].includes(saved.dock)) dock = saved.dock;
        if (Number.isFinite(saved.sidebar)) sidebar = Math.max(200, Math.min(600, saved.sidebar));
        if (Number.isFinite(saved.resultSize)) resultSize = Math.max(160, Math.min(600, saved.resultSize));
        outlineRight = saved.outlineRight === true;
      }
    } catch { /* A damaged preference should not prevent opening a plan. */ }
  });
  $effect(() => { localStorage.setItem("bt-workspace", JSON.stringify({ dock, sidebar, resultSize, outlineRight })); });
  function drag(event: PointerEvent, move: (dx: number, dy: number) => void) {
    if (event.button !== 0) return;
    event.preventDefault();
    const target = event.currentTarget as HTMLElement;
    const startX = event.clientX, startY = event.clientY;
    target.setPointerCapture(event.pointerId);
    const update = (e: PointerEvent) => move(e.clientX - startX, e.clientY - startY);
    const finish = () => {
      target.removeEventListener("pointermove", update);
      target.removeEventListener("lostpointercapture", finish);
      target.removeEventListener("pointerup", release);
      target.removeEventListener("pointercancel", release);
    };
    const release = (e: PointerEvent) => { if (target.hasPointerCapture(e.pointerId)) target.releasePointerCapture(e.pointerId); finish(); };
    target.addEventListener("pointermove", update);
    target.addEventListener("lostpointercapture", finish);
    target.addEventListener("pointerup", release);
    target.addEventListener("pointercancel", release);
  }
  function resizeSidebar(event: PointerEvent) {
    const initial = sidebar;
    drag(event, dx => sidebar = Math.max(200, Math.min(host.clientWidth * .45, initial + dx * (outlineRight ? -1 : 1))));
  }
  function resizeResults(event: PointerEvent) {
    const initial = resultSize;
    drag(event, (dx, dy) => resultSize = Math.max(160, Math.min((dock === "right" ? host.clientWidth - sidebar : host.clientHeight) * .7, initial - (dock === "right" ? dx : dy))));
  }
  function moveWindow(event: PointerEvent) {
    if (dock !== "floating" || (event.target as HTMLElement).closest("button,select")) return;
    const initialX = x, initialY = y;
    drag(event, (dx, dy) => { x = Math.max(0, Math.min(window.innerWidth - 360, initialX + dx)); y = Math.max(44, Math.min(window.innerHeight - 100, initialY + dy)); });
  }
  function resizeChat(event: PointerEvent) {
    const initial = chatWidth;
    drag(event, dx => chatWidth = Math.max(280, Math.min(host.clientWidth * .55, initial - dx)));
  }
  export function showResults() { if (dock === "hidden") dock = "bottom"; }
  function reset() { sidebar = 280; resultSize = 320; dock = "bottom"; outlineRight = false; x = 360; y = 150; }
</script>

<div class="workspace" bind:this={host} class:outlineRight style:--sidebar="{sidebar}px" style:--result-size="{resultSize}px">
  <aside class="outline">
    <div class="title">
      <strong>Plan explorer</strong>
      <button class="ghost" onclick={onFlags} aria-haspopup="dialog">⚑ Flags{flagCount ? ` · ${flagCount}` : ""}</button>
      <button class="ghost" onclick={() => outlineRight = !outlineRight} title="Move explorer to the other side">⇄</button>
    </div>
    <div class="tree">{@render outline()}</div>
  </aside>
  <button class="divider vertical" aria-label="Resize plan explorer" title="Drag to resize; arrow keys adjust width" onpointerdown={resizeSidebar} onkeydown={(e) => { if (["ArrowLeft", "ArrowRight"].includes(e.key)) { e.preventDefault(); sidebar = Math.max(200, Math.min(host.clientWidth * .45, sidebar + (e.key === "ArrowRight" ? 20 : -20))); } }}></button>
  <div class="work" class:right={dock === "right"} class:bottom={dock === "bottom"}>
    <main class="editor">
      <div class="title"><strong>Editor</strong><span></span><label>Results <Dropdown aria-label="Results layout" value={dock} onchange={(v) => (dock = v as Dock)} options={[{ value: "bottom", label: "Below editor" }, { value: "right", label: "Beside editor" }, { value: "floating", label: "Floating window" }, { value: "hidden", label: "Hidden" }]} /></label><button class="ghost" onclick={reset} title="Restore default layout">Reset layout</button></div>
      <div class="content">{@render editor()}</div>
    </main>
    {#if dock === "bottom" || dock === "right"}
      <button class="divider" class:vertical={dock === "right"} aria-label="Resize results" title="Drag to resize; arrow keys adjust size" onpointerdown={resizeResults} onkeydown={(e) => { if (["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"].includes(e.key)) { e.preventDefault(); resultSize = Math.max(160, Math.min((dock === "right" ? host.clientWidth - sidebar : host.clientHeight) * .7, resultSize + (["ArrowUp", "ArrowLeft"].includes(e.key) ? 20 : -20))); } }}></button>
    {/if}
    {#if dock !== "hidden"}
      <section class="results" class:floating={dock === "floating"} style:left={dock === "floating" ? `${x}px` : undefined} style:top={dock === "floating" ? `${y}px` : undefined} aria-label="Results panel">
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div class="title" onpointerdown={moveWindow}><strong>Results</strong><span></span>{#if dock === "floating"}<button class="ghost" onclick={() => dock = "bottom"}>Dock</button>{:else}<button class="ghost" onclick={() => dock = "floating"}>Float</button>{/if}<button class="ghost" onclick={() => dock = "hidden"} aria-label="Hide results">×</button></div>
        <div class="content">{@render results()}</div>
      </section>
    {/if}
  </div>
  {#if chat}
    {#if showChat}<button class="divider vertical" aria-label="Resize chat" onpointerdown={resizeChat} onkeydown={e=>{if(e.key==='ArrowLeft')chatWidth+=20;else if(e.key==='ArrowRight')chatWidth=Math.max(280,chatWidth-20);}}></button>{/if}
    <aside class="chat" class:chatHidden={!showChat} style:width="{chatWidth}px">{@render chat()}</aside>
  {/if}
</div>

<style>
  .chat { flex:none;min-width:280px;max-width:55%;min-height:0;border-left:1px solid var(--line); }
  .chatHidden { display:none; }
  .workspace { display: flex; min-height: 0; overflow: hidden; }
  .workspace.outlineRight { flex-direction: row-reverse; }
  .outline { width: min(var(--sidebar), 45%); flex: none; display: flex; flex-direction: column; background: var(--panel); min-width: 0; }
  .tree { flex: 1; overflow: auto; padding: 4px 0 12px; }
  .title { height: 37px; flex: none; display: flex; align-items: center; gap: 6px; padding: 0 10px; background: var(--raised); border-bottom: 1px solid var(--line); }
  .title strong { font-size: 11px; text-transform: uppercase; letter-spacing: .06em; color: var(--dim); }
  .title span, .outline .title strong { flex: 1; }
  .title button, .title :global(.dropdown) { font-size: 11px; padding: 2px 5px; }
  label { display: flex; align-items: center; gap: 6px; color: var(--dim); font-size: 11px; }
  .divider { padding: 0; height: 6px; flex: none; border: 0; border-radius: 0; background: var(--bg); cursor: row-resize; touch-action: none; }
  .divider.vertical { width: 6px; height: auto; cursor: col-resize; }
  .divider:hover, .divider:focus-visible { background: var(--accent); }
  .work { flex: 1; display: flex; min-width: 0; min-height: 0; }
  .work.bottom { flex-direction: column; }
  .editor, .results { display: flex; flex-direction: column; overflow: hidden; min-height: 0; min-width: 0; background: var(--panel); }
  .editor { flex: 1; }
  .content { position: relative; flex: 1; min-height: 0; overflow: hidden; }
  .results { flex: none; }
  .bottom .results:not(.floating) { height: min(var(--result-size), 70%); }
  .right .results:not(.floating) { width: min(var(--result-size), 65%); }
  .results.floating { position: fixed; width: min(760px, 80vw); height: 400px; min-width: 360px; min-height: 180px; max-width: 95vw; max-height: 80vh; resize: both; z-index: 5; border: 1px solid var(--accent); border-radius: 8px; box-shadow: 0 12px 40px #0006; }
  .floating .title { cursor: move; touch-action: none; }
</style>
