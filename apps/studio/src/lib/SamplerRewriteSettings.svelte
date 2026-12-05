<script lang="ts">
  import { changeSamplerRewrite, insertSamplerRewrite, samplerRewriteRows } from "./typescript-plan";
  import SamplerRewriteDialog from "./SamplerRewriteDialog.svelte";
  import type { Sample } from "./backend";

  let { text, samples, onEdit }: {
    text: string; samples: (Sample | { flow: string })[]; onEdit: (next: string) => void;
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
</script>

<section aria-label="Sampler name rewrites" class="rewrites">
  <span class="label">Sampler name rewrites</span>
  <div class="controls">
  {#each config.rows as rule, index}
    <div class="rule">
      {#if rule}
        <div><code>{rule.pattern}</code><br/><span>→ {rule.replacement}</span></div>
        <button onclick={() => editing = { index, source: text, pattern: rule.pattern, replacement: rule.replacement }}>Edit</button>
        <button onclick={() => onEdit(changeSamplerRewrite(text, index, null))}>Remove</button>
      {:else}<span>Computed rule · edit in Code</span>{/if}
    </div>
  {/each}
  {#if config.error || error}<p role="alert">{config.error || error}</p>{/if}

    <button disabled={!!config.error} onclick={() => editing = { index: -1, source: text, pattern: "", replacement: "" }}>Add rewrite…</button>
    <p class="hint">Groups request names in load results across the project.</p>
  </div>
</section>
{#if editing}
  <SamplerRewriteDialog {samples} initial={editing} onClose={() => editing = null} onAdd={save} />
{/if}
<style>
  .rewrites { display: grid; grid-template-columns: minmax(110px, 190px) minmax(0, 1fr); gap: 4px 12px; align-items: start; margin: 7px 0; font-size: 12px; }
  .label { padding-top: 6px; color: var(--dim); }
  .controls { min-width: 0; }
  .hint { margin: 4px 0; color: var(--dim); }
  .rule { display: flex; gap: 8px; align-items: center; padding: 8px 0; border-top: 1px solid var(--line); }
  .rule div { flex: 1; overflow-wrap: anywhere; min-width: 0; }
  .rule span { color: var(--dim); }
</style>
