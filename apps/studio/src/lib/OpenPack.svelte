<script lang="ts">
  // Opening a packed project (`.btz`): it is unpacked into a project folder, which is then
  // opened as any project. The folder is a new one named after the archive, next to it, unless
  // another is chosen; a folder that holds files is written into only when that is ticked, and
  // then only the archive's files are replaced. The archive is verified before anything is
  // written.
  import { onMount } from "svelte";
  import ImportProgress from "./ImportProgress.svelte";
  import type { Backend, PackUnpacked } from "./backend.ts";

  let { api, archive, beforeOpen, onOpen, onClose }: {
    api: Backend;
    /** The `.btz` to open. */
    archive: string;
    /** Saves unsaved changes of the open project first; false stops. */
    beforeOpen: () => Promise<boolean>;
    /** Opens the unpacked project. */
    onOpen: (unpacked: PackUnpacked) => Promise<void>;
    onClose: () => void;
  } = $props();

  let folder = $state("");
  let inUse = $state(false);
  let replace = $state(false);
  let phase = $state<"ask" | "unpacking" | "failed">("ask");
  let error = $state("");

  async function locate(chosen?: string) {
    error = "";
    try {
      const target = await api.packUnpackTarget(archive, chosen);
      folder = target.folder;
      inUse = target.inUse;
      replace = false;
      if (phase === "failed") phase = "ask";
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
      phase = "failed";
    }
  }
  onMount(() => { void locate(); });

  async function choose() {
    const parent = folder.replace(/[\\/][^\\/]*$/, "");
    const picked = await api.pickFolder(parent || undefined, "Folder for the unpacked project");
    if (picked) await locate(picked);
  }

  async function unpack() {
    if (!folder || (inUse && !replace)) return;
    error = "";
    try {
      if (!(await beforeOpen())) { error = "The open project could not be saved, so nothing was unpacked."; phase = "failed"; return; }
      phase = "unpacking";
      const unpacked = await api.packUnpack(archive, folder, inUse && replace);
      await onOpen(unpacked);
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
      phase = "failed";
    }
  }

  function close() { if (phase !== "unpacking") onClose(); }
  const name = $derived(archive.split(/[\\/]/).pop() ?? archive);
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={close}>
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="sheet" role={phase === "failed" ? "alertdialog" : "dialog"} tabindex="-1" aria-labelledby="open-pack-title" aria-busy={phase === "unpacking"} onclick={(event) => event.stopPropagation()}>
    <h3 id="open-pack-title">Open packed project</h3>
    <p class="dim">Unpacks <code>{name}</code> into a project folder and opens it: its TypeScript sources and data files, without the source maps and metadata the pack added.</p>
    <div class="where">
      <span class="label">Unpack into</span>
      <span class="path" title={folder}>{folder || "…"}</span>
      <button onclick={choose} disabled={phase === "unpacking" || !folder}>Change…</button>
    </div>
    {#if inUse}
      <label class="check">
        <input type="checkbox" bind:checked={replace} disabled={phase === "unpacking"} />
        <span>
          Unpack into this folder anyway
          <span class="dim">It is not empty. The pack's files replace files of the same name there; its other files stay. Or choose another folder.</span>
        </span>
      </label>
    {/if}
    {#if error}<pre class="error">{error}</pre>{/if}
    {#if phase === "unpacking"}<ImportProgress update={["Unpacking project files", 0, 0]} />{/if}
    <div class="actions">
      <button onclick={onClose} disabled={phase === "unpacking"}>Cancel</button>
      <button class="primary" onclick={unpack} disabled={phase === "unpacking" || !folder || (inUse && !replace)}>{phase === "unpacking" ? "Unpacking…" : "Unpack and open"}</button>
    </div>
  </div>
</div>

<style>
  .backdrop { position: fixed; inset: 0; background: rgb(0 0 0 / 0.35); display: grid; place-items: center; z-index: 10; }
  .sheet { background: var(--panel); border: 1px solid var(--line); border-radius: 10px; padding: 16px 20px; width: min(520px, calc(100vw - 48px)); max-height: calc(100vh - 80px); overflow-y: auto; user-select: text; }
  h3 { margin: 0 0 10px; }
  p { margin: 0 0 10px; }
  code { overflow-wrap: anywhere; }
  .where { display: flex; align-items: center; gap: 8px; margin: 4px 0 10px; }
  .where .label { flex: none; }
  .where .path { flex: 1; min-width: 0; font-family: var(--mono, ui-monospace, monospace); font-size: 12px; overflow-wrap: anywhere; }
  .where button { flex: none; }
  .check { display: flex; gap: 8px; align-items: flex-start; margin: 4px 0 8px; cursor: pointer; }
  .check input { flex: none; margin-top: 3px; }
  .check > span { display: flex; flex-direction: column; gap: 2px; }
  .check .dim { font-size: 12px; }
  .error { white-space: pre-wrap; overflow-wrap: anywhere; margin: 0 0 8px; padding: 10px 12px; border: 1px solid var(--line); border-radius: 8px; background: var(--raised); color: var(--bad); font-size: 12px; }
  .actions { display: flex; justify-content: flex-end; gap: 8px; margin-top: 12px; }
</style>
