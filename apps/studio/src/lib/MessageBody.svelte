<script lang="ts">
  import { bodyFormat, formatBody } from './format-body';
  import ResponseMenu from './ResponseMenu.svelte';
  import { rawOffsets, selectionInHead, type ResponseActions, type ResponseSelection } from './response-actions';
  import { headerValue } from './recorded';
  let { headers, body, label, actions, bodyTruncated = false }: {
    headers: string | null; body: string | null | undefined; label: string;
    /** For a response: what right-clicking selected text offers (assertions, extractors). */
    actions?: ResponseActions;
    /** The body shown is only the start of the body. */
    bodyTruncated?: boolean;
  } = $props();
  let formatted = $state<string | null>(null), pretty = $state(false), busy = $state(false), error = $state('');
  const format = $derived(body ? bodyFormat(body, headers ?? '') : null);
  async function toggle() {
    if (pretty) { pretty = false; return; }
    busy = true; error = '';
    try { formatted = await formatBody(body ?? '', headers ?? ''); pretty = true; }
    catch { error = 'Cannot format this body. It may be incomplete or invalid; the original data is shown.'; }
    finally { busy = false; }
  }

  const headText = $derived(headers?.trimEnd() || '');
  const bodyText = $derived(pretty ? formatted ?? '' : body || '');
  let headPre = $state<HTMLPreElement>(), bodyPre = $state<HTMLPreElement>();
  let menu = $state<{ x: number; y: number; selection: ResponseSelection | { part: 'headerName'; name: string }; text: string } | null>(null);

  /** The offset in `pre`'s text of a point in it. */
  function offsetIn(pre: HTMLElement, node: Node, offset: number): number {
    const range = document.createRange();
    range.selectNodeContents(pre);
    range.setEnd(node, offset);
    return range.toString().length;
  }
  // Right-click on selected text of a response offers what can be made of it; without a
  // selection the usual menu stays.
  function contextMenu(event: MouseEvent) {
    if (!actions) return;
    const picked = window.getSelection();
    if (!picked || picked.isCollapsed || !picked.rangeCount) return;
    const range = picked.getRangeAt(0);
    const pre = [headPre, bodyPre].find((el) => el && el.contains(range.startContainer) && el.contains(range.endContainer));
    if (!pre) return;
    const start = offsetIn(pre, range.startContainer, range.startOffset), end = offsetIn(pre, range.endContainer, range.endOffset);
    if (end <= start) return;
    let selection: ResponseSelection | { part: 'headerName'; name: string } | null = null;
    let text: string;
    if (pre === headPre) {
      if (!headers?.trim()) return;
      text = headText.slice(start, end);
      selection = selectionInHead(headText, start, end);
    } else {
      if (!body) return;
      text = bodyText.slice(start, end);
      const raw = rawOffsets(bodyText, body, start, end);
      const contentType = headerValue(headText.split(/\r?\n/), 'content-type');
      selection = raw ? { part: 'body', body, start: raw.start, end: raw.end, contentType, truncated: bodyTruncated } : null;
      // Text the layout added (indentation) is not in the body: only a `contains` check fits.
      if (!raw && text.trim()) selection = { part: 'body', body: text, start: 0, end: 0, contentType };
    }
    if (!selection) return;
    event.preventDefault();
    menu = { x: event.clientX, y: event.clientY, selection, text };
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
