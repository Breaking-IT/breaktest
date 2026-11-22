<script lang="ts">
  // Flags: a pattern per flag, and every element of the plan explorer that matches it gets
  // the flag's colour. Nothing in the plan changes and nothing is saved.
  import Dropdown from "./Dropdown.svelte";
  import { newFlag, isRecordedField, flagSources as sources, type FlagSet } from "./plan-flags";

  let { sets = $bindable(), results, selectedKey, manual, onStep, onClearManual, onRemoveFlagged, count, searching, onClose }: {
    sets: FlagSet[];
    results: Record<number, { keys: string[]; error?: string }>;
    selectedKey: string | null;
    manual: number;
    count: number;
    searching: boolean;
    onRemoveFlagged: () => void;
    onStep: (keys: string[], delta: 1 | -1) => void;
    onClearManual: () => void;
    onClose: () => void;
  } = $props();

  const ruleTypes = [["assertions", "Requests with assertions"], ["extractors", "Requests with extractors"]];
  const groups = [
    {label:"Script", items:sources.filter(([key]) => !isRecordedField(key))},
    {label:"Recording", items:sources.filter(([key]) => isRecordedField(key))},
  ];
  function update(id: number, change: Partial<FlagSet>) { sets = sets.map((s) => (s.id === id ? { ...s, ...change } : s)); }
  function add() {
    const next = newFlag(sets);
    sets = [...sets, next];
    queueMicrotask(() => document.querySelector<HTMLInputElement>(`[data-flag-input="${next.id}"]`)?.focus());
  }
  function focusFirst(node: HTMLElement) { node.querySelector<HTMLInputElement>("input")?.focus(); }
  function keys(event: KeyboardEvent, set: FlagSet) {
    const found = results[set.id]?.keys ?? [];
    if (event.key === "Enter") { event.preventDefault(); if (!searching && found.length) onStep(found, event.shiftKey ? -1 : 1); }
    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); onClose(); }
  }
</script>

<section class="flags" aria-label="Flags" use:focusFirst>
  {#each sets as set (set.id)}
    {@const found = results[set.id]?.keys ?? []}
    {@const at = selectedKey ? found.indexOf(selectedKey) : -1}
    <div class="set">
      <div class="toolbar">
        <span>Flag by</span>
        <Dropdown aria-label="What the flag matches" value={set.mode} options={[{value:"names",label:"Text"},{value:"types",label:"Element type"}]} onchange={v=>{if(v!==set.mode) update(set.id,{mode:v as FlagSet["mode"],query:""});}} />
        <button class="ghost remove" aria-label="Remove this flag" title="Remove this flag" onclick={() => (sets = sets.filter(s => s.id !== set.id))}>×</button>
      </div>
      {#if set.mode === "types"}
        <fieldset class="choices" aria-label="Element types">
          {#each ruleTypes as [key,label]}
            {@const selected = set.query.split(",").filter(Boolean)}
            <label><input type="checkbox" checked={selected.includes(key)} onchange={e=>update(set.id,{query:(e.currentTarget.checked ? [...selected,key] : selected.filter(k=>k!==key)).join(",")})}/> {label}</label>
          {/each}
        </fieldset>
      {:else}
        <label class="pattern">Find
          <input data-flag-input={set.id} aria-label="Pattern to flag" placeholder="Pattern to match…" spellcheck="false" value={set.query} oninput={e=>update(set.id,{query:e.currentTarget.value})} onkeydown={e=>keys(e,set)} />
        </label>
        <div class="options">
          <label><input type="checkbox" checked={set.caseSensitive} onchange={e=>update(set.id,{caseSensitive:e.currentTarget.checked})}/> Match case</label>
          <label><input type="checkbox" checked={set.wholeWord} onchange={e=>update(set.id,{wholeWord:e.currentTarget.checked})}/> Whole word</label>
          <label><input type="checkbox" checked={set.regex} onchange={e=>update(set.id,{regex:e.currentTarget.checked})}/> Regex</label>
        </div>
        <details><summary>Sources <span class="dim">({set.sources.length} of {sources.length})</span></summary>
          <div class="sources">
            {#each groups as group}
              <fieldset><legend>{group.label}</legend>
                {#each group.items as [key,label]}
                  <label><input type="checkbox" checked={set.sources.includes(key)} onchange={e=>update(set.id,{sources:e.currentTarget.checked ? [...set.sources,key] : set.sources.filter(s=>s!==key)})}/> {label}</label>
                {/each}
              </fieldset>
            {/each}
          </div>
          <div class="source-actions">
            <button class="ghost" onclick={()=>update(set.id,{sources:sources.map(([key])=>key)})}>Select all</button>
            <button class="ghost" onclick={()=>update(set.id,{sources:[]})}>Clear selection</button>
          </div>
        </details>
        {#if !set.sources.length}<small role="status">Select a source to flag matching elements.</small>{/if}
      {/if}
      {#if set.query}
        <div class="navigation"><span aria-live="polite">{searching ? "Searching…" : (at >= 0 ? (at+1)+" of " : "") + found.length + (found.length === 1 ? " match" : " matches")}</span>
          <button disabled={!found.length || searching} aria-label="Previous flagged element" onclick={()=>onStep(found,-1)}>Previous</button>
          <button disabled={!found.length || searching} aria-label="Next flagged element" onclick={()=>onStep(found,1)}>Next</button>
        </div>
      {/if}
      {#if results[set.id]?.error}<p class="error" role="alert">{results[set.id].error}</p>{/if}
    </div>
  {/each}
  <div class="line foot">
    <button class="ghost add" onclick={add}>+ Add flag</button>
    {#if manual}<button class="ghost" onclick={onClearManual} title="Flags set from the explorer's menu">Clear {manual} hand flag{manual === 1 ? "" : "s"}</button>{/if}
    {#if manual || sets.some((s) => s.query)}<button class="ghost clear" onclick={() => {sets = [newFlag([])]; onClearManual();}}>Clear all flags</button>{/if}
    {#if count}<button disabled={searching} onclick={onRemoveFlagged}>Remove flagged elements ({count})…</button>{/if}
  </div>
</section>

<style>
  .flags, .set { display:grid; gap:12px; min-width:0; }
  .set { padding:14px; border:1px solid var(--line); border-radius:6px; }
  .toolbar, .options, .navigation, .foot, .source-actions {display:flex; align-items:center; flex-wrap:wrap; gap:8px}
  .toolbar > span, .pattern, legend {font-weight:600}
  .remove, .clear {margin-left:auto}
  .pattern {display:grid; gap:6px}
  .pattern input {width:100%; box-sizing:border-box; min-width:0; font:inherit; font-family:var(--mono)}
  .options {gap:8px 18px}
  label:has(input[type=checkbox]) {display:flex;align-items:center;gap:7px;line-height:1.45}
  input[type=checkbox] {margin:0;flex:none}
  details, .navigation {border-top:1px solid var(--line);padding-top:10px}
  summary {cursor:pointer;font-weight:600}
  summary span {font-weight:400}
  .sources, .choices {display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,180px),1fr));gap:12px}
  .sources {margin-top:12px}
  fieldset {border:0;min-width:0;padding:0;margin:0}
  legend {padding:0;margin-bottom:6px;color:var(--dim)}
  .sources label + label {margin-top:6px}
  .source-actions {margin-top:12px}
  .source-actions button, .add {color:var(--accent)}
  .navigation span {margin-right:auto;color:var(--dim);font-variant-numeric:tabular-nums}
  .error {margin:0;color:var(--bad)}
</style>
