<script lang="ts">
  import { bodyFormat, layOutBody, prettyJson, type Laid } from './format-body';
  import { BODY_PAGE, bodyPage, htmlPreview, looksBinary, responseViewFormat, type ResponseImage } from './response-view';
  import ResponseMenu from './ResponseMenu.svelte';
  import { bodySelection, menuHeadSelection, type ResponseActions, type ResponseSelection } from './response-actions';
  import { headerValue } from './recorded';
  let { headers, body, label, actions, bodyTruncated = false, response = false, image, showHeaders = true }: {
    headers: string | null; body: string | null | undefined; label: string;
    /** For a response: what right-clicking selected text offers (assertions, extractors). */
    actions?: ResponseActions;
    /** The body shown is only the start of the body. */
    bodyTruncated?: boolean;
    response?: boolean;
    showHeaders?: boolean;
    image?: ResponseImage | null;
  } = $props();
  let formatted = $state<{ text: string; laid: Laid | null } | null>(null), pretty = $state(false), busy = $state(false), error = $state('');
  // Binary data is megabytes of noise as text: it is shown only when asked for.
  let asText = $state(false);
  const hidden = $derived(!image && !!body && !asText && looksBinary(body));
  const format = $derived(!response && body && !hidden ? bodyFormat(body, headers ?? '') : null);
  /** Lets the window paint (a busy label, the click itself) before long work on a large body. */
  const settle = () => (body && body.length > BODY_PAGE ? new Promise<void>((done) => requestAnimationFrame(() => setTimeout(done))) : Promise.resolve());
  async function toggle() {
    if (pretty) { pretty = false; page = 0; return; }
    busy = true; error = '';
    await settle();
    try { formatted = await layOutBody(body ?? '', headers ?? ''); pretty = true; page = 0; }
    catch { error = 'Cannot format this body. It may be incomplete or invalid; the original data is shown.'; }
    finally { busy = false; }
  }

  const headText = $derived(headers?.trimEnd() || '');
  const contentType = $derived(headerValue(headText.split(/\r?\n/), 'content-type'));
  const responseFormat = $derived(response && !image && body && !hidden ? responseViewFormat(body, contentType) : null);
  let view = $state<'text' | 'html' | 'json'>('text');
  let imageFailed = $state(false);
  const viewOption = $derived(responseFormat === 'json' && bodyTruncated ? null : responseFormat);
  const renderedHtml = $derived(view === 'html' && body ? htmlPreview(body) : '');
  let json = $state.raw<Laid | null>(null);
  async function show(next: 'text' | 'html' | 'json') {
    if (next === 'json') {
      busy = true;
      await settle();
      try { json = prettyJson(body ?? ''); } catch { json = null; }
      busy = false;
    } else json = null;
    view = next; page = 0;
  }
  const imageSrc = $derived(image?.base64 && /^image\/[a-z0-9.+-]+$/i.test(image.mimeType) ? `data:${image.mimeType};base64,${image.base64}` : null);
  const bodyText = $derived(json?.text ?? (pretty ? formatted?.text ?? '' : body || ''));
  // A large body is on screen one part at a time, so opening it costs the same at any size.
  let page = $state(0);
  const part = $derived(bodyPage(bodyText, page));
  let copied = $state(false);
  function copyAll() { void navigator.clipboard?.writeText(bodyText).then(() => { copied = true; setTimeout(() => (copied = false), 1500); }).catch(() => {}); }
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
      // The block holds one part of the body: its offsets start at that part.
      const from = part.from + start, to = part.from + end;
      text = bodyText.slice(from, to);
      // What the selection is in the body as received: checks and extractors work on that.
      selection = bodySelection(bodyText, body, json ?? (pretty ? formatted?.laid ?? null : null), from, to, contentType, bodyTruncated);
      if (!selection) why = 'Only layout is selected.';
    }
    event.preventDefault();
    menu = { x: event.clientX, y: event.clientY, selection, text, why };
  }
</script>
<section aria-label={label} oncontextmenu={contextMenu}>
  {#if showHeaders}
    <h5>Headers</h5>
    <pre bind:this={headPre}>{headText || 'No headers captured.'}</pre>
  {/if}
  <div class="heading">
    <h5>Body</h5>
    {#if viewOption}
      {#if view === 'text'}
        <button class="ghost" disabled={busy} onclick={() => { if (viewOption) void show(viewOption); }}>{busy ? 'Formatting…' : viewOption === 'html' ? 'HTML View' : 'JSON View'}</button>
      {:else}
        <button class="ghost" onclick={() => void show('text')}>Text View</button>
      {/if}
    {:else if format}
      <button class="ghost" disabled={busy} aria-pressed={pretty} onclick={toggle}>{busy ? 'Formatting…' : pretty ? 'Show raw' : 'Pretty print'}</button>
    {/if}
  </div>
  {#if error}<p role="alert">{error}</p>{/if}
  {#if image}
    {#if imageSrc && !imageFailed}
      <img class="image" src={imageSrc} alt="Response body" onerror={() => imageFailed = true} />
    {:else}
      <p class="hint">{imageFailed ? 'The captured image could not be displayed.' : 'No image data captured.'}</p>
    {/if}
  {:else if renderedHtml}
    <iframe title="HTML response" sandbox="" srcdoc={renderedHtml}></iframe>
  {:else if hidden}
    <div class="binary">
      <span>Binary data{contentType ? ` (${contentType.split(';', 1)[0].trim()})` : ''}. It is not shown as text.</span>
      <button class="ghost" onclick={() => (asText = true)}>Show as text</button>
    </div>
  {:else}
    {#if view === 'json' && !json}<p role="alert">This JSON could not be formatted.</p>{/if}
    {#if part.pages > 1}
      <div class="pager" role="group" aria-label="Parts of the body">
        <span>Part {part.from / BODY_PAGE + 1} of {part.pages} · {bodyText.length.toLocaleString()} characters</span>
        <button class="ghost" disabled={part.from === 0} onclick={() => (page = 0)}>First</button>
        <button class="ghost" disabled={part.from === 0} onclick={() => (page = part.from / BODY_PAGE - 1)}>Previous</button>
        <button class="ghost" disabled={part.from / BODY_PAGE + 1 >= part.pages} onclick={() => (page = part.from / BODY_PAGE + 1)}>Next</button>
        <button class="ghost" disabled={part.from / BODY_PAGE + 1 >= part.pages} onclick={() => (page = part.pages - 1)}>Last</button>
        <button class="ghost" onclick={copyAll} title="Copy the whole body, every part of it">{copied ? 'Copied' : 'Copy all'}</button>
      </div>
    {/if}
    <pre class="body" bind:this={bodyPre}>{part.text || 'No body captured.'}</pre>
  {/if}
  {#if actions && !hidden}<p class="hint dim">Select text {image || renderedHtml ? 'in a header' : 'in a header or the body'} and right-click to add an assertion or an extractor.</p>{/if}
</section>
{#if menu && actions}<ResponseMenu {...menu} {actions} onClose={() => (menu = null)} />{/if}
<style>
  .heading { display:flex; justify-content:space-between; align-items:center; margin-top:16px; }
  h5 { color:var(--dim); margin:8px 0; font-size:11px; text-transform:uppercase; letter-spacing:.06em; }
  button { font-size:12px; }
  pre { white-space:pre-wrap; overflow-wrap:anywhere; font:12px/1.6 var(--mono); margin:0; padding:12px; border:1px solid var(--line); border-radius:6px; background:var(--bg); user-select:text; -webkit-user-select:text; }
  .body { background:color-mix(in srgb,var(--accent) 4%,var(--bg)); }
  .image { display:block; max-width:100%; max-height:55vh; object-fit:contain; }
  iframe { display:block; width:100%; height:35vh; border:1px solid var(--line); border-radius:6px; background:white; }
  p { color:var(--warn); font-size:12px; }
  p.hint { color:var(--dim); font-size:11px; margin:6px 0 0; }
  .binary, .pager { display:flex; flex-wrap:wrap; align-items:center; gap:8px; color:var(--dim); font-size:12px; }
  .binary { padding:12px; border:1px solid var(--line); border-radius:6px; background:var(--bg); justify-content:space-between; }
  .pager { margin:0 0 6px; }
  .pager span { margin-right:auto; }
</style>
