<script lang="ts">
  // The metric tags of a flow, transaction or request: the ones set here, over those that apply already.
  import { isObject } from "./form-value";
  import { suggest } from "./suggest";
  import { removeTag, setTag, suggestedKeys, suggestedValues, type InheritedTag, type Tags, type UsedTag } from "./tags";

  let { tags, code, inherited = [], used = [], fixed = false, onChange, onShowCode }: {
    /** `tags` as the form model holds it: an object, or `${…}` when it is an expression. */
    tags: unknown;
    /** The source of tags the form cannot read. */
    code?: string;
    inherited?: InheritedTag[];
    /** The tags written in the project, suggested while a name or value is typed. */
    used?: readonly UsedTag[];
    /** Read before any user starts (the tags of a flow): no `vu`. */
    fixed?: boolean;
    onChange: (tags: Tags | undefined) => void;
    onShowCode?: () => void;
  } = $props();

  const written = $derived(code ?? (typeof tags === "string" ? tags.replace(/^\$\{([\s\S]*)\}$/, "$1") : undefined));
  const own = $derived<Tags>(isObject(tags) ? Object.fromEntries(Object.entries(tags).map(([k, v]) => [k, String(v ?? "")])) : {});
  const overridden = (row: InheritedTag, at: number) => Object.hasOwn(own, row.key) || inherited.slice(at + 1).some((later) => later.key === row.key);

  const keys = $derived(suggestedKeys(used, own));

  let error = $state(""), key = $state(""), value = $state("");
  let keyInput = $state<HTMLInputElement>();
  let added = $state<string | null>(null);
  // The new row empties once the tag is in the script: an edit that is refused keeps what was typed.
  $effect(() => { if (added !== null && Object.hasOwn(own, added)) { added = null; key = value = ""; } });

  function change(make: () => Tags | undefined): boolean {
    try { const next = make(); error = ""; onChange(next); return true; }
    catch (e) { error = e instanceof Error ? e.message : String(e); return false; }
  }
  function edit(input: HTMLInputElement, from: string, name: string, text: string, before: string) {
    if (!change(() => setTag(own, name, text, { from, fixed }))) input.value = before;
  }
  function add(refocus: boolean) {
    const name = key.trim();
    if (!name && !value) { if (refocus) keyInput?.focus(); return; }
    if (change(() => setTag(own, name, value, { fixed }))) added = name;
    if (refocus) keyInput?.focus();
  }
  /** A finished new tag is kept when the user goes on to something else. */
  function leave(event: FocusEvent) {
    if (key.trim() && value && !(event.currentTarget as HTMLElement).contains(event.relatedTarget as Node | null)) add(false);
  }
</script>

<section class="tags" aria-label="Tags">
  {#if inherited.length || Object.keys(own).length}
    <table aria-label="Metric tags">
      <thead><tr><th scope="col">Name</th><th scope="col">Value</th><th scope="col" class="source">Set on</th><th scope="col" class="action" aria-label="Actions"></th></tr></thead>
      <tbody>
        {#each inherited as row, i}
          <tr class="inherited" class:overridden={overridden(row, i)}>
            <td class="text">{row.key}</td><td class="text">{row.value}</td>
            <td class="origin">{row.source}{#if overridden(row, i)}<small>Overridden</small>{/if}</td><td></td>
          </tr>
        {/each}
        {#each Object.entries(own) as [name, text] (name)}
          <tr>
            <td><input use:suggest={keys} aria-label={`Tag ${name} name`} value={name} onchange={(e) => edit(e.currentTarget, name, e.currentTarget.value.trim(), text, name)} /></td>
            <td><input use:suggest={suggestedValues(used, name, fixed)} aria-label={`Tag ${name} value`} value={text} onchange={(e) => edit(e.currentTarget, name, name, e.currentTarget.value, text)} /></td>
            <td class="origin here">Here</td>
            <td><button class="ghost" title="Remove tag" aria-label={`Remove tag ${name}`} onclick={() => change(() => removeTag(own, name))}>✕</button></td>
          </tr>
        {/each}
      </tbody>
    </table>
  {/if}
  {#if written !== undefined}
    <p class="hint">These tags are set by code{#if !onShowCode}. Edit them in the code view.{:else}: <button class="ghost" onclick={onShowCode}>Edit in code</button>{/if}</p>
    <pre>{written}</pre>
  {:else}
    <form class="new" onsubmit={(e) => { e.preventDefault(); add(true); }} onfocusout={leave}>
      <input use:suggest={keys} bind:this={keyInput} bind:value={key} aria-label="New tag name" placeholder="name, e.g. service" autocapitalize="off" autocomplete="off" spellcheck="false" />
      <!-- The values used with this name show at once: a click opens the suggestions. -->
      <input use:suggest={suggestedValues(used, key.trim(), fixed)} onfocus={(e) => { if (!value) e.currentTarget.click(); }} bind:value aria-label="New tag value" placeholder="value, e.g. payment" autocapitalize="off" autocomplete="off" spellcheck="false" />
      <button type="submit">Add tag</button>
    </form>
  {/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  <p class="hint">Use tags to group and compare results and to filter thresholds. Keep the number of different values small. Tests can set tags too; what is set here takes priority.</p>
</section>

<style>
  .tags { margin: 12px 0; max-width: 780px; }
  table { width: 100%; border-collapse: collapse; table-layout: fixed; margin-bottom: 8px; }
  th { text-align: left; font-size: 11px; color: var(--dim); background: var(--raised); padding: 6px 8px; }
  th.source { width: 26%; }
  th.action { width: 34px; }
  td { padding: 3px 4px 3px 0; vertical-align: middle; }
  input { width: 100%; box-sizing: border-box; font-family: var(--mono); font-size: 12px; margin: 0; }
  .text { font: 12px/1.5 var(--mono); padding: 5px 8px; overflow-wrap: anywhere; user-select: text; -webkit-user-select: text; }
  .inherited { background: color-mix(in srgb, var(--accent) 5%, transparent); }
  .inherited td:first-child { box-shadow: inset 3px 0 var(--accent); }
  .overridden .text { color: var(--dim); text-decoration: line-through; }
  .origin { color: var(--accent); font-size: 11px; padding: 5px 8px; overflow-wrap: anywhere; }
  .origin.here { color: var(--dim); }
  .origin small { display: block; color: var(--dim); }
  .new { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr) auto; gap: 6px; }
  .new button { white-space: nowrap; }
  pre { font: 12px/1.5 var(--mono); white-space: pre-wrap; overflow-wrap: anywhere; margin: 0 0 8px; }
  .hint { color: var(--dim); font-size: 11px; line-height: 1.6; margin: 8px 0; }
  .error { color: var(--bad); font-size: 12px; margin: 8px 0; }
</style>
