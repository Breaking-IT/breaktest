<script lang="ts">
  import type { Snippet } from "svelte";
  import { onMount } from "svelte";
  let { outline, editor, chat, showChat = false, flagCount, onFlags }: { outline: Snippet; editor: Snippet; chat?: Snippet; showChat?: boolean; flagCount: number; onFlags: () => void } = $props();
  let chatWidth = $state(360);
  let sidebar = $state(280);
  let outlineRight = $state(false);
  let host: HTMLDivElement;
  onMount(() => {
    try {
      const saved = JSON.parse(localStorage.getItem("bt-workspace") ?? "null");
      if (saved) {
        if (Number.isFinite(saved.sidebar)) sidebar = Math.max(200, Math.min(600, saved.sidebar));
        outlineRight = saved.outlineRight === true;
      }
    } catch { /* A damaged preference should not prevent opening a plan. */ }
  });
  $effect(() => { localStorage.setItem("bt-workspace", JSON.stringify({ sidebar, outlineRight })); });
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
  function resizeChat(event: PointerEvent) {
    const initial = chatWidth;
    drag(event, dx => chatWidth = Math.max(280, Math.min(host.clientWidth * .55, initial - dx)));
  }
  function reset() { sidebar=280; outlineRight=false; chatWidth=360; }
</script>

<div class="workspace" bind:this={host} class:outlineRight style:--sidebar="{sidebar}px">
  <aside class="outline">
    <div class="title">
      <strong>Plan explorer</strong>
      <button class="ghost" onclick={onFlags} aria-haspopup="dialog">⚑ Flags{flagCount ? ` · ${flagCount}` : ""}</button>
      <button class="ghost" onclick={() => outlineRight = !outlineRight} title="Move explorer to the other side">⇄</button>
    </div>
    <div class="tree">{@render outline()}</div>
  </aside>
  <button class="divider vertical" aria-label="Resize plan explorer" title="Drag to resize; arrow keys adjust width" onpointerdown={resizeSidebar} onkeydown={(e) => { if (["ArrowLeft", "ArrowRight"].includes(e.key)) { e.preventDefault(); sidebar = Math.max(200, Math.min(host.clientWidth * .45, sidebar + (e.key === "ArrowRight" ? 20 : -20))); } }}></button>
  <div class="work">
    <main class="editor">
      <div class="title"><strong>Editor</strong><span></span><button class="ghost" onclick={reset} title="Restore default layout">Reset layout</button></div>
      <div class="content">{@render editor()}</div>
    </main>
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
  .divider { padding: 0; height: 6px; flex: none; border: 0; border-radius: 0; background: var(--bg); cursor: row-resize; touch-action: none; }
  .divider.vertical { width: 6px; height: auto; cursor: col-resize; }
  .divider:hover, .divider:focus-visible { background: var(--accent); }
  .work { flex: 1; display: flex; min-width: 0; min-height: 0; }
  .editor { display: flex; flex-direction: column; overflow: hidden; min-height: 0; min-width: 0; background: var(--panel); }
  .editor { flex: 1; }
  .content { position: relative; flex: 1; min-height: 0; overflow: hidden; }
</style>
