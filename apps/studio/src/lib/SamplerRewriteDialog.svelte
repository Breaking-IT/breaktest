<script lang="ts">
  import { untrack } from "svelte";
  let { name, onAdd, onClose }: {
    name: string;
    onAdd: (pattern: string, replacement: string) => void;
    onClose: () => void;
  } = $props();
  // Start with the selected name. Numeric path segments or filenames are a common grouping.
  function suggest(value: string) {
    const escape = (part: string) => part.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    const parts = value.split(/(?<=\/)(\d+)(?=[/.]|$)/);
    return {
      pattern: "^" + parts.map((p, i) => i % 2 ? "[0-9]+" : escape(p)).join("") + "$",
      replacement: parts.map((p, i) => i % 2 ? "{id}" : p).join(""),
    };
  }
  let rule = $state(untrack(() => suggest(name)));
  function open(dialog: HTMLDialogElement) { dialog.showModal(); }
</script>

<dialog use:open aria-labelledby="rewrite-title" oncancel={onClose}>
  <form onsubmit={(e) => { e.preventDefault(); onAdd(rule.pattern, rule.replacement); }}>
    <h3 id="rewrite-title">Add sampler name rewrite</h3>
    <p>Request sample</p><code>{name}</code>
    <label>Match (regular expression)<input required bind:value={rule.pattern} spellcheck="false" /></label>
    <label>Replace matches with<input required bind:value={rule.replacement} spellcheck="false" /></label>
    <p>This project rule applies to request names in load runs.</p>
    <footer><button type="button" onclick={onClose}>Cancel</button><button class="primary" disabled={!rule.pattern || !rule.replacement.trim()}>Add rule</button></footer>
  </form>
</dialog>

<style>
  dialog { width: min(520px, 90vw); background: var(--panel); color: var(--text); border: 1px solid var(--line); border-radius: 8px; }
  dialog::backdrop { background: #0006; }
  label { display: grid; gap: 4px; margin-top: 12px; }
  input, code { font-family: monospace; }
  code { overflow-wrap: anywhere; }
  p { color: var(--dim); }
  footer { display: flex; justify-content: flex-end; gap: 8px; }
</style>
