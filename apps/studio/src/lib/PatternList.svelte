<script lang="ts">
  // A `block` or `ignore` list of browser settings: patterns to add, change, reorder and remove.
  // Each pattern is checked as it is typed by the engine's own rules (`check`, bt-plan's
  // url_pattern.rs through Studio's shell); without it, `bt check` reports it after the edit.
  import { codeSource, fromForm, isCode, type ListEdit } from "./browser-settings";
  import type { Json } from "./form-value";

  let { label, items, other = [], otherLabel = "", onEdit, check, onShowCode }: {
    label: string;
    /** The patterns as the form model has them. */
    items: Json[];
    /** The patterns of the other list, for the warning `bt check` gives about one in both. */
    other?: string[]; otherLabel?: string;
    onEdit: (edit: ListEdit) => void;
    check?: (patterns: string[]) => Promise<(string | null)[]>;
    onShowCode?: () => void;
  } = $props();
  const texts = $derived(items.map((item) => typeof item === "string" && !isCode(item) ? fromForm(item) : null));
  /** What the check says of a pattern, by its text. */
  let said = $state<Record<string, string>>({});
  let draft = $state("");
  let drafts = $state<Record<number, string>>({});
  async function ask(patterns: string[]) {
    const unknown = patterns.filter((p) => !(p in said));
    if (!check || !unknown.length) return;
    try {
      const answers = await check(unknown);
      unknown.forEach((p, i) => { said[p] = answers[i] ?? ""; });
    } catch { /* The project's check reports it. */ }
  }
  $effect(() => { void ask(texts.filter((t): t is string => t !== null)); });
  let timer: ReturnType<typeof setTimeout> | undefined;
  function typing(text: string) { clearTimeout(timer); timer = setTimeout(() => void ask([text]), 150); }
  const message = (text: string, index = -1) => {
    if (!text.trim()) return "A pattern cannot be empty.";
    if (said[text]) return said[text];
    if (index >= 0 && texts.slice(0, index).includes(text)) return `\`${text}\` is in this list twice.`;
    if (other.includes(text) && otherLabel) return `\`${text}\` is in ${otherLabel} too: block wins, the browser does not send these requests.`;
    return "";
  };
  const invalid = (text: string) => !text.trim() || !!said[text];
  function commit(index: number) {
    const text = drafts[index];
    if (text === undefined || text === texts[index]) return;
    if (invalid(text)) return;
    onEdit({ type: "set", index, value: text });
    delete drafts[index];
  }
  async function add() {
    const text = draft.trim();
    if (!text) return;
    await ask([text]);
    if (invalid(text)) return;
    onEdit({ type: "add", value: text });
    draft = "";
  }
</script>

<div class="patterns">
  {#each items as item, index (index)}
    {@const text = texts[index]}
    <div class="item">
      {#if text === null}
        <code class="code" title="Written as code">{codeSource(String(item))}</code>
        {#if onShowCode}<button class="ghost" onclick={onShowCode}>Show code</button>{/if}
      {:else}
        {@const shown = drafts[index] ?? text}
        <input class="mono" aria-label={`${label} pattern ${index + 1}`} aria-invalid={!!message(shown, index)} value={shown}
          oninput={(e) => { drafts[index] = e.currentTarget.value; typing(e.currentTarget.value); }}
          onchange={() => commit(index)} onkeydown={(e) => { if (e.key === "Enter") commit(index); if (e.key === "Escape") delete drafts[index]; }} />
      {/if}
      <button class="ghost" aria-label={`Move ${label} pattern ${index + 1} up`} title="Move up" disabled={index === 0} onclick={() => onEdit({ type: "move", index, by: -1 })}>↑</button>
      <button class="ghost" aria-label={`Move ${label} pattern ${index + 1} down`} title="Move down" disabled={index === items.length - 1} onclick={() => onEdit({ type: "move", index, by: 1 })}>↓</button>
      <button class="ghost" aria-label={`Remove ${label} pattern ${index + 1}`} title="Remove" onclick={() => onEdit({ type: "remove", index })}>×</button>
    </div>
    {#if text !== null && message(drafts[index] ?? text, index)}<p class="problem" class:warn={!invalid(drafts[index] ?? text)} role="alert">{message(drafts[index] ?? text, index)}</p>{/if}
  {/each}
  <div class="item">
    <input class="mono" aria-label={`New ${label} pattern`} placeholder="Add a pattern…" bind:value={draft} aria-invalid={!!draft && invalid(draft)}
      oninput={() => typing(draft)} onkeydown={(e) => { if (e.key === "Enter") void add(); }} />
    <button onclick={() => void add()} disabled={!draft.trim() || invalid(draft)}>Add</button>
  </div>
  {#if draft && message(draft)}<p class="problem" class:warn={!invalid(draft)} role="alert">{message(draft)}</p>{/if}
</div>

<style>
  .patterns { display: grid; gap: 4px; min-width: 0; }
  .item { display: flex; gap: 4px; align-items: center; min-width: 0; }
  .item input { flex: 1; min-width: 0; font-family: var(--mono); font-size: 12px; }
  .item input[aria-invalid=true] { border-color: var(--bad); }
  .item button.ghost { padding: 2px 6px; }
  .code { flex: 1; min-width: 0; font-family: var(--mono); font-size: 11px; padding: 4px 6px; border: 1px dashed var(--line); border-radius: 5px; overflow-wrap: anywhere; }
  .problem { color: var(--bad); font-size: 11px; margin: 0 0 2px; line-height: 1.4; }
  .problem.warn { color: var(--warn); }
</style>
