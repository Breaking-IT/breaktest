<script lang="ts">
  import { onMount, tick } from "svelte";
  import type { OutlineNode } from "./backend";
  import { tsLiteralMatches, tsUseVariable, variableReference, type TextRange } from "./literal-use";

  let { text, source, name, initial, index, onApply, onClose }: {
    text: string; source: OutlineNode; name: string; initial: string; index?: number;
    onApply: (before: string, after: string) => Promise<void>;
    onClose: (selection?: TextRange) => void;
  } = $props();

  let dialog: HTMLDialogElement;
  let matcher = $state("");
  let at = $state(0);
  let busy = $state(false);
  let error = $state("");
  let lastChange: TextRange | undefined;
  const matches = $derived(tsLiteralMatches(text, source, matcher));
  const current = $derived(matches[at]);
  const ref = $derived(variableReference(name, index));
  onMount(() => { matcher = initial; dialog.showModal(); });

  async function replace(all: boolean) {
    if (busy || !current) return;
    busy = true;
    error = "";
    try {
      const before = text;
      const edit = tsUseVariable(before, before, source, matcher, name, index, all ? undefined : at);
      if (!edit.selection) return;
      await onApply(before, edit.text);
      lastChange = edit.selection;
      await tick();
      if (all || !matches.length) onClose(lastChange);
      else at = Math.min(at, matches.length - 1);
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally { busy = false; }
  }
</script>

<dialog bind:this={dialog} aria-labelledby="extract-review-title" oncancel={e => { e.preventDefault(); if (!busy) onClose(lastChange); }}>
  <header><h3 id="extract-review-title">Search and replace in later samplers</h3>
    <button class="ghost" aria-label="Close match review" disabled={busy} onclick={() => onClose(lastChange)}>×</button>
  </header>
  <label>Find <input class="mono" value={matcher} oninput={e => { matcher = e.currentTarget.value; at = 0; error = ""; }} disabled={busy}/></label>
  <p>Replace with <code>{ref}</code></p>
  {#if current}
    <div class="match">
      <strong>{current.label}</strong><span class="dim">Line {current.line} · Match {at + 1} of {matches.length}</span>
    </div>
    <pre><code>{current.before}<mark>{matcher}</mark>{current.after}</code></pre>
    <div class="actions">
      <button disabled={busy || at === 0} onclick={() => at--}>Previous</button>
      <button disabled={busy || at + 1 >= matches.length} onclick={() => at++}>Next</button>
      <button disabled={busy} onclick={() => onClose(current)}>Go to match</button>
    </div>
  {:else}<p class="dim" role="status">{matcher ? "No matches in later samplers." : "Enter a value to find in later samplers."}</p>{/if}
  {#if error}<p role="alert">{error}</p>{/if}
  <footer>
    <button disabled={busy} onclick={() => onClose(lastChange)}>Done</button>
    <button disabled={busy || !current} onclick={() => replace(false)}>Replace this match</button>
    <button class="primary" disabled={busy || !current} onclick={() => replace(true)}>Replace all{matches.length ? ` (${matches.length})` : ""}</button>
  </footer>
</dialog>

<style>
  dialog { width: min(540px, 85vw); padding: 18px; border: 1px solid var(--line); border-radius: 8px; background: var(--panel); color: var(--text); }
  dialog::backdrop { background: #0006; }
  header, label, footer, .actions, .match { display: flex; align-items: center; gap: 8px; }
  header, .match { justify-content: space-between; }
  h3 { margin: 0; }
  label { margin-top: 18px; }
  input { flex: 1; min-width: 0; }
  .match { margin-top: 18px; }
  pre { white-space: pre-wrap; overflow-wrap: anywhere; max-height: 28vh; overflow: auto; background: var(--bg); padding: 10px; }
  mark { background: var(--accent); color: var(--bg); }
  footer { justify-content: flex-end; margin-top: 18px; }
</style>
