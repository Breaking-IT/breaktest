<script lang="ts">
  import type { Recorded } from "./recorded";
  let { recorded, standalone }: { recorded: Recorded; standalone?: "websocket" | "sse" } = $props();
  const kinds: Record<number,string> = {1:"Text",2:"Binary",8:"Close",9:"Ping",10:"Pong"};
  const start = $derived(Date.parse(recorded.startedAt ?? ""));
  const hasMessages = $derived(!!(recorded.webSocketMessages?.length || recorded.webSocketMessagesTruncated));
  const hasEvents = $derived(!!(recorded.serverSentEvents?.length || recorded.serverSentEventsTruncated));
  function preview(data:string, binary:boolean) {
    if (!binary) return data.slice(0,512) + (data.length>512 ? "…" : "");
    try { return Array.from(atob(data.slice(0,256)),c=>c.charCodeAt(0).toString(16).padStart(2,"0")).join(" ") + (data.length>256?" …":""); }
    catch { return data.slice(0,256); }
  }
</script>

{#snippet messages()}
    {#if recorded.webSocketMessagesTruncated}<p>The recording limit was reached or part of the stream could not be decoded.</p>{/if}
    <table aria-label="Recorded WebSocket messages"><thead><tr><th>Offset (ms)</th><th>Direction</th><th>Type</th><th>Payload preview</th></tr></thead><tbody>
      {#each recorded.webSocketMessages ?? [] as msg}
        <tr><td>{Number.isFinite(start) ? (msg.time*1000-start).toFixed(3) : "—"}</td><td>{msg.type}</td><td>{kinds[msg.opcode] ?? msg.opcode}</td><td><code>{preview(msg.data,msg.opcode!==1 || msg._encoding==="base64")}</code></td></tr>
      {/each}
    </tbody></table>
{/snippet}

{#snippet events()}
    {#if recorded.serverSentEventsTruncated}<p>Part of the event stream could not be captured.</p>{/if}
    <table aria-label="Recorded SSE events"><thead><tr><th>Offset (ms)</th><th>Event</th><th>Event ID</th><th>Data preview</th></tr></thead><tbody>
      {#each recorded.serverSentEvents ?? [] as event}
        <tr><td>{Number.isFinite(start) ? (event.time*1000-start).toFixed(3) : "—"}</td><td>{event.event}</td><td>{event.id}</td><td><code>{preview(event.data,false)}</code></td></tr>
      {/each}
    </tbody></table>
{/snippet}

{#if standalone === "websocket"}
  {#if hasMessages}{@render messages()}{:else}<p class="dim">No WebSocket messages in this recording.</p>{/if}
{:else if standalone === "sse"}
  {#if hasEvents}{@render events()}{:else}<p class="dim">No SSE events in this recording.</p>{/if}
{:else}
  {#if hasMessages}
    <details>
      <summary>Recorded messages ({recorded.webSocketMessages?.length ?? 0})</summary>
      {@render messages()}
    </details>
  {/if}
  {#if hasEvents}
    <details>
      <summary>Recorded events ({recorded.serverSentEvents?.length ?? 0})</summary>
      {@render events()}
    </details>
  {/if}
{/if}
<style>
  details { margin: 8px 0; max-height: 26rem; overflow:auto }
  table { width: 100%; border-collapse: collapse; }
  th, td { border: 1px solid var(--line); text-align: left; vertical-align: top; padding: 6px 8px; }
  th { background: var(--raised); }
  th:first-child, td:first-child { white-space: nowrap; }
  td { overflow-wrap: anywhere; }
  code { white-space:pre-wrap; overflow-wrap:anywhere }
</style>
