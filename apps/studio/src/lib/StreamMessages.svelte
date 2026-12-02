<script lang="ts">
  // What a WebSocket or an event stream carried in a validation, in order: when (from the
  // socket's start), which way, what kind, how big and a preview; a row opens to the whole
  // message (JSON pretty-printed, binary as hex). The socket's close and what was not kept say so.
  import { messageType, offsetText, prettyText, previewText, type Trail } from "./stream-trail";

  let { trail, start = null }: {
    trail: Trail;
    /** The handshake's start, on the clock of the messages; none: the first message's. */
    start?: number | null;
  } = $props();

  const origin = $derived(start ?? trail.messages.find((m) => !m.dropped)?.at ?? 0);
  const sse = $derived(trail.kind === "sse");
  const noun = $derived(sse ? "events" : "messages");
  const count = $derived(trail.messages.filter((m) => !m.dropped).length);
  const dropped = $derived(trail.messages.some((m) => m.dropped));
  const cut = $derived(trail.messages.some((m) => m.truncated));
  let open = $state(new Set<number>());
  function toggle(i: number) {
    const next = new Set(open);
    if (!next.delete(i)) next.add(i);
    open = next;
  }
  const bytes = (n: number) => (n < 1024 ? `${n} B` : `${(n / 1024).toFixed(1)} KiB`);
</script>

<div class="trail" aria-label={sse ? "Server-sent events" : "WebSocket messages"}>
  <p class="head dim">{count} {count === 1 ? noun.slice(0, -1) : noun}{#if trail.closedAt == null && !sse}{" · "}still open{/if}</p>
  {#if dropped}<p class="note warn">The engine keeps the first {count.toLocaleString()} {noun} of a {sse ? "stream" : "socket"}: later ones were not captured.</p>{/if}
  {#if trail.cut}<p class="note warn">This window kept no more {noun}: its limit was reached.</p>{/if}
  {#if cut}<p class="note dim">Long {noun} are cut short here (marked “cut”); the first part is shown.</p>{/if}
  {#if !trail.messages.length}<p class="dim">No {noun} {trail.closedAt != null ? "went over this socket" : "so far"}.</p>{/if}
  <ol>
    {#each trail.messages as m, i (i)}
      {#if m.dropped}
        <li class="marker warn">{m.direction ? m.direction + " " : ""}{noun} past the limit were not captured</li>
      {:else}
        {@const dir = m.direction ?? "received"}
        {@const shown = open.has(i)}
        <li class:open={shown}>
          <button class="row" aria-expanded={shown} onclick={() => toggle(i)} title={shown ? "Hide the whole message" : "Show the whole message"}>
            <span class="at dim">{offsetText(m.at, origin)}</span>
            <span class="dir {dir}" title={dir === "sent" ? "Sent by the page" : "Received by the page"}>{sse ? "↓" : dir === "sent" ? "↑ sent" : "↓ received"}</span>
            <span class="kind dim">{sse ? m.eventName : messageType(m)}</span>
            <span class="size dim">{bytes(m.size)}</span>
            <span class="preview">{previewText(m)}{#if m.truncated}<em class="cutmark"> cut</em>{/if}</span>
          </button>
          {#if shown}
            {@const p = prettyText(m)}
            <pre class="full" class:json={p.json} tabindex="-1">{p.text}</pre>
            {#if sse && m.eventId}<p class="dim ident">id {m.eventId}</p>{/if}
          {/if}
        </li>
      {/if}
    {/each}
  </ol>
  {#if trail.closedAt != null}<p class="closed"><span class="dim">{offsetText(trail.closedAt, origin)}</span> {sse ? "Stream" : "Socket"} closed</p>{/if}
</div>

<style>
  .trail { font-size: 12px; }
  p { margin: 4px 0; }
  .note.warn { color: var(--bad); }
  ol { list-style: none; margin: 4px 0; padding: 0; border: 1px solid var(--line); border-radius: 4px; }
  li { border-top: 1px solid var(--line); }
  li:first-child { border-top: 0; }
  li.open { background: var(--raised); }
  .row { display: grid; grid-template-columns: 4.5rem 6rem 3.5rem 4.5rem 1fr; gap: 8px; align-items: baseline; width: 100%; text-align: left; background: none; border: 0; padding: 4px 8px; color: inherit; font: inherit; cursor: pointer; }
  .row:hover { background: var(--raised); }
  .at, .size { font-variant-numeric: tabular-nums; white-space: nowrap; }
  .dir { font-weight: 600; white-space: nowrap; }
  .dir.sent { color: var(--accent); }
  .dir.received { color: var(--ok); }
  .preview { font-family: var(--mono, ui-monospace, monospace); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0; }
  .cutmark { color: var(--dim); font-style: normal; font-family: inherit; }
  .full { margin: 0; padding: 6px 8px 8px 8px; max-height: 20rem; overflow: auto; white-space: pre-wrap; overflow-wrap: anywhere; user-select: text; font-family: var(--mono, ui-monospace, monospace); border-top: 1px dashed var(--line); }
  .marker { padding: 4px 8px; font-style: italic; }
  .ident { margin: 0; padding: 0 8px 6px; }
  .closed { margin: 6px 0 0; padding: 0 8px; font-weight: 600; }
</style>
