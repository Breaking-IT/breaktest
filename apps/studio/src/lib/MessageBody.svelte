<script lang="ts">
  import { bodyFormat, formatBody } from './format-body';
  let { headers, body, label }: { headers: string | null; body: string | null | undefined; label: string } = $props();
  let formatted = $state<string | null>(null), pretty = $state(false), busy = $state(false), error = $state('');
  const format = $derived(body ? bodyFormat(body, headers ?? '') : null);
  async function toggle() {
    if (pretty) { pretty = false; return; }
    busy = true; error = '';
    try { formatted = await formatBody(body ?? '', headers ?? ''); pretty = true; }
    catch { error = 'Cannot format this body. It may be incomplete or invalid; the original data is shown.'; }
    finally { busy = false; }
  }
</script>
<section aria-label={label}>
  <h5>Headers</h5>
  <pre>{headers?.trimEnd() || 'No headers captured.'}</pre>
  <div class="heading"><h5>Body</h5><button class="ghost" disabled={!body || !format || busy} aria-pressed={pretty} onclick={toggle} title={format ? 'Format the displayed body without changing the recorded data' : 'Supports JSON, HTML, JavaScript, CSS and form data'}>{busy ? 'Formatting…' : pretty ? 'Show raw' : 'Pretty print'}</button></div>
  {#if error}<p role="alert">{error}</p>{/if}
  <pre class="body">{pretty ? formatted : body || 'No body captured.'}</pre>
</section>
<style>
  .heading { display:flex; justify-content:space-between; align-items:center; margin-top:16px; }
  h5 { color:var(--dim); margin:8px 0; font-size:11px; text-transform:uppercase; letter-spacing:.06em; }
  button { font-size:12px; }
  pre { white-space:pre-wrap; overflow-wrap:anywhere; font:12px/1.6 var(--mono); margin:0; padding:12px; border:1px solid var(--line); border-radius:6px; background:var(--bg); }
  .body { background:color-mix(in srgb,var(--accent) 4%,var(--bg)); }
  p { color:var(--warn); font-size:12px; }
</style>
