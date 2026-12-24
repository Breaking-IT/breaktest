<script lang="ts">
  import { isTypeScript } from "./typescript-plan";

  let { file, fullPath, modified, preview, maximized, idsShown, back, forward,
    onOpen, onFind, onProjectFind, onFormat, onCopy, onMaximize, onReset, onIds }: {
    file: string; fullPath: string; modified: boolean; preview: boolean; maximized: boolean; idsShown: boolean;
    back?: () => void; forward?: () => void;
    onOpen: () => void; onFind: () => void; onProjectFind: () => void; onFormat: () => void;
    onCopy: (path: string) => void; onMaximize: () => void; onReset: () => void; onIds: () => void;
  } = $props();
  const split = $derived(Math.max(file.lastIndexOf("/"), file.lastIndexOf("\\")) + 1);
  const mod = navigator.platform.includes("Mac") ? "⌘" : "Ctrl+";
  const expand = $derived(maximized ? "Restore editor" : "Maximize editor");
  let menu: HTMLDivElement;
  let trigger: HTMLButtonElement;
  function toggle() {
    if (menu.matches(":popover-open")) return menu.hidePopover();
    menu.showPopover();
    const box = trigger.getBoundingClientRect();
    menu.style.top = box.bottom + 4 + "px";
    menu.style.left = Math.max(4, box.right - menu.offsetWidth) + "px";
    menu.querySelector("button")?.focus();
  }
  function choose(action: () => void) {
    menu.hidePopover();
    trigger.focus();
    action();
  }
</script>

<div class="bar">
  <strong>Editor</strong>
  <button class="ghost nav" title="Back" aria-label="Back" disabled={!back} onclick={back}>‹</button>
  <button class="ghost nav" title="Forward" aria-label="Forward" disabled={!forward} onclick={forward}>›</button>
  <button class="ghost file" title={fullPath + "\nOpen another file"} aria-label={"Open file · " + file} onclick={onOpen}>
    {#if split}<span class="folder">{file.slice(0, split)}</span>{/if}
    <span class="filename">{file.slice(split)}</span>
    {#if modified}<span class="modified" role="img" aria-label="Unsaved changes" title="Unsaved changes">●</span>{/if}
    <span class="caret" aria-hidden="true">▾</span>
  </button>
  <button class="ghost find" title={`Find in this file (${mod}F)`} aria-label={preview ? "Find" : "Find / Replace"} onclick={onFind}>
    <svg viewBox="0 0 16 16" aria-hidden="true"><circle cx="7" cy="7" r="4.8"/><path d="m11 11 3.5 3.5"/></svg>
    <span>{preview ? "Find" : "Find / Replace"}</span>
  </button>
  <button class="ghost" aria-label={expand} title={expand} aria-pressed={maximized} onclick={onMaximize}>
    <svg viewBox="0 0 16 16" aria-hidden="true"><path d={maximized ? "M2 6h4V2m4 0v4h4m0 4h-4v4m-4 0v-4H2" : "M2 6V2h4m4 0h4v4m0 4v4h-4m-4 0H2v-4"}/></svg>
  </button>
  <button class="ghost more" bind:this={trigger} title="Editor actions" aria-label="Editor actions" onclick={toggle}>⋯</button>
</div>
<div class="actions" bind:this={menu} popover="auto" role="group" aria-label="Editor actions">
  <button class="ghost" onclick={() => choose(onProjectFind)}>Find in project <kbd>{mod}⇧F</kbd></button>
  {#if isTypeScript(file)}
    <button class="ghost" disabled={preview} onclick={() => choose(onFormat)}>Format file</button>
    <button class="ghost" aria-pressed={idsShown} onclick={() => choose(onIds)}>Show request IDs <span>{idsShown ? "✓" : ""}</span></button>
  {/if}
  <hr/>
  <button class="ghost" onclick={() => choose(() => onCopy(file))}>Copy relative path</button>
  <button class="ghost" onclick={() => choose(() => onCopy(fullPath))}>Copy full path</button>
  <hr/>
  <button class="ghost" onclick={() => choose(onReset)}>Reset layout</button>
</div>

<style>
  .bar { display:flex; align-items:center; gap:3px; flex:none; height:37px; padding:0 8px; background:var(--raised); border-bottom:1px solid var(--line); container-type:inline-size; }
  strong { font-size:11px; text-transform:uppercase; letter-spacing:.06em; color:var(--dim); margin:0 6px 0 2px; }
  button { display:flex; align-items:center; justify-content:center; padding:3px 5px; font-size:12px; height:26px; white-space:nowrap; }
  svg { width:15px; height:15px; fill:none; stroke:currentColor; stroke-width:1.5; stroke-linecap:round; }
  .nav, .more { font-size:19px; width:24px; flex:none; }
  .file { min-width:0; justify-content:flex-start; margin-right:auto; }
  .folder, .filename { overflow:hidden; text-overflow:ellipsis; }
  .folder { color:var(--dim); max-width:50%; }
  .filename { font-weight:500; }
  .modified { margin-left:6px; color:var(--accent); font-size:9px; }
  .caret { margin-left:6px; color:var(--dim); }
  .find { gap:5px; font-size:11px; }
  .actions { position:fixed; inset:auto; margin:0; background:var(--panel); color:var(--text); border:1px solid var(--line); border-radius:7px; padding:4px; box-shadow:0 6px 20px #0002; }
  .actions button { width:100%; justify-content:space-between; gap:20px; padding:5px 9px; }
  hr { border:0; border-top:1px solid var(--line); margin:4px; }
  @container (max-width: 500px) { .find span { display:none; } }
  @container (max-width: 360px) { strong, .folder { display:none; } }
</style>
