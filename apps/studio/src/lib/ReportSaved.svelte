<script lang="ts">
  // After an HTML report was exported: where it is, and to open it or its folder.
  import type { Backend } from "./backend";

  let { api, file, onClose }: { api: Pick<Backend, "openReport">; file: string; onClose: () => void } = $props();
  const cut = $derived(Math.max(file.lastIndexOf("/"), file.lastIndexOf("\\")));
  let problem = $state("");

  async function open(folder: boolean) {
    problem = "";
    try { await api.openReport(file, folder); onClose(); }
    catch (error) { problem = String(error); }
  }
  function show(dialog: HTMLDialogElement) { dialog.showModal(); }
</script>

<dialog use:show aria-labelledby="report-saved-title" oncancel={e => { e.preventDefault(); onClose(); }}>
  <h3 id="report-saved-title">HTML report saved</h3>
  <p class="name">{file.slice(cut + 1)}</p>
  <p>{file.slice(0, cut)}</p>
  {#if problem}<p class="bad" role="alert">{problem}</p>{/if}
  <div class="actions">
    <button type="button" onclick={onClose}>Done</button>
    <button type="button" onclick={() => void open(true)}>Open folder</button>
    <!-- svelte-ignore a11y_autofocus (Return opens the report, as in a system dialog) -->
    <button type="button" class="primary" autofocus onclick={() => void open(false)}>Open report</button>
  </div>
</dialog>

<style>
  dialog { width: min(440px, 90vw); box-sizing: border-box; padding: 16px 18px 14px; background: var(--panel); color: var(--text); border: 1px solid var(--line); border-radius: 10px; }
  dialog::backdrop { background: #0006; }
  h3 { margin: 0 0 10px; font-size: 14px; font-weight: 600; }
  p { margin: 0 0 4px; color: var(--dim); font-size: 12.5px; line-height: 1.45; overflow-wrap: anywhere; user-select: text; }
  .name { color: var(--text); }
  .bad { margin-top: 8px; color: var(--bad); }
  .actions { display: flex; flex-wrap: wrap; justify-content: flex-end; gap: 8px; margin-top: 16px; }
</style>
