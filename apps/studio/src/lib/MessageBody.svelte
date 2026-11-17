<script lang="ts">
  import { bodyFormat, layOutBody, type Laid } from './format-body';
  import ResponseMenu from './ResponseMenu.svelte';
  import { bodySelection, menuHeadSelection, type ResponseActions, type ResponseSelection } from './response-actions';
  import { headerValue } from './recorded';
  let { headers, body, label, actions, bodyTruncated = false }: {
    headers: string | null; body: string | null | undefined; label: string;
    /** For a response: what right-clicking selected text offers (assertions, extractors). */
    actions?: ResponseActions;
    /** The body shown is only the start of the body. */
    bodyTruncated?: boolean;
  } = $props();
  let formatted = $state<{ text: string; laid: Laid | null } | null>(null), pretty = $state(false), busy = $state(false), error = $state('');
  const format = $derived(body ? bodyFormat(body, headers ?? '') : null);
  async function toggle() {
    if (pretty) { pretty = false; return; }
    busy = true; error = '';
    try { formatted = await layOutBody(body ?? '', headers ?? ''); pretty = true; }
    catch { error = 'Cannot format this body. It may be incomplete or invalid; the original data is shown.'; }
    finally { busy = false; }
  }

  const headText = $derived(headers?.trimEnd() || '');
  const bodyText = $derived(pretty ? formatted?.text ?? '' : body || '');
  let headPre = $state<HTMLPreElement>(), bodyPre = $state<HTMLPreElement>();
  let menu = $state<{ x: number; y: number; selection: ResponseSelection | { part: 'headerName'; name: string } | null; text: string; why?: string } | null>(null);

  /** The part of `range` inside `pre`, as offsets of `pre`'s text: a selection that starts
   * before it or runs past it (a triple-click, a drag beyond the end) is cut to it. */
  function within(pre: HTMLElement, range: Range): { start: number; end: number } | null {
    const all = document.createRange();
    all.selectNodeContents(pre);
    if (range.compareBoundaryPoints(Range.END_TO_START, all) >= 0 || range.compareBoundaryPoints(Range.START_TO_END, all) <= 0) return null;
    const length = all.toString().length;
    const offset = (node: Node, at: number) => { const r = document.createRange(); r.selectNodeContents(pre); r.setEnd(node, at); return r.toString().length; };
    const start = range.compareBoundaryPoints(Range.START_TO_START, all) <= 0 ? 0 : offset(range.startContainer, range.startOffset);
    const end = range.compareBoundaryPoints(Range.END_TO_END, all) >= 0 ? length : offset(range.endContainer, range.endOffset);
    return end > start ? { start, end } : null;
  }
  // Right-click on selected text of a response offers what can be made of it, in the headers
  // and in the body alike; without a selection the usual menu stays.
  function contextMenu(event: MouseEvent) {
    if (!actions) return;
    const picked = window.getSelection();
    if (!picked || picked.isCollapsed || !picked.rangeCount) return;
    const range = picked.getRangeAt(0);
    // The block right-clicked first, then the other one the selection reaches into.
    const target = event.target as Node | null;
    const order = [headPre, bodyPre].filter((el): el is HTMLPreElement => !!el).sort((a) => (target && a.contains(target) ? -1 : 1));
    let pre: HTMLPreElement | undefined, span: { start: number; end: number } | null = null;
    for (const el of order) { span = within(el, range); if (span) { pre = el; break; } }
    if (!pre || !span) return;
    const { start, end } = span;
    let selection: ResponseSelection | { part: 'headerName'; name: string } | null = null;
    let text: string, why: string | undefined;
    if (pre === headPre) {
      if (!headers?.trim()) return;
      text = headText.slice(start, end);
      selection = menuHeadSelection(headText, start, end);
      // A selection widened to a header's value (name and value, a line with its break) checks the value.
      if (selection?.part === 'header') text = selection.value.slice(selection.start, selection.end);
      if (!selection) why = 'Select text within one header line to add an assertion or an extractor.';
    } else {
      if (!body) return;
      text = bodyText.slice(start, end);
      const contentType = headerValue(headText.split(/\r?\n/), 'content-type');
      // What the selection is in the body as received: checks and extractors work on that.
      selection = bodySelection(bodyText, body, pretty ? formatted?.laid ?? null : null, start, end, contentType, bodyTruncated);
      if (!selection) why = 'Only layout is selected.';
    }
    event.preventDefault();
    menu = { x: event.clientX, y: event.clientY, selection, text, why };
  }
</script>
<section aria-label={label} oncontextmenu={contextMenu}>
  <h5>Headers</h5>
  <pre bind:this={headPre}>{headText || 'No headers captured.'}</pre>
  <div class="heading"><h5>Body</h5><button class="ghost" disabled={!body || !format || busy} aria-pressed={pretty} onclick={toggle} title={format ? 'Format the displayed body without changing the recorded data' : 'Supports JSON, HTML, JavaScript, CSS and form data'}>{busy ? 'Formatting…' : pretty ? 'Show raw' : 'Pretty print'}</button></div>
  {#if error}<p role="alert">{error}</p>{/if}
  <pre class="body" bind:this={bodyPre}>{bodyText || 'No body captured.'}</pre>
  {#if actions}<p class="hint dim">Select text in a header or the body and right-click to add an assertion or an extractor.</p>{/if}
</section>
{#if menu && actions}<ResponseMenu {...menu} {actions} onClose={() => (menu = null)} />{/if}
<style>
  .heading { display:flex; justify-content:space-between; align-items:center; margin-top:16px; }
  h5 { color:var(--dim); margin:8px 0; font-size:11px; text-transform:uppercase; letter-spacing:.06em; }
  button { font-size:12px; }
  pre { white-space:pre-wrap; overflow-wrap:anywhere; font:12px/1.6 var(--mono); margin:0; padding:12px; border:1px solid var(--line); border-radius:6px; background:var(--bg); user-select:text; -webkit-user-select:text; }
  .body { background:color-mix(in srgb,var(--accent) 4%,var(--bg)); }
  p { color:var(--warn); font-size:12px; }
  p.hint { color:var(--dim); font-size:11px; margin:6px 0 0; }
</style>
