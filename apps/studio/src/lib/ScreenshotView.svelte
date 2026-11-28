<script lang="ts">
  // A browser transaction's screenshot in the inspector: the page as the transaction ended,
  // scaled to fit with its real size stated, at full size on a click; for a failed one the
  // error and the page's URL with it.
  import type { Screenshot } from "./backend";
  let { screenshot, error = null, url = null, failed = false }: { screenshot: Screenshot; error?: string | null; url?: string | null; failed?: boolean } = $props();

  const size = (bytes: number) => (bytes >= 1048576 ? `${(bytes / 1048576).toFixed(1)} MB` : bytes >= 1024 ? `${(bytes / 1024).toFixed(1)} KB` : `${bytes} B`);
  const kind = $derived(screenshot.mimeType.replace(/^image\//, "").toUpperCase());
  const src = $derived(screenshot.base64 && /^image\/[a-z0-9.+-]+$/i.test(screenshot.mimeType) ? `data:${screenshot.mimeType};base64,${screenshot.base64}` : null);
  let full = $state(false);
  let broken = $state(false);
  let closeButton = $state<HTMLButtonElement>();
  $effect(() => { if (full) closeButton?.focus(); });
</script>

{#if failed && (error || url)}
  <div class="failure">
    {#if error}<pre class="error">{error}</pre>{/if}
    {#if url}<p><span class="dim">Page</span> <span class="url">{url}</span></p>{/if}
  </div>
{/if}
<p class="caption dim">The page as the transaction ended · {screenshot.width} × {screenshot.height} · {kind} · {size(screenshot.size)}</p>
{#if src && !broken}
  <button class="frame" onclick={() => (full = true)} title="View at full size" aria-label={`View the screenshot at full size, ${screenshot.width} by ${screenshot.height} pixels`}>
    <img {src} alt="The page as the transaction ended" width={screenshot.width} height={screenshot.height} onerror={() => (broken = true)} />
  </button>
  <p class="hint dim">Click the image to view it at full size.</p>
{:else if broken}
  <p class="note">The screenshot could not be displayed.</p>
{:else}
  <p class="note">This screenshot is {size(screenshot.size)}, more than the 1 MiB a validation shows: it is not shown here.</p>
{/if}

{#if full && src}
  <div class="overlay" role="dialog" aria-modal="true" aria-label="Screenshot at full size" tabindex="-1" onkeydown={(event) => { if (event.key === "Escape") { event.stopPropagation(); full = false; } }}>
    <div class="bar"><span class="dim">{screenshot.width} × {screenshot.height} · actual size</span><button bind:this={closeButton} onclick={() => (full = false)}>Close <kbd>Esc</kbd></button></div>
    <div class="scroll"><img {src} alt="The page as the transaction ended, at full size" width={screenshot.width} height={screenshot.height} /></div>
  </div>
{/if}

<style>
  .failure { margin-bottom: 10px; }
  .failure p { margin: 6px 0 0; font-size: 12px; }
  .url { font: 12px var(--mono); overflow-wrap: anywhere; user-select: text; }
  pre.error { margin: 0; font: 12px/1.5 var(--mono); white-space: pre-wrap; word-break: break-word; color: var(--bad); background: var(--bg); border: 1px solid var(--line); border-radius: 6px; padding: 8px 10px; }
  .caption { margin: 0 0 6px; font-size: 11px; font-variant-numeric: tabular-nums; }
  .frame { display: block; padding: 0; border: 1px solid var(--line); border-radius: 4px; background: var(--bg); cursor: zoom-in; max-width: 100%; }
  .frame img { display: block; max-width: 100%; height: auto; max-height: 60vh; object-fit: contain; }
  .hint { font-size: 11px; margin: 6px 0 0; }
  .note { font-size: 12px; color: var(--warn); }
  .overlay { position: fixed; inset: 0; z-index: 50; display: flex; flex-direction: column; background: var(--bg); }
  .bar { flex: none; display: flex; align-items: center; justify-content: space-between; gap: 8px; padding: 6px 12px; border-bottom: 1px solid var(--line); background: var(--panel); font-size: 12px; }
  .scroll { flex: 1; overflow: auto; padding: 12px; }
  .scroll img { display: block; max-width: none; }
</style>
