<script lang="ts">
  import { changeSamplerRewrite, insertSamplerRewrite, samplerRewriteRows } from "./typescript-plan";
  import SamplerRewriteDialog from "./SamplerRewriteDialog.svelte";
  import type { Sample } from "./backend";

  let { text, samples, onEdit, onClose }: {
    text: string; samples: (Sample | { flow: string })[]; onEdit: (next: string) => void; onClose: () => void;
  } = $props();
  const config = $derived.by(() => {
    try { return { rows: samplerRewriteRows(text), error: "" }; }
    catch (e) { return { rows: [], error: String(e) }; }
  });
  let editing = $state<{ index: number; source: string; pattern: string; replacement: string } | null>(null);
  let error = $state("");
  function save(pattern: string, replacement: string) {
    if (!editing) return;
    try {
      if (text !== editing.source) throw new Error("The project config changed. Reopen the rule to edit it.");
      const next = editing.index < 0 ? insertSamplerRewrite(text, pattern, replacement)
        : changeSamplerRewrite(text, editing.index, { pattern, replacement });
      onEdit(next);
      error = "";
    } catch (e) { error = String(e); }
    editing = null;
  }
  function open(dialog: HTMLDialogElement) { dialog.showModal(); }
</script>

<dialog use:open aria-labelledby="rewrite-settings-title" oncancel={onClose}>
  <h3 id="rewrite-settings-title">Sampler name rewrites</h3>
  {#each config.rows as rule, index}
    <div class="rule">
      {#if rule}
        <div><code>{rule.pattern}</code><br/><span>→ {rule.replacement}</span></div>
        <button onclick={() => editing = { index, source: text, pattern: rule.pattern, replacement: rule.replacement }}>Edit</button>
        <button onclick={() => onEdit(changeSamplerRewrite(text, index, null))}>Remove</button>
      {:else}<span>Computed rule · edit in Code</span>{/if}
    </div>
  {:else}{#if !config.error}<p>No sampler name rewrites in this project.</p>{/if}{/each}
  {#if config.error || error}<p role="alert">{config.error || error}</p>{/if}
  <footer>
    <button disabled={!!config.error} onclick={() => editing = { index: -1, source: text, pattern: "", replacement: "" }}>Add rewrite…</button>
    <button onclick={onClose}>Done</button>
  </footer>
</dialog>
{#if editing}
  <SamplerRewriteDialog {samples} initial={editing} onClose={() => editing = null} onAdd={save} />
{/if}
<style>
  dialog { width: min(700px, 90vw); max-height: 80vh; background: var(--panel); color: var(--text); border: 1px solid var(--line); border-radius: 8px; }
  dialog::backdrop { background: #0006; }
  .rule { display: flex; gap: 8px; align-items: center; padding: 8px 0; border-top: 1px solid var(--line); }
  .rule div { flex: 1; overflow-wrap: anywhere; min-width: 0; }
  .rule span { color: var(--dim); }
  footer { display: flex; justify-content: space-between; margin-top: 16px; }
</style>
