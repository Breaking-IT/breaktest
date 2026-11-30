<script lang="ts">
  // A body of any size, all of it: the text is cut into rows as wide as the view (body-lines.ts)
  // and only the rows in view are drawn, more as it scrolls. Its search (⌘F in it, or a hit of
  // the validation's search) looks through the whole text, a slice at a time, and goes to each
  // hit. A copy takes the text selected, as it is in the body.
  import { onMount, tick, untrack } from "svelte";
  import { BodyRows, BODY_HIT_CAP, findInText, lineStarts, rowParts, rowWindow, scrollFor } from "./body-lines";
  import type { SearchQuery } from "./validation-search";

  let { text, label, find = null, empty = "No body captured." }: {
    text: string;
    label: string;
    /** Search for this, from outside; a new `seq` searches again. `jump` goes to the first hit. */
    find?: { query: SearchQuery; seq: number; jump: boolean } | null;
    empty?: string;
  } = $props();

  const ROW = 19, PAD = 12;
  let scroller = $state<HTMLDivElement>(), probe = $state<HTMLSpanElement>(), input = $state<HTMLInputElement>();
  let viewWidth = $state(0), viewHeight = $state(0), scrollTop = $state(0), charWidth = $state(7.2);
  const starts = $derived(lineStarts(text));
  const cols = $derived(viewWidth > 0 ? Math.max(20, Math.floor((viewWidth - 2 * PAD) / charWidth)) : 120);
  const rows = $derived(new BodyRows(text, cols, starts));
  // At most most of the window tall; a short body is as tall as its rows.
  const height = $derived(Math.min(rows.count * ROW + 2 * PAD + 2, Math.max(160, Math.round(globalThis.innerHeight * 0.7))));
  const view = $derived(rowWindow(rows.count, ROW, Math.max(0, (viewHeight || height) - 2 * PAD), Math.max(0, scrollTop - PAD)));

  // The body's own search.
  let finding = $state(false), term = $state(""), caseSensitive = $state(false);
  let hits = $state.raw<number[]>([]), searched = $state(true), at = $state(-1);
  let jumpNext = false;
  const shown = $derived.by(() => {
    const out: { row: number; from: number; parts: ReturnType<typeof rowParts> }[] = [];
    for (let row = view.first; row < view.last; row++) {
      const { from, to } = rows.row(row);
      out.push({ row, from, parts: rowParts(text, from, to, finding ? hits : [], term.length, at) });
    }
    return out;
  });

  onMount(() => {
    const measure = () => { if (probe) charWidth = probe.getBoundingClientRect().width / 100 || 7.2; };
    measure();
    void document.fonts?.ready.then(measure);
    const resize = new ResizeObserver(() => { if (scroller) { viewWidth = scroller.clientWidth; viewHeight = scroller.clientHeight; } });
    if (scroller) resize.observe(scroller);
    return () => resize.disconnect();
  });

  // A search runs again for each text, term and case; one that runs is stopped.
  $effect(() => {
    const query = { text: term, caseSensitive }, body = text;
    if (!finding || !query.text) { hits = []; searched = true; at = -1; return; }
    searched = false;
    let stop = () => {};
    const timer = setTimeout(() => {
      stop = findInText(body, query, (found, done) => {
        hits = found;
        searched = done;
        if (jumpNext && found.length) { jumpNext = false; at = 0; void reveal(0); }
        else if (at >= found.length) at = found.length - 1;
      });
    }, body.length > 1_000_000 ? 120 : 0);
    return () => { clearTimeout(timer); stop(); };
  });
  $effect(() => { void term; void caseSensitive; at = -1; });

  // A hit of the validation's search: its text, and its first hit in view.
  let lastSeq = -1;
  $effect(() => {
    if (!find || find.seq === lastSeq) return;
    lastSeq = find.seq;
    // The same search, done: its hits are the ones to go to; another one finds them first.
    const ready = finding && term === find.query.text && caseSensitive === find.query.caseSensitive && untrack(() => searched && hits.length > 0);
    term = find.query.text;
    caseSensitive = find.query.caseSensitive;
    finding = true;
    jumpNext = find.jump && !ready;
    if (find.jump && ready) { at = 0; void reveal(0); }
  });

  /** Scrolls hit `index` to the middle of the view. */
  async function reveal(index: number) {
    const hit = hits[index];
    if (hit === undefined || !scroller) return;
    scroller.scrollIntoView({ block: "nearest" });
    scroller.scrollTop = scrollFor(rows.rowOf(hit), rows.count, ROW, Math.max(0, scroller.clientHeight - 2 * PAD)) + PAD;
    scrollTop = scroller.scrollTop;
  }
  function step(delta: number) {
    if (!hits.length) return;
    at = at < 0 ? (delta > 0 ? 0 : hits.length - 1) : (at + delta + hits.length) % hits.length;
    void reveal(at);
  }
  async function openFind() {
    const selected = selectedRange();
    if (selected && selected.end - selected.start <= 200) term = text.slice(selected.start, selected.end);
    finding = true;
    await tick();
    input?.focus();
    input?.select();
  }
  function closeFind() {
    finding = false;
    scroller?.focus({ preventScroll: true });
  }
  function findHere(node: HTMLElement) {
    const open = () => void openFind();
    node.addEventListener("studio-find", open);
    return { destroy() { node.removeEventListener("studio-find", open); } };
  }
  function findKey(event: KeyboardEvent) {
    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); closeFind(); }
    else if ((event.key === "Enter" && event.target === input) || event.key === "F3") { event.preventDefault(); step(event.shiftKey ? -1 : 1); }
  }

  /** The place in the text of a point of the drawn rows; null outside them. */
  function placeOf(node: Node, offset: number): number | null {
    const element = node instanceof Element ? node : node.parentElement;
    const row = element?.closest<HTMLElement>(".row");
    if (!row || !scroller?.contains(row)) return null;
    const range = document.createRange();
    range.selectNodeContents(row);
    range.setEnd(node, offset);
    return Number(row.dataset.from) + range.toString().length;
  }
  /** The part of `range` in this body, as places in the text: a selection that starts before
   * the rows drawn or runs past them is cut to them. */
  export function offsetsOf(range: Range): { start: number; end: number } | null {
    if (!scroller) return null;
    const drawn = scroller.querySelectorAll<HTMLElement>(".row");
    if (!drawn.length) return null;
    const box = document.createRange();
    box.selectNodeContents(scroller);
    if (range.compareBoundaryPoints(Range.END_TO_START, box) >= 0 || range.compareBoundaryPoints(Range.START_TO_END, box) <= 0) return null;
    const firstFrom = Number(drawn[0].dataset.from), last = drawn[drawn.length - 1];
    const lastTo = Number(last.dataset.from) + (last.textContent ?? "").length;
    const start = range.compareBoundaryPoints(Range.START_TO_START, box) <= 0 ? firstFrom : placeOf(range.startContainer, range.startOffset) ?? firstFrom;
    const end = range.compareBoundaryPoints(Range.END_TO_END, box) >= 0 ? lastTo : placeOf(range.endContainer, range.endOffset) ?? lastTo;
    return end > start ? { start, end } : null;
  }
  function selectedRange() {
    const selection = window.getSelection();
    return selection && !selection.isCollapsed && selection.rangeCount ? offsetsOf(selection.getRangeAt(0)) : null;
  }
  // Rows of one line are drawn as rows of their own: a copy takes the text as it is in the body.
  function copy(event: ClipboardEvent) {
    const selected = selectedRange();
    if (!selected || !event.clipboardData) return;
    event.clipboardData.setData("text/plain", text.slice(selected.start, selected.end));
    event.preventDefault();
  }
  const status = $derived(!term ? "" : `${at >= 0 && hits.length ? `${at + 1} of ` : ""}${hits.length.toLocaleString()}${hits.length >= BODY_HIT_CAP ? "+" : ""} ${hits.length === 1 ? "match" : "matches"}${searched ? "" : " · searching…"}`);
</script>

<div class="body-view" data-local-find use:findHere>
  {#if finding}
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions (Escape, Enter and F3 work from every control in the bar.) -->
    <div class="bar" role="search" aria-label={`Find in ${label}`} onkeydown={findKey}>
      <input bind:this={input} bind:value={term} aria-label={`Find in ${label}`} placeholder={`Find in ${label}`} spellcheck="false" />
      <button class="case" class:on={caseSensitive} aria-pressed={caseSensitive} title="Match case" aria-label="Match case" onclick={() => (caseSensitive = !caseSensitive)}>Aa</button>
      <span role="status">{status}</span>
      <button disabled={!hits.length} onclick={() => step(-1)}>Previous</button>
      <button disabled={!hits.length} onclick={() => step(1)}>Next</button>
      <button aria-label="Close the search in the body" onclick={closeFind}>×</button>
    </div>
  {/if}
  <!-- svelte-ignore a11y_no_noninteractive_tabindex (the body scrolls with the keyboard) -->
  <div class="scroller" bind:this={scroller} tabindex="0" role="region" aria-label={label} style:height="{height}px" onscroll={() => { if (scroller) scrollTop = scroller.scrollTop; }} oncopy={copy}>
    {#if text}
      <div class="space" style:height="{view.height + 2 * PAD}px">
        <div class="rows" style:transform="translateY({view.offset + PAD}px)">
          {#each shown as row (row.row)}
            <div class="row" data-from={row.from}>{#each row.parts as part}{#if part.hit}<mark class:current={part.current}>{part.text}</mark>{:else}{part.text}{/if}{/each}</div>
          {/each}
        </div>
      </div>
    {:else}
      <div class="rows empty"><div class="row" data-from="0">{empty}</div></div>
    {/if}
  </div>
  <span class="probe" bind:this={probe} aria-hidden="true">{"0".repeat(100)}</span>
</div>

<style>
  .body-view { position: relative; }
  .bar { display: flex; flex-wrap: wrap; align-items: center; gap: 4px 6px; padding: 4px 0 6px; font-size: 12px; }
  .bar input { box-sizing: border-box; width: clamp(120px, 40%, 280px); height: 25px; }
  .bar span { color: var(--dim); font-variant-numeric: tabular-nums; margin-right: auto; }
  .case { font: 600 11px var(--mono); padding: 3px 6px; }
  .case.on { background: var(--select); color: var(--accent); }
  .scroller { position: relative; overflow: auto; box-sizing: border-box; border: 1px solid var(--line); border-radius: 6px; background: color-mix(in srgb, var(--accent) 4%, var(--bg)); user-select: text; -webkit-user-select: text; contain: strict; }
  .space { position: relative; }
  .rows { position: absolute; left: 0; right: 0; top: 0; padding: 0 12px; will-change: transform; }
  .rows.empty { position: static; padding: 12px; }
  .row, .probe { font: 12px/19px var(--mono); white-space: pre; tab-size: 4; }
  .row { height: 19px; }
  .probe { position: absolute; visibility: hidden; pointer-events: none; left: 0; top: 0; }
  mark { background: color-mix(in srgb, #ffd373 55%, transparent); color: inherit; }
  mark.current { background: #ffd373; color: #201600; }
</style>
