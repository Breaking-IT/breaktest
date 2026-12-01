<script lang="ts">
  // File › Export Pack…: packs the open project into one `.btz` archive (`bt pack`) that
  // `bt check`, `validate` and `run` open directly. The data files (the CSV files the flows
  // read) go in by default; left out, the archive lists them and a run reads each one from
  // beside the archive, at its path in the project folder.
  import type { Backend, PackExported } from "./backend.ts";

  let { api, plan, folder, beforeExport, onClose }: {
    api: Backend;
    /** The project's breaktest.config.ts. */
    plan: string;
    /** The project folder: where the archive goes unless another place is picked. */
    folder: string;
    /** Saves unsaved changes first, since the engine packs the files on disk; false stops. */
    beforeExport: () => Promise<boolean>;
    onClose: () => void;
  } = $props();

  let includeData = $state(true);
  let phase = $state<"ask" | "packing" | "done" | "failed">("ask");
  let result = $state<PackExported | null>(null);
  let error = $state("");

  const separator = $derived(folder.includes("\\") && !folder.includes("/") ? "\\" : "/");
  const suggested = $derived(`${folder}${folder ? separator : ""}${(folder.split(/[\\/]/).pop() || "project").replace(/[^\w.-]+/g, "-")}.btz`);
  const kib = (bytes: number) => `${Math.max(1, Math.ceil(bytes / 1024)).toLocaleString()} KiB`;

  async function exportPack() {
    error = "";
    try {
      if (!(await beforeExport())) { error = "The project could not be saved, so nothing was packed."; phase = "failed"; return; }
      const out = await api.pickSavePack(suggested);
      if (!out) return;
      phase = "packing";
      result = await api.exportPack(plan, out.toLowerCase().endsWith(".btz") ? out : `${out}.btz`, includeData);
      phase = "done";
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
      phase = "failed";
    }
  }

  function close() { if (phase !== "packing") onClose(); }
</script>

<svelte:window onkeydown={(event) => { if (event.key === "Escape") { event.preventDefault(); close(); } }} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={close}>
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="sheet" role={phase === "failed" ? "alertdialog" : "dialog"} tabindex="-1" aria-labelledby="export-pack-title" aria-busy={phase === "packing"} onclick={(event) => event.stopPropagation()}>
    {#if phase === "done" && result}
      <h3 id="export-pack-title">Pack exported</h3>
      <p class="path">{result.output}</p>
      <p class="dim">{result.files.length} file{result.files.length === 1 ? "" : "s"}, {kib(result.total_size)} packed into {kib(result.archive_size)}. Open, validate or run it as it is with <code>bt run</code>; File › Open unpacks it into a project folder to edit.</p>
      {#if result.external?.length}
        <p>Data files left out; put them beside the archive at these paths before it runs:</p>
        <ul>{#each result.external as file (file)}<li><code>{file}</code></li>{/each}</ul>
      {/if}
      {#if result.warnings.length}
        <ul class="warnings">{#each result.warnings as warning (warning)}<li>{warning}</li>{/each}</ul>
      {/if}
      <div class="actions"><button class="primary" onclick={onClose}>OK</button></div>
    {:else}
      <h3 id="export-pack-title">Export pack</h3>
      <p class="dim">Packs the project and every file it reads into one <code>.btz</code> archive, to copy to a load generator or share. Unsaved changes are saved first.</p>
      <label class="check">
        <input type="checkbox" bind:checked={includeData} disabled={phase === "packing"} />
        <span>
          Include data files
          <span class="dim">The CSV files the flows read. Leave them out for data that is large, private or supplied where the test runs: the archive then reads each one from beside it, at its path in the project folder.</span>
        </span>
      </label>
      {#if phase === "failed"}<pre class="error">{error}</pre>{/if}
      <div class="actions">
        <button onclick={onClose} disabled={phase === "packing"}>Cancel</button>
        <button class="primary" onclick={exportPack} disabled={phase === "packing"}>{phase === "packing" ? "Packing…" : "Export…"}</button>
      </div>
    {/if}
  </div>
</div>

<style>
  .backdrop { position: fixed; inset: 0; background: rgb(0 0 0 / 0.35); display: grid; place-items: center; z-index: 10; }
  .sheet { background: var(--panel); border: 1px solid var(--line); border-radius: 10px; padding: 16px 20px; width: min(480px, calc(100vw - 48px)); max-height: calc(100vh - 80px); overflow-y: auto; user-select: text; }
  h3 { margin: 0 0 10px; }
  p { margin: 0 0 10px; }
  code { overflow-wrap: anywhere; }
  .path { font-family: var(--mono, ui-monospace, monospace); font-size: 12px; overflow-wrap: anywhere; }
  .check { display: flex; gap: 8px; align-items: flex-start; margin: 4px 0 8px; cursor: pointer; }
  .check input { flex: none; margin-top: 3px; }
  .check > span { display: flex; flex-direction: column; gap: 2px; }
  .check .dim { font-size: 12px; }
  ul { margin: 0 0 10px; padding-left: 18px; font-size: 12px; }
  .warnings { color: var(--warn, var(--bad)); }
  .error { white-space: pre-wrap; overflow-wrap: anywhere; margin: 0 0 8px; padding: 10px 12px; border: 1px solid var(--line); border-radius: 8px; background: var(--raised); color: var(--bad); font-size: 12px; }
  .actions { display: flex; justify-content: flex-end; gap: 8px; margin-top: 12px; }
</style>
