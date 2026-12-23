<script lang="ts">
  import DiffView from "./DiffView.svelte";
  import { diffLines } from "./recorded";
  import { combine, type SaveConflict, type SaveDecision } from "./disk-sync";
  import { withLf } from "./text-change";

  let { conflict, answer }: { conflict: SaveConflict; answer: (choice: SaveDecision) => void } = $props();
  const disk = $derived(withLf(conflict.disk));
  const lines = $derived(diffLines(disk.split("\n"), withLf(conflict.text).split("\n")));
  const proposal = $derived(combine(conflict, conflict.disk));
  let combined = $state<string | null>(null);
  function open(dialog: HTMLDialogElement) { dialog.showModal(); }
</script>

<dialog use:open aria-labelledby="conflict-title" oncancel={(event) => { event.preventDefault(); answer(null); }}>
  <h3 id="conflict-title">Review changes to {conflict.name}</h3>
  <p>Chat or another editor changed this file. Cancel keeps both versions and stops the save.</p>
  <div class="comparison">
    <DiffView {lines} left="On disk" right="Unsaved in Studio" label="File changes" />
  </div>
  {#if combined !== null}
    <p>{proposal === null ? "The edits overlap. Start with the disk version and add the Studio edits you want." : "Review the combined edits before saving."}</p>
    <textarea aria-label="Combined file" spellcheck="false" bind:value={combined}></textarea>
  {:else}
    <p>Choose <strong>Use disk version</strong> to discard unsaved Studio edits or <strong>Replace on disk</strong> to overwrite the file with the Studio version.</p>
  {/if}
  <div class="actions">
    <button onclick={() => answer(null)}>Cancel</button>
    {#if combined === null}
      <button class="danger" onclick={() => answer("editor")}>Replace on disk</button>
      <button onclick={() => combined = proposal ?? disk}>Combine edits…</button>
      <button class="primary" onclick={() => answer("disk")}>Use disk version</button>
    {:else}
      <button onclick={() => combined = null}>Back</button>
      <button class="primary" disabled={combined === disk} onclick={() => answer({ combined: combined! })}>Save combined file</button>
    {/if}
  </div>
</dialog>

<style>
  dialog { width:min(940px,92vw); max-height:90vh; box-sizing:border-box; background:var(--panel); color:var(--text); border:1px solid var(--line); border-radius:10px; padding:18px; }
  dialog[open] { display:flex; flex-direction:column; gap:12px; }
  dialog::backdrop { background:#0007; }
  h3,p { margin:0; overflow-wrap:anywhere; }
  p { color:var(--dim); }
  .comparison { overflow:auto; min-height:80px; }
  textarea { min-height:24vh; padding:10px; background:var(--bg); color:var(--text); font:12px/1.5 var(--mono); white-space:pre; }
  .actions { display:flex; flex-wrap:wrap; gap:8px; justify-content:flex-end; }
  .danger { color:var(--bad); }
</style>
