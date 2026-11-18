<script lang="ts">
  import { tick, untrack } from "svelte";
  import { logLevel, logLevels, type LogLevel } from "./run-log";
  let { lines }: { lines: string[] } = $props();
  function modal(el:HTMLDialogElement){el.showModal();}
  let open = $state(false);
  let enabled = $state<Record<LogLevel, boolean>>({ Info: true, Warning: true, Error: true });
  const entries = $derived(lines.map(line => ({ line, level: logLevel(line) })));
  const visible = $derived(entries.filter(entry => enabled[entry.level]));
  let viewport = $state<HTMLDivElement>();
  $effect.pre(() => {
    if (!open) return;
    void visible;
    const follow = untrack(() => !viewport || viewport.scrollHeight - viewport.clientHeight - viewport.scrollTop < 8);
    if (follow) void tick().then(() => { if (viewport) viewport.scrollTop = viewport.scrollHeight; });
  });
</script>

<section class="console" aria-label="Engine log">
  <div class="controls">
    <button class="ghost" aria-expanded={open} onclick={() => open = !open}>Engine log ({lines.length}) {open ? "▴" : "▾"}</button>
  </div>
  {#if open}
    <dialog aria-label="Engine log" use:modal oncancel={()=>open=false}>
      <div class="controls"><strong>Engine log ({lines.length})</strong>
      {#each logLevels as level}<label><input type="checkbox" bind:checked={enabled[level]} />{level}</label>{/each}
      <button onclick={()=>open=false}>Close</button></div>
    <!-- Keyboard users can focus this scrollable region to read older lines. -->
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <div class="messages" bind:this={viewport} tabindex="0" role="region" aria-label="Log messages">
      {#each visible as entry}
        <div class:warning={entry.level === "Warning"} class:error-line={entry.level === "Error"}>{entry.line}</div>
      {:else}
        <span class="dim">{lines.length ? "No messages match these filters." : "No messages yet."}</span>
      {/each}
    </div>
    </dialog>
  {/if}
</section>

<style>
  dialog{width:min(920px,90vw);background:var(--panel);color:var(--text);border:1px solid var(--line);border-radius:8px}dialog::backdrop{background:#0007}dialog button{margin-left:auto}
  .console { flex: none; border-bottom: 1px solid var(--line); }
  .controls { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; padding: 3px 8px; }
  label { display: inline-flex; align-items: center; gap: 3px; font-size: 12px; }
  .messages { max-height:65vh; overflow: auto; padding: 6px 12px; white-space: pre-wrap; overflow-wrap: anywhere; font: 12px/1.5 var(--mono); }
  .warning { color: var(--warn); }
  .error-line { color: var(--bad); }
</style>
