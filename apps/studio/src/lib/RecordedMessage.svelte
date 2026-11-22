<script lang="ts">
  import LocalFind from "./LocalFind.svelte";
  // The recorded request or response of a recording: what it was, its headers and its body.
  import MessageBody from "./MessageBody.svelte";
  import type { Recorded, RecordedBody } from "./recorded";
  import type { ResponseActions } from "./response-actions";

  let { recorded, side, actions }: { recorded: Recorded; side: "request" | "response"; actions?: ResponseActions } = $props();

  const message = $derived(side === "request" ? recorded.request : recorded.response);
  const size = (bytes: number) => (bytes < 1024 ? `${bytes} B` : bytes < 1048576 ? `${(bytes / 1024).toFixed(1)} KiB` : `${(bytes / 1048576).toFixed(1)} MiB`);
  const bodyText = (body: RecordedBody | null): string | null => (!body ? null : body.text !== undefined ? body.text : null);
  const bodyNote = (body: RecordedBody | null): string => !body ? "" : body.binary ? `Binary body: ${size(body.size)}${body.mimeType ? ` of ${body.mimeType}` : ""}. It is kept in the store as a file and not shown here.` : body.omitted ? `The body (${size(body.size)}) is not in the store: ${body.omitted}.` : body.truncated ? `The body is ${size(body.size)}; its start is shown.` : "";
  const timings = $derived(recorded.timings ? ["total", "blocked", "dns", "connect", "ssl", "send", "wait", "receive"].filter((phase) => recorded.timings![phase] !== undefined).map((phase) => [phase, recorded.timings![phase]] as const) : []);
  const ms = (value: number) => (value >= 1000 ? `${(value / 1000).toFixed(2)} s` : `${value.toFixed(value >= 10 ? 0 : 1)} ms`);
  // A response's head starts with its status line, as a run's does, so the status can be
  // selected like any header.
  const head = $derived(side === "request"
    ? recorded.request.headers.join("\n")
    : [`${recorded.response.httpVersion && /^HTTP\//i.test(recorded.response.httpVersion) ? recorded.response.httpVersion.toUpperCase() : "HTTP/1.1"} ${recorded.response.status}${recorded.response.statusText ? ` ${recorded.response.statusText}` : ""}`, ...recorded.response.headers].join("\n"));
</script>

{#key side}<LocalFind label={"recorded "+side}>
<dl class="facts" class:request={side === "request"}>
  {#if side === "request"}
    <div><dt>Request</dt><dd>{recorded.request.method} {recorded.request.url}</dd></div>
  {:else}
    <div><dt>Status</dt><dd>{recorded.response.status} {recorded.response.statusText ?? ""}</dd></div>
  {/if}
  {#if message.httpVersion}<div><dt>Protocol</dt><dd>{message.httpVersion}</dd></div>{/if}
  {#if message.body}<div><dt>Body</dt><dd>{size(message.body.size)}{message.body.mimeType ? ` · ${message.body.mimeType}` : ""}</dd></div>{/if}
  {#if side === "response"}{#each timings as [phase, value]}<div><dt>{phase === "total" ? "Time" : phase}</dt><dd>{ms(value)}</dd></div>{/each}{/if}
</dl>
{#if bodyNote(message.body)}<p class="note">{bodyNote(message.body)}</p>{/if}
{#key side}<MessageBody label={side === "request" ? "Recorded request" : "Recorded response"} headers={head} body={bodyText(message.body)} bodyTruncated={!!message.body?.truncated} response={side === "response"} actions={side === "response" ? actions : undefined} />{/key}

</LocalFind>{/key}
<style>
  .facts { display: grid; grid-template-columns: repeat(auto-fit, minmax(120px, 1fr)); gap: 8px 16px; margin: 0 0 10px; padding: 10px; background: var(--bg); border: 1px solid var(--line); border-radius: 6px; }
  .facts dt { color: var(--dim); font-size: 11px; text-transform: capitalize; }
  .facts dd { margin: 2px 0 0; font: 12px/1.5 var(--mono); overflow-wrap: anywhere; user-select: text; -webkit-user-select: text; }
  .facts.request { grid-template-columns: minmax(0, 1fr); gap: 4px; }
  .facts.request > div { display: grid; grid-template-columns: 4rem minmax(0, 1fr); gap: 8px; align-items: baseline; }
  .facts.request dd { margin: 0; }
  .note { margin: 0 0 6px; padding: 6px 10px; border-radius: 6px; background: color-mix(in srgb, var(--warn) 12%, transparent); font-size: 12px; }
</style>
