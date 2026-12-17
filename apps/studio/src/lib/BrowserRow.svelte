<script lang="ts">
  // One browser setting (BrowserSettings.svelte): its label, its control, and where its value
  // comes from. A value written as code is shown with its source and not edited. Set here, the
  // setting can be cleared back to unset: a flow then takes the profile's value again.
  import SettingHelp from "./SettingHelp.svelte";
  import type { Snippet } from "svelte";
  import { codeSource, effective, lookup, valueText, type Path } from "./browser-settings";

  let { label, path, own, inherited, mode, onClear, onShowCode, help = "", hint = "", problem = "", replaced = false, children }: {
    label: string; path: Path;
    /** The browser settings being edited (a profile's, or a flow's override), and for a flow the profile's. */
    own: unknown; inherited?: unknown; mode: "profile" | "flow";
    onClear: () => void; onShowCode?: () => void;
    help?: string; hint?: string; problem?: string;
    /** A flow's value replaces the profile's whole (a list or a map). */
    replaced?: boolean;
    children: Snippet;
  } = $props();
  const mine = $derived(lookup(own, path));
  const from = $derived(mode === "flow" ? effective(inherited, undefined, path) : { origin: "default" as const });
  const set = $derived(mine.value !== undefined || mine.code !== undefined);
</script>

<div class="row">
  <span class="name" class:set>
    {label}
    {#if help}<SettingHelp {label} text={help} />{/if}
  </span>
  <div class="control">
    {#if mine.code !== undefined}
      <div class="code" role="note"><span>Set in code:</span> <code>{codeSource(mine.code)}</code>{#if onShowCode}<button class="ghost link" onclick={onShowCode}>Show code</button>{/if}</div>
    {:else}
      {@render children()}
    {/if}
    {#if problem}<p class="error" role="alert">{problem}</p>{/if}
    <!-- Unset, the control itself says whose value applies: "(profile)" or "(default)". -->
    {#if mode === "flow" && from.origin === "profile"}
      {#if set}
        <p class="origin">Overrides {replaced ? "the full profile setting" : "the profile value"} ({valueText(path, from.code ?? from.value)}).</p>
      {:else if replaced}
        <p class="origin">Editing this replaces the entire profile setting.</p>
      {/if}
    {/if}
    {#if hint}<p class="hint">{hint}</p>{/if}
  </div>
  <div class="action">
    {#if set && mine.code === undefined}<button class="ghost" aria-label={mode === "flow" ? `Use the profile's ${label.toLowerCase()}` : `Clear ${label.toLowerCase()}`} title={mode === "flow" ? "Remove this flow's value: the profile's applies" : "Remove the setting: the default applies"} onclick={onClear}>{mode === "flow" ? "Use profile" : "Clear"}</button>{/if}
  </div>
</div>

<style>
  .row { display: grid; grid-template-columns: minmax(140px, 160px) minmax(0, 440px) 80px; gap: 4px 12px; align-items: start; margin: 9px 0; font-size: 12px; min-width: 0; }
  .name { display: flex; align-items: center; gap: 4px; min-height: 29px; color: var(--text); overflow-wrap: anywhere; }
  .name.set { font-weight: 600; }
  .control { min-width: 0; }
  .control :global(input:not([type=checkbox])), .control :global(.dropdown) { width: 100%; max-width: 440px; min-width: 0; box-sizing: border-box; }
  .action { padding-top: 2px; }
  .action button { font-size: 11px; padding: 3px 6px; white-space: nowrap; }
  .code { display: flex; flex-wrap: wrap; gap: 4px 6px; align-items: baseline; padding: 5px 8px; border: 1px dashed var(--line); border-radius: 5px; }
  .code span { color: var(--dim); }
  .code code { font-family: var(--mono); font-size: 11px; overflow-wrap: anywhere; }
  .link { color: var(--accent); padding: 0 4px; font-size: 11px; }
  .origin, .hint { color: var(--dim); font-size: 11px; line-height: 1.4; margin: 3px 0 0; }
  .error { color: var(--bad); font-size: 11px; margin: 3px 0 0; }
  @container (max-width: 560px) {
    .row { grid-template-columns: minmax(0, 1fr) auto; align-items: center; }
    .name { min-height: 20px; }
    .action { padding-top: 0; }
    .action { grid-column: 2; grid-row: 1; }
    .control { grid-column: 1 / -1; }
  }
</style>
