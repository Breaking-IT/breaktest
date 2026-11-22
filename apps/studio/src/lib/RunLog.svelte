<script lang="ts">
  import LocalFind from "./LocalFind.svelte";
  import { tick, untrack } from "svelte";
  import { logLevel, logLevels, type LogLevel } from "./run-log";
  let { lines, load }: { lines: string[]; load?: (offset:number) => Promise<{lines:string[]; next:number|null}> } = $props();
  function modal(el:HTMLDialogElement){el.showModal();}
  let open = $state(false);
  let saved = $state.raw<string[]>([]), next = $state<number|null>(0), loading = $state(false), problem = $state("");
  async function more() {
    if (!load || next === null || loading) return;
    loading=true; problem="";
    try {
      const page=await load(next); saved=[...saved,...page.lines]; next=page.next;
    } catch(e) {problem=String(e);} finally {loading=false;}
  }
  function toggle(){open=!open;if(open && load && !saved.length) void more();}
  const shown = $derived(load ? saved : lines);
  let enabled = $state<Record<LogLevel, boolean>>({ Info: true, Warning: true, Error: true });
  const entries = $derived(shown.map(line => ({ line, level: logLevel(line) })));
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
    <button class="ghost" aria-expanded={open} onclick={toggle}>Engine log{load && !saved.length ? "" : " ("+shown.length+")"} {open ? "▴" : "▾"}</button>
  </div>
  {#if open}
    <dialog aria-label="Engine log" use:modal oncancel={()=>open=false}>
      <div class="controls"><strong>Engine log ({shown.length})</strong>
      {#each logLevels as level}<label><input type="checkbox" bind:checked={enabled[level]} />{level}</label>{/each}
      <button onclick={()=>open=false}>Close</button></div>
    <LocalFind label="engine log">
    <!-- Keyboard users can focus this scrollable region to read older lines. -->
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <div class="messages" bind:this={viewport} tabindex="0" role="region" aria-label="Log messages">
      {#each visible as entry}
        <div class:warning={entry.level === "Warning"} class:error-line={entry.level === "Error"}>{entry.line}</div>
      {:else}
        <span class="dim">{shown.length ? "No messages match these filters." : loading ? "Loading log…" : load ? "No saved log for this run." : "No messages yet."}</span>
      {/each}
    </div>
    </LocalFind>
    {#if problem}<p role="alert">{problem}</p>{/if}
    {#if load && next !== null}<button disabled={loading} onclick={more}>{loading ? "Loading…" : "Load more"}</button>{/if}
    </dialog>
  {/if}
</section>

<style>
  dialog{width:min(920px,90vw);background:var(--panel);color:var(--text);border:1px solid var(--line);border-radius:8px}dialog::backdrop{background:#0007}dialog button{margin-left:auto}
  .console { flex: none; }
  .controls { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; padding: 3px 8px; }
  label { display: inline-flex; align-items: center; gap: 3px; font-size: 12px; }
  .messages { max-height:65vh; overflow: auto; padding: 6px 12px; white-space: pre-wrap; overflow-wrap: anywhere; font: 12px/1.5 var(--mono); }
  .warning { color: var(--warn); }
  .error-line { color: var(--bad); }
</style>
