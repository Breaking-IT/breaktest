<script lang="ts">
  // The code editor's right-click menu: the clipboard, Select All, Beautify and Unbeautify (back
  // to one line). Each of those two is greyed out, with the reason under it, where it would not
  // change anything.
  let { x, y, selected, readonly, beautify, unbeautify, onAsk, onCut, onCopy, onPaste, onSelectAll, onBeautify, onUnbeautify, onClose }: {
    x: number; y: number;
    /** Whether text is selected (Cut and Copy need some). */
    selected: boolean;
    readonly: boolean;
    /** What Beautify would lay out, or why it would not. */
    beautify: { what: string } | { reason: string };
    /** What Unbeautify would put on one line, or why it would not. */
    unbeautify: { what: string } | { reason: string };
    onAsk?: () => void;
    onCut: () => void; onCopy: () => void; onPaste: () => void; onSelectAll: () => void; onBeautify: () => void; onUnbeautify: () => void;
    onClose: () => void;
  } = $props();

  let box = $state<HTMLDivElement>();
  const mac = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform);
  const key = (k: string) => (mac ? `⌘${k}` : `Ctrl+${k}`);
  const beautifyKey = mac ? "⇧⌥F" : "Shift+Alt+F";

  // Kept inside the window.
  const left = $derived(Math.max(8, Math.min(x, (typeof window === "undefined" ? 1200 : window.innerWidth) - 290)));
  const top = $derived(Math.max(8, Math.min(y, (typeof window === "undefined" ? 800 : window.innerHeight) - (onAsk ? 310 : 260))));

  $effect(() => {
    const away = (event: PointerEvent) => { if (box && !box.contains(event.target as Node)) onClose(); };
    const keys = (event: KeyboardEvent) => { if (event.key === "Escape") { event.stopPropagation(); event.preventDefault(); onClose(); } };
    window.addEventListener("pointerdown", away, true);
    window.addEventListener("keydown", keys, true);
    window.addEventListener("blur", onClose);
    return () => { window.removeEventListener("pointerdown", away, true); window.removeEventListener("keydown", keys, true); window.removeEventListener("blur", onClose); };
  });
  $effect(() => { box?.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus(); });

  function menuKeys(event: KeyboardEvent) {
    if (!["ArrowDown", "ArrowUp"].includes(event.key)) return;
    event.preventDefault();
    const items = [...(box?.querySelectorAll<HTMLButtonElement>("[role=menuitem]:not(:disabled)") ?? [])];
    const at = items.indexOf(document.activeElement as HTMLButtonElement);
    items[(at + (event.key === "ArrowDown" ? 1 : items.length - 1)) % items.length]?.focus();
  }
  /** Runs an item; the menu closes first, so the editor has the focus back for it. */
  const run = (action: () => void) => () => { onClose(); action(); };
</script>

<div class="editor-menu" bind:this={box} style:left={`${left}px`} style:top={`${top}px`} role="presentation" oncontextmenu={(event) => event.preventDefault()}>
  <div role="menu" tabindex="-1" aria-label="Editor" onkeydown={menuKeys}>
    {#if onAsk}
      <button role="menuitem" onclick={run(onAsk)}>Ask Agent…<kbd>{key("J")}</kbd></button>
      <hr />
    {/if}
    <button role="menuitem" onclick={run(onCut)} disabled={!selected || readonly}>Cut<kbd>{key("X")}</kbd></button>
    <button role="menuitem" onclick={run(onCopy)} disabled={!selected}>Copy<kbd>{key("C")}</kbd></button>
    <button role="menuitem" onclick={run(onPaste)} disabled={readonly}>Paste<kbd>{key("V")}</kbd></button>
    <button role="menuitem" onclick={run(onSelectAll)}>Select All<kbd>{key("A")}</kbd></button>
    <hr />
    {#if "what" in beautify && !readonly}
      <button role="menuitem" onclick={run(onBeautify)}>Beautify <span class="dim">{beautify.what}</span><kbd>{beautifyKey}</kbd></button>
    {:else}
      <button role="menuitem" disabled aria-describedby="beautify-why">Beautify<kbd>{beautifyKey}</kbd></button>
      <p class="hint" id="beautify-why">{readonly ? "This file is read-only" : "reason" in beautify ? beautify.reason : ""}</p>
    {/if}
    {#if "what" in unbeautify && !readonly}
      <button role="menuitem" onclick={run(onUnbeautify)}>Unbeautify <span class="dim">{unbeautify.what} to one line</span></button>
    {:else}
      <button role="menuitem" disabled aria-describedby="unbeautify-why">Unbeautify</button>
      {#if !readonly && "reason" in unbeautify && !("reason" in beautify && beautify.reason === unbeautify.reason)}<p class="hint" id="unbeautify-why">{unbeautify.reason}</p>{/if}
    {/if}
  </div>
</div>

<style>
  .editor-menu { position: fixed; z-index: 1000; min-width: 220px; max-width: 280px; padding: 4px; background: var(--raised); border: 1px solid var(--line); border-radius: 8px; box-shadow: 0 10px 30px rgb(0 0 0 / 0.35); font-size: 12px; user-select: none; -webkit-user-select: none; }
  [role=menu] { display: flex; flex-direction: column; outline: none; }
  [role=menuitem] { display: flex; align-items: baseline; gap: 6px; width: 100%; text-align: left; border: 0; border-radius: 5px; background: transparent; padding: 5px 10px; white-space: nowrap; font-size: 12px; }
  [role=menuitem]:hover:not(:disabled), [role=menuitem]:focus-visible { background: var(--select); outline: none; }
  [role=menuitem]:disabled { color: var(--dim); cursor: default; }
  kbd { margin-left: auto; padding-left: 16px; color: var(--dim); font: 11px var(--sans); background: none; border: 0; }
  hr { width: 100%; margin: 4px 0; border: 0; border-top: 1px solid var(--line); }
  .hint { margin: 0 10px 4px; color: var(--dim); font-size: 11px; white-space: normal; }
  .dim { color: var(--dim); }
</style>
