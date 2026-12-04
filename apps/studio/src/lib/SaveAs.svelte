<script lang="ts">
  // File › Save As…: saves the open project into another folder and continues there. Every
  // file goes along, with the unsaved changes in place of the files they belong to; the folder
  // the project is in stays as it is on disk. The saved runs go along when that is ticked. A
  // folder that holds files is never written into: the project then gets a folder of its own
  // inside it. The copy is moved into place when it is complete, so a failure leaves nothing.
  import { onMount } from "svelte";
  import type { Backend } from "./backend.ts";
  import { parentFolder, resultsLabel, resultsSummary, sizeLabel, type ProjectSavedAs, type ResultsSummary } from "./save-as.ts";

  let { api, plan, folder, buffers, onSaved, onClose }: {
    api: Backend;
    /** The project's breaktest.config.ts. */
    plan: string;
    /** The folder the project is in. */
    folder: string;
    /** The unsaved text by file path, as it is when the copy starts. */
    buffers: () => Record<string, string>;
    /** Continues in the saved project; `includedResults` is whether its runs were asked for. */
    onSaved: (saved: ProjectSavedAs, includedResults: boolean) => Promise<void>;
    onClose: () => void;
  } = $props();

  let includeResults = $state(true);
  let results = $state<ResultsSummary | null>(null);
  let target = $state<{ folder: string; nested: boolean } | null>(null);
  let phase = $state<"ask" | "saving" | "failed">("ask");
  let error = $state("");
  let progress = $state<{ copied: number; total: number } | null>(null);

  const unsaved = $derived(Object.keys(buffers()).length);

  onMount(async () => {
    try { results = resultsSummary(await api.history(plan, true)); }
    catch { results = { runs: 0, bytes: null }; }
  });

  async function choose() {
    const picked = await api.pickFolder(parentFolder(target?.folder ?? folder) || undefined, "Folder to save the project in");
    if (!picked) return;
    error = "";
    try {
      target = await api.saveAsTarget(plan, picked);
      phase = "ask";
    } catch (e) {
      target = null;
      error = e instanceof Error ? e.message : String(e);
      phase = "failed";
    }
  }

  async function save() {
    if (!target) return;
    error = "";
    progress = null;
    phase = "saving";
    const withResults = includeResults && !!results?.runs;
    try {
      const saved = await api.saveAs(plan, target.folder, buffers(), withResults, (copied, total) => (progress = { copied, total }));
      await onSaved(saved, withResults);
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
      phase = "failed";
    }
  }

  function close() { if (phase !== "saving") onClose(); }
</script>

<svelte:window onkeydown={(event) => { if (event.key === "Escape") { event.preventDefault(); close(); } }} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={close}>
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="sheet" role={phase === "failed" ? "alertdialog" : "dialog"} tabindex="-1" aria-labelledby="save-as-title" aria-busy={phase === "saving"} onclick={(event) => event.stopPropagation()}>
    <h3 id="save-as-title">Save As</h3>
    <p class="dim">Saves the project into another folder and continues there: every file{unsaved ? `, with the unsaved changes of ${unsaved} file${unsaved === 1 ? "" : "s"}` : ""}. The folder it is in now stays as it is on disk.</p>
    <label class="check" class:off={!results?.runs}>
      <input type="checkbox" checked={includeResults && !!results?.runs} onchange={(event) => (includeResults = event.currentTarget.checked)} disabled={phase === "saving" || !results?.runs} />
      <span>
        Include results
        <span class="dim">
          {#if results === null}Looking for saved runs…
          {:else if results.runs}{resultsLabel(results)}. Left out, they stay in the current folder and the saved project starts without runs.
          {:else}The project has no saved runs.{/if}
        </span>
      </span>
    </label>
    <div class="where">
      <span class="label">Save into</span>
      <span class="path" class:dim={!target} title={target?.folder}>{target?.folder ?? "No folder chosen"}</span>
      <button onclick={choose} disabled={phase === "saving"}>{target ? "Change…" : "Choose…"}</button>
    </div>
    {#if target?.nested}<p class="dim note">The chosen folder holds files, so the project gets a folder of its own inside it.</p>{/if}
    {#if phase === "saving"}
      <div class="progress" role="status">
        <progress value={progress?.total ? progress.copied : undefined} max={progress?.total || undefined} aria-label="Copying the project"></progress>
        <span class="dim">{progress?.total ? `${sizeLabel(progress.copied)} of ${sizeLabel(progress.total)}` : "Copying…"}</span>
      </div>
    {/if}
    {#if error}<pre class="error">{error}</pre>{/if}
    <div class="actions">
      <button onclick={onClose} disabled={phase === "saving"}>Cancel</button>
      <button class="primary" onclick={save} disabled={phase === "saving" || !target}>{phase === "saving" ? "Saving…" : "Save"}</button>
    </div>
  </div>
</div>

<style>
  .backdrop { position: fixed; inset: 0; background: rgb(0 0 0 / 0.35); display: grid; place-items: center; z-index: 10; }
  .sheet { background: var(--panel); border: 1px solid var(--line); border-radius: 10px; padding: 16px 20px; width: min(520px, calc(100vw - 48px)); max-height: calc(100vh - 80px); overflow-y: auto; user-select: text; }
  h3 { margin: 0 0 10px; }
  p { margin: 0 0 10px; }
  .where { display: flex; align-items: center; gap: 8px; margin: 8px 0 10px; }
  .where .label { flex: none; }
  .where .path { flex: 1; min-width: 0; font-family: var(--mono, ui-monospace, monospace); font-size: 12px; overflow-wrap: anywhere; }
  .where button { flex: none; }
  .note { font-size: 12px; }
  .check { display: flex; gap: 8px; align-items: flex-start; margin: 4px 0 8px; cursor: pointer; }
  .check.off { cursor: default; }
  .check input { flex: none; margin-top: 3px; }
  .check > span { display: flex; flex-direction: column; gap: 2px; }
  .check .dim { font-size: 12px; }
  .progress { display: flex; align-items: center; gap: 10px; margin: 0 0 10px; font-size: 12px; }
  .progress progress { flex: 1; min-width: 0; height: 6px; accent-color: var(--accent); }
  .progress span { flex: none; font-variant-numeric: tabular-nums; }
  .error { white-space: pre-wrap; overflow-wrap: anywhere; margin: 0 0 8px; padding: 10px 12px; border: 1px solid var(--line); border-radius: 8px; background: var(--raised); color: var(--bad); font-size: 12px; }
  .actions { display: flex; justify-content: flex-end; gap: 8px; margin-top: 12px; }
</style>
