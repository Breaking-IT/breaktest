<script lang="ts">
  import { untrack } from "svelte";
  import { suggestSamplerRewrite } from "./sampler-rewrite";
  import { invoke, isTauri } from "@tauri-apps/api/core";
  import type { Sample } from "./backend";
  let { name = "", initial, samples, onAdd, onClose }: {
    name?: string;
    initial?: { index: number; pattern: string; replacement: string };
    samples: (Sample | { flow: string })[];
    onAdd: (pattern: string, replacement: string) => void;
    onClose: () => void;
  } = $props();
  let rule = $state(untrack(() => initial ? { pattern: initial.pattern, replacement: initial.replacement } : suggestSamplerRewrite(name)));
  const names = $derived(samples.flatMap(row => !("flow" in row) && row.kind === "request" ? [row.name] : []));
  let count = $state<number | null>(null);
  let error = $state("");
  $effect(() => {
    const pattern = rule.pattern, requests = names;
    let active = true;
    count = null;
    error = "";
    if (!pattern) return;
    const timer = setTimeout(async () => {
      try {
        let matches: number;
        if (isTauri()) {
          matches = await invoke<number>("sampler_match_count", { pattern, names: requests });
        } else {
          const regex = new RegExp(pattern, "u");
          matches = requests.filter(name => regex.test(name)).length;
        }
        if (active) count = matches;
      } catch (reason) {
        if (active) error = String(reason);
      }
    }, 100);
    return () => { active = false; clearTimeout(timer); };
  });
  function open(dialog: HTMLDialogElement) { dialog.showModal(); }
</script>

<dialog use:open aria-labelledby="rewrite-title" oncancel={onClose}>
  <form onsubmit={(e) => { e.preventDefault(); onAdd(rule.pattern, rule.replacement); }}>
    <h3 id="rewrite-title">{initial && initial.index >= 0 ? "Edit" : "Add"} sampler name rewrite</h3>
    {#if name}<p>Request sample</p><code>{name}</code>{/if}
    <label>Match (regular expression)<input required bind:value={rule.pattern} spellcheck="false" /></label>
    <div class="matches" class:invalid={!!error} aria-live="polite">
      {#if error}{error}{:else if !rule.pattern}Enter a pattern to count matches.{:else if count === null}Counting matches…{:else}<strong>{count} of {names.length}</strong> requests match in this validation run.{/if}
    </div>
    <label>Replace matches with<input required bind:value={rule.replacement} spellcheck="false" /></label>
    <p>This project rule applies to request names in load runs.</p>
    <footer><button type="button" onclick={onClose}>Cancel</button><button class="primary" disabled={count === null || !rule.replacement.trim()}>{initial && initial.index >= 0 ? "Save rule" : "Add rule"}</button></footer>
  </form>
</dialog>

<style>
  dialog { width: min(520px, 90vw); background: var(--panel); color: var(--text); border: 1px solid var(--line); border-radius: 8px; }
  dialog::backdrop { background: #0006; }
  label { display: grid; gap: 4px; margin-top: 12px; }
  input, code { font-family: monospace; }
  code { overflow-wrap: anywhere; }
  p { color: var(--dim); }
  .matches { color: var(--dim); margin-top: 6px; font-size: 0.9em; white-space: pre-wrap; overflow-wrap: anywhere; }
  .matches strong { color: var(--text); }
  .matches.invalid { color: var(--bad); }
  footer { display: flex; justify-content: flex-end; gap: 8px; }
</style>
