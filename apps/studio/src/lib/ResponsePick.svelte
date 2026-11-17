<script lang="ts">
  // A compact response beside the assertion and extractor builders. Selecting text in it, or
  // clicking a header line or a JSON value, picks that part for the builder; what the builder
  // tests or extracts is marked in it.
  import { prettyJson, prettyForm, type Laid } from "./format-body";
  import { bodySelection, menuHeadSelection } from "./response-actions";
  import { headerValue } from "./recorded";
  import { clickInHead, clickInJson, headText, marksFor, segments } from "./pick-view";
  import type { Place, PreviewResponse } from "./rule-preview";
  import type { PickedPart } from "./rule-builder";

  let { response, marks = [], onPick }: {
    response: PreviewResponse;
    /** Places to mark: `chosen` is the value taken, `match` other matches, `tested` a checked part. */
    marks?: { place: Place; cls: "chosen" | "match" | "tested" }[];
    onPick: (pick: PickedPart) => void;
  } = $props();

  const MAX_SHOWN = 200_000;
  const head = $derived(headText(response));
  const contentType = $derived(headerValue(response.headers, "content-type"));
  const raw = $derived(response.body ?? "");
  // JSON and form data are laid out with a map back to the body as received, so a pick and a
  // mark are exact in both views.
  const laidOut = $derived.by((): Laid | null => {
    if (!raw || raw.length > MAX_SHOWN) return null;
    try { if (/json/i.test(contentType) || /^\s*[{[]/.test(raw)) return prettyJson(raw); } catch { /* not JSON */ }
    try { if (/x-www-form-urlencoded/i.test(contentType)) return prettyForm(raw); } catch { /* not form data */ }
    return null;
  });
  let pretty = $state(true);
  const laid = $derived(pretty ? laidOut : null);
  const shown = $derived(laid ? laid.text : raw.slice(0, MAX_SHOWN));
  const marked = $derived(marksFor(marks, response, laid));
  const headSegments = $derived(segments(head.text, marked.head));
  const bodySegments = $derived(segments(shown, marked.body));
  let headPre = $state<HTMLPreElement>(), bodyPre = $state<HTMLPreElement>();

  function offsetIn(pre: HTMLElement, node: Node, offset: number): number {
    const range = document.createRange();
    range.selectNodeContents(pre);
    range.setEnd(node, offset);
    return range.toString().length;
  }
  /** Raw body offset of a shown one. */
  function rawAt(at: number): number {
    if (!laid) return at;
    const piece = laid.pieces.find((p) => at >= p.at && at <= p.at + p.length);
    return piece ? piece.raw + Math.min(piece.rawLength, at - piece.at) : -1;
  }
  function picked(pre: HTMLPreElement) {
    const selection = window.getSelection();
    if (!selection || !selection.rangeCount) return;
    const range = selection.getRangeAt(0);
    if (!pre.contains(range.startContainer) || !pre.contains(range.endContainer)) return;
    const start = offsetIn(pre, range.startContainer, range.startOffset), end = offsetIn(pre, range.endContainer, range.endOffset);
    if (pre === headPre) {
      const pick = start === end ? clickInHead(head.text, start) : null;
      if (pick) { onPick(pick); return; }
      if (end > start) {
        // A selection inside one line: as the right-click menu reads it.
        const sel = menuHeadSelection(head.text, start, end);
        if (sel) onPick({ selection: sel, text: head.text.slice(start, end) });
      }
      return;
    }
    if (!response.body) return;
    if (start === end) {
      const at = rawAt(start);
      const pick = at >= 0 ? clickInJson(raw, at, contentType) : null;
      if (pick) onPick(pick);
      return;
    }
    const sel = bodySelection(shown, raw, laid, start, end, contentType, !!response.bodyTruncated);
    if (sel) onPick({ selection: sel, text: shown.slice(start, end) });
  }
  function keyPick(event: KeyboardEvent, pre: HTMLPreElement) {
    if (event.key === "Enter") { event.preventDefault(); picked(pre); }
  }
</script>

<div class="response-pick">
  <p class="how dim">Select text, or click a header line or a JSON value, to use it.</p>
  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
  <pre class="head" bind:this={headPre} tabindex="0" role="document" aria-label="Status and headers: select or click to pick" onmouseup={() => headPre && picked(headPre)} onkeyup={(e) => headPre && keyPick(e, headPre)}>{#each headSegments as seg}{#if seg.cls}<mark class={seg.cls}>{seg.text}</mark>{:else}{seg.text}{/if}{/each}</pre>
  <div class="body-head">
    <span class="dim">Body{response.body !== null ? ` · ${response.body.length.toLocaleString()} characters` : ""}{response.bodyTruncated ? " · only the start was kept" : ""}</span>
    {#if laidOut}<button class="ghost" aria-pressed={pretty} onclick={() => (pretty = !pretty)}>{pretty ? "Show raw" : "Pretty print"}</button>{/if}
  </div>
  {#if response.body === null}<p class="dim note">{response.bodyNote ?? "No body."}</p>
  {:else}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
    <pre class="body" bind:this={bodyPre} tabindex="0" role="document" aria-label="Body: select or click to pick" onmouseup={() => bodyPre && picked(bodyPre)} onkeyup={(e) => bodyPre && keyPick(e, bodyPre)}>{#each bodySegments as seg}{#if seg.cls}<mark class={seg.cls}>{seg.text}</mark>{:else}{seg.text}{/if}{/each}</pre>
    {#if raw.length > MAX_SHOWN && !laid}<p class="dim note">The first {MAX_SHOWN.toLocaleString()} characters are shown; previews use the whole body.</p>{/if}
  {/if}
</div>

<style>
  .response-pick { display: flex; flex-direction: column; gap: 6px; min-width: 0; }
  .how { margin: 0; font-size: 11px; }
  pre { margin: 0; padding: 8px 10px; border: 1px solid var(--line); border-radius: 6px; background: var(--bg); font: 12px/1.55 var(--mono); white-space: pre-wrap; overflow-wrap: anywhere; overflow: auto; user-select: text; -webkit-user-select: text; cursor: text; }
  pre:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
  .head { max-height: 180px; }
  .body { max-height: 420px; background: color-mix(in srgb, var(--accent) 4%, var(--bg)); }
  .body-head { display: flex; justify-content: space-between; align-items: center; font-size: 11px; }
  .body-head button { font-size: 11px; padding: 2px 8px; }
  mark { color: inherit; border-radius: 2px; }
  mark.chosen { background: color-mix(in srgb, var(--ok) 38%, transparent); outline: 1px solid var(--ok); }
  mark.match { background: color-mix(in srgb, var(--accent) 22%, transparent); }
  mark.tested { background: color-mix(in srgb, var(--warn) 30%, transparent); }
  .note { font-size: 12px; margin: 0; }
  .dim { color: var(--dim); }
</style>
