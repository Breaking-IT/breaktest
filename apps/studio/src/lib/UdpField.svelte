<script lang="ts">
  import type { Mode, UdpField } from "./udp-form";
  let { field, change }: { field: UdpField; change: (mode: Mode, value?: string) => void } = $props();
  let mode: Mode = $derived(field.mode);
  let input = $derived(field.input);
  const literal = $derived(field.type === "boolean" ? "boolean" : field.type === "port" ? "number" : "text");
  const hint = $derived(field.inherited ? "From options" : field.hint ?? "");
  function choose(next: Mode) {
    // Change the input format locally until the user commits a value.
    input = next === field.mode ? field.input : next === "expression" ? field.code ?? "" : "";
    mode = next;
  }
</script>

<div class="setting" class:wide={field.type === "data"}>
  <div class="caption">
    <label for={'udp-' + field.key}>{field.label}</label>
    {#if field.type === "data"}
      <select class="format" aria-label={field.label + " format"} value={mode} onchange={e => choose(e.currentTarget.value as Mode)}>
        <option value="text">Text</option><option value="hex">Hex bytes</option><option value="expression">TypeScript</option>
      </select>
    {:else}
      <button type="button" class="fx" class:active={mode === "expression"} aria-pressed={mode === "expression"} aria-label={'TypeScript expression for ' + field.label}
        title="Use a TypeScript expression" onclick={() => choose(mode === "expression" ? literal : "expression")}>ƒx</button>
    {/if}
    {#if !field.required && field.code !== undefined}
      <button class="clear" type="button" aria-label={'Reset ' + field.label} title="Remove this setting" onclick={() => change(mode, undefined)}>Reset</button>
    {/if}
  </div>
  {#if mode === "boolean"}
    <select id={'udp-' + field.key} value={input} onchange={e => change(mode, e.currentTarget.value)}>
      <option value="">{field.inherited ? hint : 'Default (' + hint + ')'}</option>
      <option value="true">Yes</option><option value="false">No</option>
    </select>
  {:else if field.key === "response" && mode !== "expression"}
    <select id="udp-response" value={input} onchange={e => change(mode, e.currentTarget.value)}>
      <option value="">{field.inherited ? hint : "Default (Keep)"}</option>
      <option value="keep">Keep</option><option value="discard">Discard after matching</option>
    </select>
  {:else if field.type === "data" || mode === "expression"}
    <textarea data-variable-hints={mode === "hex" ? "off" : undefined} id={'udp-' + field.key} class:code={mode !== "text"} bind:value={input} rows={field.type === "data" ? 3 : 1}
      spellcheck="false" placeholder={mode === "expression" ? "TypeScript expression" : mode === "hex" ? "00 ff" : hint}
      onchange={() => change(mode, input)}></textarea>
  {:else}
    <input id={'udp-' + field.key} type="text" placeholder={hint}
      value={input}
      onchange={e => change(mode, e.currentTarget.value)} />
  {/if}
</div>

<style>
  .setting { min-width: 0; }
  .wide { grid-column: 1 / -1; }
  .caption { display: flex; gap: 6px; align-items: center; margin-bottom: 5px; min-height: 23px; }
  label { font-size: 12px; flex: 1; }
  .caption button, .format { font-size: 11px; padding: 2px 5px; width: auto; color: var(--dim); }
  .fx { font-family: var(--mono); }
  .fx.active { color: var(--text); background: var(--panel); }
  input, select, textarea { width: 100%; min-width: 0; box-sizing: border-box; margin: 0; }
  textarea { display: block; resize: vertical; padding: 6px 8px; color: var(--text); background: var(--panel); border: 1px solid var(--line); border-radius: 5px; font: inherit; }
  textarea.code { font-family: var(--mono); font-size: 12px; }
</style>
