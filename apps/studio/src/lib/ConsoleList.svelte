<script lang="ts">
  // Lines of a validation's browser console: errors and warnings marked, each with where it
  // came from and when, from the start of its transaction.
  import type { BrowserConsoleEvent } from "./backend";
  import { consoleOffset, consoleSource } from "./browser-console";

  let { entries, onRequestMenu, start = null, empty = "Nothing was logged." }: {
    entries: BrowserConsoleEvent[];
    onRequestMenu?: (event: MouseEvent, entry: BrowserConsoleEvent) => void;
    /** The transaction's start, on the clock of `startMs`, for each line's offset. */
    start?: number | null;
    empty?: string;
  } = $props();

  const SOURCES: Record<string, string> = { console: "", exception: "uncaught", javascript: "browser", network: "network", bt: "bt" };
</script>

{#if entries.length}
  <ol class="console" aria-label="Browser console">
    {#each entries as entry, i (i)}
      {@const source = consoleSource(entry)}
      <li class={entry.level} oncontextmenu={(event) => onRequestMenu?.(event, entry)}>
        <span class="level" aria-label={entry.level}>{entry.level === "error" ? "✕" : entry.level === "warning" ? "⚠" : "·"}</span>
        <span class="text">{entry.text}</span>
        <span class="where dim">{#if SOURCES[entry.source] ?? entry.source}<span class="tag">{SOURCES[entry.source] ?? entry.source}</span>{/if}{#if source}<span class="url" title={source}>{source}</span>{/if}{#if consoleOffset(entry, start)}<span class="at">{consoleOffset(entry, start)}</span>{/if}</span>
      </li>
    {/each}
  </ol>
{:else}
  <p class="dim">{empty}</p>
{/if}

<style>
  .console { list-style: none; margin: 0; padding: 0; font: 12px/1.4 var(--mono); }
  li { display: grid; grid-template-columns: 14px 1fr; gap: 2px 6px; padding: 3px 6px; border-bottom: 1px solid var(--line); }
  li.error { color: var(--bad); background: color-mix(in srgb, var(--bad) 8%, transparent); }
  li.warning { color: var(--warn); background: color-mix(in srgb, var(--warn) 8%, transparent); }
  .text { white-space: pre-wrap; overflow-wrap: anywhere; -webkit-user-select: text; user-select: text; }
  .where { grid-column: 2; display: flex; gap: 8px; min-width: 0; font-size: 11px; color: var(--dim); }
  .url { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .tag { flex: none; padding: 0 4px; border-radius: 3px; background: var(--raised); }
  .at { flex: none; margin-left: auto; font-variant-numeric: tabular-nums; }
</style>
