<script lang="ts">
  import type { Snippet } from "svelte";
  import { onMount } from "svelte";
  import { drag } from "./pointer-drag";
  // `outlineRight`: the explorer is on the right, which the chat panel (ChatDock.svelte) then
  // leaves for the left. `onReset`: Reset layout, for what is laid out outside the workspace.
  let { outline, editor, file, fullPath, modified, outlineRight = $bindable(false), onReset, flagCount, onFlags }: { outline: Snippet; editor: Snippet; file: string; fullPath: string; modified: boolean; outlineRight?: boolean; onReset?: () => void; flagCount: number; onFlags: () => void } = $props();
  const split = $derived(Math.max(file.lastIndexOf("/"), file.lastIndexOf("\\")) + 1);
  let sidebar = $state(280);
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
  function resizeSidebar(event: PointerEvent) {
    const initial = sidebar;
    drag(event, dx => sidebar = Math.max(200, Math.min(host.clientWidth * .45, initial + dx * (outlineRight ? -1 : 1))));
  }
  function reset() { sidebar=280; outlineRight=false; onReset?.(); }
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
      <div class="title">
        <strong>Editor</strong>
        <div class="working-file" title={fullPath}>
          {#if split}<span class="folder">{file.slice(0, split)}</span>{/if}
          <span class="filename">{file.slice(split)}</span>
          {#if modified}<span class="modified" role="img" aria-label="Unsaved changes" title="Unsaved changes">●</span>{/if}
        </div>
        <button class="ghost" onclick={reset} title="Restore default layout">Reset layout</button>
      </div>
      <div class="content">{@render editor()}</div>
    </main>
  </div>
</div>

<style>
  .workspace { display: flex; min-height: 0; overflow: hidden; }
  .workspace.outlineRight { flex-direction: row-reverse; }
  .outline { width: min(var(--sidebar), 45%); flex: none; display: flex; flex-direction: column; background: var(--panel); min-width: 0; }
  .tree { flex: 1; overflow: auto; padding: 4px 0 12px; }
  .title { height: 37px; flex: none; display: flex; align-items: center; gap: 6px; padding: 0 10px; background: var(--raised); border-bottom: 1px solid var(--line); }
  .title strong { font-size: 11px; text-transform: uppercase; letter-spacing: .06em; color: var(--dim); }
  .outline .title strong { flex: 1; }
  .working-file { display: flex; flex: 1; min-width: 0; align-items: center; margin-left: 6px; font-size: 12px; white-space: nowrap; }
  .folder, .filename { overflow: hidden; text-overflow: ellipsis; }
  .folder { color: var(--dim); max-width: 50%; }
  .filename { font-weight: 500; }
  .modified { margin-left: 6px; color: var(--accent); font-size: 9px; }
  .editor .title button { flex: none; }
  .title button, .title :global(.dropdown) { font-size: 11px; padding: 2px 5px; }
  .divider { padding: 0; height: 6px; flex: none; border: 0; border-radius: 0; background: var(--bg); cursor: row-resize; touch-action: none; }
  .divider.vertical { width: 6px; height: auto; cursor: col-resize; }
  .divider:hover, .divider:focus-visible { background: var(--accent); }
  .work { flex: 1; display: flex; min-width: 0; min-height: 0; }
  .editor { display: flex; flex-direction: column; overflow: hidden; min-height: 0; min-width: 0; background: var(--panel); }
  .editor { flex: 1; }
  .content { position: relative; flex: 1; min-height: 0; overflow: hidden; }
</style>
