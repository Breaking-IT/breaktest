<script lang="ts">
  // Flags: a pattern per flag, and every element of the plan explorer that matches it gets
  // the flag's colour. Nothing in the plan changes and nothing is saved.
  import Dropdown from "./Dropdown.svelte";
  import { newFlag, flagColor, FLAG_COLORS, recordedFields, type FlagSource, type FlagSet } from "./plan-flags";

  let { sets = $bindable(), results, selectedKey, kinds, manual, onStep, onClearManual, onRemoveFlagged, count, onClose }: {
    sets: FlagSet[];
    results: Record<number, { keys: string[]; error?: string }>;
    selectedKey: string | null;
    kinds: string[];
    manual: number;
    count: number;
    onRemoveFlagged: () => void;
    onStep: (keys: string[], delta: 1 | -1) => void;
    onClearManual: () => void;
    onClose: () => void;
  } = $props();

  const sources: [FlagSource,string][] = [
    ["names","Element names"], ["urls","Request URLs"], ["headers","Header values"],
    ["parameters","Query parameter values"], ["bodies","Request bodies"], ["all","Source text"], ...Object.entries(recordedFields) as [FlagSource,string][],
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
    if (event.key === "Enter") { event.preventDefault(); onStep(found, event.shiftKey ? -1 : 1); }
    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); onClose(); }
  }
</script>

<section class="flags" aria-label="Flags" use:focusFirst>
  <header>
    <strong>Flags</strong><span class="dim">highlight only · not saved</span>
    <button class="ghost close" aria-label="Close flags" title="Close; the flags stay until cleared" onclick={onClose}>✕</button>
  </header>
  {#each sets as set (set.id)}
    {@const found = results[set.id]?.keys ?? []}
    {@const at = selectedKey ? found.indexOf(selectedKey) : -1}
    <div class="set" style:--flag={flagColor(set.color)}>
      <div class="line">
        <Dropdown aria-label="Flag colour" value={set.color} onchange={color=>update(set.id,{color})} options={FLAG_COLORS.map(color=>({value:color,label:color}))} />
        {#if set.mode === "types"}
          <fieldset><legend>Element types</legend>
            {#each kinds as kind}
              {@const selected = set.query.split(",").filter(Boolean)}
              <label><input type="checkbox" checked={selected.includes(kind)} onchange={e=>update(set.id,{query:(e.currentTarget.checked ? [...selected,kind] : selected.filter(k=>k!==kind)).join(",")})}/> {kind}</label>
            {/each}
          </fieldset>
        {:else}
          <input data-flag-input={set.id} aria-label="Pattern to flag" placeholder="Pattern to match…" spellcheck="false" value={set.query} oninput={(e) => update(set.id, { query: e.currentTarget.value })} onkeydown={(e) => keys(e, set)} />
        {/if}
        <button class="ghost icon" aria-label="Remove this flag" title="Remove this flag" onclick={() => (sets = sets.filter((s) => s.id !== set.id))}>✕</button>
      </div>
      <div class="line">
        <Dropdown aria-label="What the flag matches" value={set.mode} unset={set.mode === "names"} options={[{value:"names",label:"Text"},{value:"types",label:"Element type"}]} onchange={(v) => update(set.id, { mode: v as FlagSet["mode"], query: v === "types" || set.mode === "types" ? "" : set.query })} />
        {#if set.mode !== "types"}
          <button class="toggle" aria-pressed={set.caseSensitive} title="Match case" onclick={() => update(set.id, { caseSensitive: !set.caseSensitive })}>Aa</button>
          <button class="toggle word" aria-pressed={set.wholeWord} title="Whole word" onclick={() => update(set.id, { wholeWord: !set.wholeWord })}>ab</button>
          <button class="toggle" aria-pressed={set.regex} title="Regular expression" onclick={() => update(set.id, { regex: !set.regex })}>.*</button>
        {/if}
        <span class="count" aria-live="polite">{results[set.id]?.error ? "" : set.query ? `${at >= 0 ? `${at + 1} / ` : ""}${found.length}` : ""}</span>
        <button class="ghost icon" disabled={!found.length} aria-label="Previous flagged element" title="Previous (Shift+Enter)" onclick={() => onStep(found, -1)}>‹</button>
        <button class="ghost icon" disabled={!found.length} aria-label="Next flagged element" title="Next (Enter)" onclick={() => onStep(found, 1)}>›</button>
      </div>
      {#if set.mode !== "types"}
        <details><summary>Sources ({set.sources.length})</summary>
          <fieldset><legend>Match any selected source</legend>
            {#each sources as [key,label]}
              <label><input type="checkbox" checked={set.sources.includes(key)} onchange={e => update(set.id, {sources:e.currentTarget.checked ? [...set.sources,key] : set.sources.filter(s=>s!==key)})}/> {label}</label>
            {/each}
            <button onclick={() => update(set.id,{sources:sources.map(([key])=>key)})}>Select all</button>
            <button onclick={() => update(set.id,{sources:[]})}>Clear selection</button>
          </fieldset>
        </details>
        {#if !set.sources.length}<small role="status">Select a source to flag matching elements.</small>{/if}
      {/if}
      {#if results[set.id]?.error}<p class="error" role="alert">{results[set.id].error}</p>{/if}
    </div>
  {/each}
  <div class="line foot">
    <button class="ghost add" onclick={add}>+ Add flag</button>
    {#if manual}<button class="ghost" onclick={onClearManual} title="Flags set from the explorer's menu">Clear {manual} hand flag{manual === 1 ? "" : "s"}</button>{/if}
    {#if manual || sets.some((s) => s.query)}<button class="ghost clear" onclick={() => {sets = [newFlag([])]; onClearManual();}}>Clear all flags</button>{/if}
    {#if count}<button onclick={onRemoveFlagged}>Remove flagged elements ({count})…</button>{/if}
  </div>
</section>

<style>
  .flags { padding: 0 0 8px; background: var(--panel); border-bottom: 1px solid var(--line); display: flex; flex-direction: column; gap: 6px; font-size: 12px; }
  header { display: flex; align-items: baseline; gap: 6px; }
  header .dim { font-size: 10px; }
  .close { margin-left: auto; padding: 0 5px; }
  .set { display: flex; flex-direction: column; gap: 8px; padding: 10px; border: 1px solid var(--line); border-left: 3px solid var(--flag); border-radius: 6px; }
  .line { display: flex; align-items: center; gap: 3px; min-width: 0; }

  .line input { flex: 1; min-width: 0; padding: 3px 6px; font: 12px var(--mono); }
  .line :global(.dropdown) { font-size: 11px; padding: 2px 5px; }
  fieldset { display:flex; flex:1; flex-wrap:wrap; gap:5px 12px; border:1px solid var(--line); border-radius:5px; }
  fieldset label { display:inline-flex; align-items:center; gap:4px; }
  fieldset input { flex:none; }

  .icon { padding: 0 6px; flex: none; }
  .toggle { padding: 0 4px; font: 10.5px var(--mono); border-color: transparent; background: transparent; color: var(--dim); }
  .toggle.word { text-decoration: underline; }
  .toggle[aria-pressed="true"] { background: var(--select); border-color: var(--accent); color: var(--text); }
  .count { margin-left: auto; color: var(--dim); font-size: 11px; font-variant-numeric: tabular-nums; white-space: nowrap; }
  .foot button { font-size: 11px; padding: 1px 6px; }
  .add { color: var(--accent); }
  .clear { margin-left: auto; }
  .error { margin: 0; color: var(--bad); font-size: 11px; }
</style>
