<script lang="ts">
  import Dropdown from "./Dropdown.svelte";
  import LocalFind from "./LocalFind.svelte";
  import type { Mode, UdpField } from "./udp-form";
  let { field, change, horizontal = false }: { field: UdpField; change: (mode: Mode, value?: string) => void; horizontal?: boolean } = $props();
  let mode: Mode = $derived(field.mode);
  let input = $derived(field.input);
  const literal = $derived(field.type === "boolean" ? "boolean" : (field.type === "port" || field.type === "integer") ? "number" : "text");
  const hint = $derived(field.inherited ? "From options" : field.hint ?? "");
  function choose(next: Mode) {
    // Change the input format locally until the user commits a value.
    input = next === field.mode ? field.input : next === "expression" ? field.code ?? "" : "";
    mode = next;
  }
</script>

{#snippet actions()}
  {#if field.type === "data"}
    <Dropdown class="format" aria-label={field.label + " format"} value={mode} onchange={value => choose(value as Mode)}
      options={[{value:"text", label:field.matchFormats ? "Contains text" : "Text"},
        ...(field.matchFormats ? [{value:"exact", label:"Exact text"}, {value:"regex", label:"Regular expression"}] : []),
        ...(field.matchFormats === "event" ? [{value:"eventName", label:"Event name"}, {value:"eventId", label:"Event ID"}] : [{value:"hex", label:"Hex bytes"}]), {value:"expression", label:"TypeScript"}]} />
  {:else if field.type !== "code"}
    <button type="button" class="fx" class:active={mode === "expression"} aria-pressed={mode === "expression"} aria-label={'TypeScript expression for ' + field.label}
      title="Use a TypeScript expression" onclick={() => choose(mode === "expression" ? literal : "expression")}>ƒx</button>
  {/if}
  {#if !field.required && field.code !== undefined}
    <button class="clear" type="button" aria-label={'Reset ' + field.label} title="Remove this setting" onclick={() => change(mode, undefined)}>Reset</button>
  {/if}
{/snippet}

<div class="setting" class:horizontal class:wide={field.type === "data" || field.key === "url"}>
  <div class="caption">
    <label for={'udp-' + field.key}>{field.label}</label>
    {#if !horizontal}{@render actions()}{/if}
  </div>
  <div class="value">
    {#if mode === "boolean"}
      <Dropdown id={'udp-' + field.key} aria-label={field.label} value={input} onchange={value => change(mode, value)}
        options={[{value:"", label:field.inherited ? hint : 'Default (' + hint + ')'}, {value:"true", label:"Yes"}, {value:"false", label:"No"}]} />
    {:else if field.key === "existingSessionAction" && mode !== "expression"}
      <Dropdown id="udp-existingSessionAction" aria-label={field.label} value={input} onchange={value => change(mode, value)}
        options={[{value:"", label:field.inherited ? hint : "Default (Reconnect)"}, {value:"reconnect", label:"Reconnect"},
          {value:"reuse", label:"Reuse open socket"}, {value:"fail", label:"Fail if in use"}]} />
    {:else if field.key === "report" && mode !== "expression"}
      <Dropdown id="udp-report" aria-label={field.label} value={input} onchange={value => change(mode, value)}
        options={[{value:"", label:field.inherited ? hint : "Default (Always)"}, {value:"always", label:"Always"},
          {value:"onError", label:"On error"}, {value:"never", label:"Never"}]} />
    {:else if field.key === "response" && mode !== "expression"}
      <Dropdown id="udp-response" aria-label={field.label} value={input} onchange={value => change(mode, value)}
        options={[{value:"", label:field.inherited ? hint : "Default (Keep)"}, {value:"keep", label:"Keep"}, {value:"discard", label:"Discard after matching"}]} />
    {:else if field.type === "data" || mode === "expression" || field.key === "url"}
      <LocalFind editable label={field.label}><textarea data-variable-hints={mode === "hex" ? "off" : undefined} id={'udp-' + field.key} class:code={mode !== "text" || field.key === "url"} class:url={field.key === "url"}
        aria-describedby={field.help ? 'udp-help-' + field.key : undefined} bind:value={input} rows={field.type === "data" || field.key === "url" ? 3 : 1}
        spellcheck="false" placeholder={mode === "expression" ? hint || "TypeScript expression" : mode === "hex" ? "00 ff" : hint}
        onchange={() => change(mode, input)}></textarea></LocalFind>
    {:else}
      <input id={'udp-' + field.key} type="text" placeholder={hint}
        value={input}
        onchange={e => change(mode, e.currentTarget.value)} />
    {/if}
    {#if field.help}<p class="help" id={'udp-help-' + field.key}>{field.help}</p>{/if}
  </div>
  {#if horizontal}<div class="field-actions">{@render actions()}</div>{/if}
</div>

<style>
  .setting { min-width: 0; }
  .wide { grid-column: 1 / -1; }
  .horizontal { display: grid; grid-template-columns: minmax(0, 27%) minmax(0, 1fr) auto; align-items: start; gap: 6px 12px; }
  .horizontal .caption { min-height: 0; margin: 0; padding-top: 7px; }
  .caption { display: flex; gap: 6px; align-items: center; margin-bottom: 5px; min-height: 23px; }
  label { font-size: 12px; flex: 1; }
  .caption button, .field-actions button, .setting :global(.format) { font-size: 11px; padding: 2px 5px; width: auto; color: var(--dim); }
  .field-actions { display: flex; gap: 4px; padding-top: 3px; }
  .field-actions:empty { display: none; }
  .horizontal:has(.field-actions:empty) .value { grid-column: 2 / -1; }
  .fx { font-family: var(--mono); }
  .fx.active { color: var(--text); background: var(--panel); }
  input, .value :global(.dropdown), textarea { width: 100%; min-width: 0; box-sizing: border-box; margin: 0; }
  textarea { display: block; resize: vertical; padding: 6px 8px; color: var(--text); background: var(--panel); border: 1px solid var(--line); border-radius: 5px; font: inherit; }
  textarea.code { font-family: var(--mono); font-size: 12px; }
  textarea.url { field-sizing: content; min-block-size: 4lh; max-block-size: 12lh; overflow-wrap: anywhere; }
  .help { margin: 5px 0 0; font-size: 12px; line-height: 1.4; color: var(--dim); }
  @container (max-width: 350px) {
    .horizontal { grid-template-columns: minmax(0, 1fr) auto; }
    .horizontal .caption { padding: 3px 0 0; }
    .horizontal .value, .horizontal:has(.field-actions:empty) .value { grid-area: 2 / 1 / 3 / -1; }
    .field-actions { grid-area: 1 / 2; }
  }
</style>
