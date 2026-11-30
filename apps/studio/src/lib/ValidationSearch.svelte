<script lang="ts">
  // The validation's search bar: a text, the results that hold it (name, address, headers or
  // bodies), each with its hits and the text around the first, and stepping through them. The
  // search itself runs where the whole results are (`source`): here, or in the Studio window
  // for the detached window.
  import { tick } from "svelte";
  import { stepMatch, type SearchMatch, type SearchProgress, type SearchQuery } from "./validation-search";

  let { source, again, label, onOpen, onClose }: {
    /** Starts a search; `update` gets what it found so far. The result stops it. */
    source: (query: SearchQuery, update: (progress: SearchProgress) => void) => () => void;
    /** Changes when the results change (another run, the run ended): the search runs again. */
    again: unknown;
    /** The name of the result at this place of the results. */
    label: (index: number) => string;
    /** Show this match: its request, with the hit in view. */
    onOpen: (match: SearchMatch, query: SearchQuery) => void;
    onClose: () => void;
  } = $props();

  let input = $state<HTMLInputElement>();
  let list = $state<HTMLOListElement>();
  let text = $state(""), caseSensitive = $state(false);
  let progress = $state.raw<SearchProgress | null>(null);
  let at = $state(-1);
  const matches = $derived(progress?.matches ?? []);
  const hits = $derived(matches.reduce((sum, m) => sum + m.hits, 0));
  const capped = $derived(matches.some((m) => m.capped));

  /** Focuses the field, with its text selected. */
  export function focus() {
    input?.focus();
    input?.select();
  }

  // A new text, case or set of results starts the search again; what ran is stopped. Typing
  // waits a moment, so a search does not start on every key.
  $effect(() => {
    const query = { text, caseSensitive };
    void again;
    if (!query.text) { progress = null; at = -1; return; }
    let stop = () => {};
    const timer = setTimeout(() => {
      stop = source(query, (next) => {
        progress = next;
        if (at >= next.matches.length) at = next.matches.length - 1;
      });
    }, 120);
    return () => { clearTimeout(timer); stop(); };
  });
  $effect(() => { void text; void caseSensitive; at = -1; });

  async function go(delta: number) {
    const next = stepMatch(matches.length, at, delta);
    if (next < 0) return;
    at = next;
    onOpen(matches[at], { text, caseSensitive });
    await tick();
    list?.querySelector(".match.current")?.scrollIntoView({ block: "nearest" });
  }
  function pick(index: number) {
    at = index;
    onOpen(matches[index], { text, caseSensitive });
  }
  function key(event: KeyboardEvent) {
    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); onClose(); }
    else if (event.key === "Enter" && event.target === input) { event.preventDefault(); void go(event.shiftKey ? -1 : 1); }
    else if (event.key === "F3") { event.preventDefault(); void go(event.shiftKey ? -1 : 1); }
  }
  const where: Record<SearchMatch["field"], string> = { name: "name", url: "address", requestHeaders: "request headers", requestBody: "request body", responseHeaders: "response headers", responseBody: "response body" };
  const status = $derived(!text ? "" : !progress ? "Searching…"
    : `${matches.length ? `${at >= 0 ? `${at + 1} of ` : ""}${matches.length} ${matches.length === 1 ? "result" : "results"} · ${hits.toLocaleString()}${capped ? "+" : ""} ${hits === 1 ? "hit" : "hits"}` : "No results"}${progress.done ? "" : ` · searching ${progress.searched.toLocaleString()} of ${progress.total.toLocaleString()}`}`);
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions (Escape, Enter and F3 work from every control in the bar.) -->
<div class="search" role="search" aria-label="Search the validation" onkeydown={key}>
  <div class="row">
    <input bind:this={input} bind:value={text} aria-label="Search requests and responses" placeholder="Search names, addresses, headers and bodies" spellcheck="false" />
    <button class="case" class:on={caseSensitive} aria-pressed={caseSensitive} title="Match case" aria-label="Match case" onclick={() => (caseSensitive = !caseSensitive)}>Aa</button>
    <span class="status" role="status">{status}</span>
    <button disabled={!matches.length} onclick={() => go(-1)} title="Previous result (⇧↵, ⇧F3)">Previous</button>
    <button disabled={!matches.length} onclick={() => go(1)} title="Next result (↵, F3)">Next</button>
    <button aria-label="Close the search" onclick={onClose}>×</button>
  </div>
  {#if matches.length}
    <ol class="matches" bind:this={list} aria-label="Results that match">
      {#each matches as match, i (match.index)}
        <li><button class="ghost match" class:current={i === at} onclick={() => pick(i)} title={`In the ${where[match.field]}`}>
          <span class="count">{match.hits.toLocaleString()}{match.capped ? "+" : ""}</span>
          <span class="name">{label(match.index)}</span>
          <span class="where dim">{where[match.field]}</span>
          <span class="text">{match.before}<mark>{match.match}</mark>{match.after}</span>
        </button></li>
      {/each}
    </ol>
  {/if}
</div>

<style>
  .search { flex: none; display: grid; gap: 4px; padding: 6px 10px; background: var(--panel); border-bottom: 1px solid var(--line); font-size: 12px; }
  .row { display: flex; align-items: center; flex-wrap: wrap; gap: 4px 6px; }
  .row input { box-sizing: border-box; width: clamp(160px, 40%, 360px); min-width: 0; height: 25px; }
  .case { font: 600 11px var(--mono); padding: 3px 6px; }
  .case.on { background: var(--select); color: var(--accent); }
  .status { color: var(--dim); font-variant-numeric: tabular-nums; margin-right: auto; }
  .matches { list-style: none; margin: 0; padding: 0; max-height: 28vh; overflow: auto; border: 1px solid var(--line); border-radius: 6px; background: var(--bg); }
  .match { display: grid; grid-template-columns: 4em minmax(6em, 14em) 8.5em minmax(0, 1fr); gap: 8px; width: 100%; text-align: left; padding: 3px 8px; border-radius: 0; font-size: 12px; }
  .match.current { background: var(--select); }
  .count { text-align: right; font-variant-numeric: tabular-nums; }
  .name, .where { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .text { font: 12px var(--mono); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  mark { background: #ffd373; color: #201600; }
</style>
