<script lang="ts">
  // What was recorded for a request, on its own or against the response of a validation run.
  import DiffView from "./DiffView.svelte";
  import MessageBody from "./MessageBody.svelte";
  import type { Backend, Sample } from "./backend";
  import { changes, diffRecording, volatileHeader, type Recorded, type RecordedBody } from "./recorded";

  let { api, plan, sample, initial = "diff", onClose }: { api: Backend; plan: string; sample: Sample; initial?: "diff" | "response" | "request"; onClose: () => void } = $props();

  // svelte-ignore state_referenced_locally
  let view = $state<"diff" | "response" | "request">(initial);
  let layout = $state<"split" | "unified">("split");
  let recorded = $state<Recorded | null>(null);
  let error = $state("");
  let dialog = $state<HTMLDivElement>();
  const views = [["diff", "Compare with this run"], ["response", "Recorded response"], ["request", "Recorded request"]] as const;

  $effect(() => {
    const id = sample.rec;
    recorded = null; error = "";
    if (!id) return;
    api.recordedRead(plan, id).then((read) => { if (sample.rec === id) recorded = read; }, (problem) => { if (sample.rec === id) error = String(problem); });
  });
  $effect(() => { dialog?.focus(); });

  const diff = $derived(recorded ? diffRecording(recorded, { status: sample.status, responseHeaders: sample.responseHeaders, responseBody: sample.responseBody, decodedBytes: sample.responseStats?.decodedBytes }) : null);
  const headerChanges = $derived(diff ? changes(diff.headers) : 0);
  const size = (bytes: number) => (bytes < 1024 ? `${bytes} B` : bytes < 1048576 ? `${(bytes / 1024).toFixed(1)} KiB` : `${(bytes / 1048576).toFixed(1)} MiB`);
  const bodyText = (body: RecordedBody | null): string | null => !body ? null : body.text !== undefined ? body.text : null;
  const bodyNote = (body: RecordedBody | null): string => !body ? "" : body.binary ? `Binary body: ${size(body.size)}${body.mimeType ? ` of ${body.mimeType}` : ""}. It is kept in the store as a file and not shown here.` : body.omitted ? `The body (${size(body.size)}) is not in the store: ${body.omitted}.` : body.truncated ? `The body is ${size(body.size)}; its start is shown.` : "";
  const timings = $derived(recorded?.timings ? ["total", "blocked", "dns", "connect", "ssl", "send", "wait", "receive"].filter((phase) => recorded!.timings![phase] !== undefined).map((phase) => [phase, recorded!.timings![phase]] as const) : []);
  const ms = (value: number) => (value >= 1000 ? `${(value / 1000).toFixed(2)} s` : `${value.toFixed(value >= 10 ? 0 : 1)} ms`);
</script>

<div class="backdrop" role="presentation" onclick={(event) => { if (event.target === event.currentTarget) onClose(); }}>
  <div class="dialog" role="dialog" aria-modal="true" aria-label={`Recording of ${sample.name}`} tabindex="-1" bind:this={dialog} onkeydown={(event) => { if (event.key === "Escape") { event.stopPropagation(); onClose(); } }}>
    <header>
      <div class="title">
        <h3>{sample.name}</h3>
        <span class="dim small">Recording <span class="mono">{sample.rec}</span>{[recorded?.source ? `from ${recorded.source}` : "", recorded?.startedAt ? recorded.startedAt.replace("T", " ").replace(/\.\d+/, "").replace(/Z$/, " UTC") : ""].filter(Boolean).map((part) => ` · ${part}`).join("")}</span>
      </div>
      <div class="views" role="tablist" aria-label="What to show">
        {#each views as [id, name]}<button role="tab" aria-selected={view === id} class:on={view === id} onclick={() => (view = id)}>{name}</button>{/each}
      </div>
      <button class="ghost" onclick={onClose} aria-label="Close">✕</button>
    </header>

    <div class="content">
      {#if error}
        <p class="bad" role="alert">{error}</p>
        <p class="dim">The request names the recording <span class="mono">{sample.rec}</span>, but the store beside the plan does not have it. Recordings are written when a HAR file is imported.</p>
      {:else if !recorded || !diff}
        <p class="dim" role="status">Reading the recording…</p>
      {:else if view === "diff"}
        <div class="summary" class:differs={diff.differences > 0}>
          <strong>{diff.differences === 0 ? "This run answered as recorded" : `${diff.differences} difference${diff.differences === 1 ? "" : "s"} from the recording`}</strong>
          <span class="dim small">{diff.differences === 0 && headerChanges ? "Only headers that change with every run differ." : "Headers that change with every run (dates, cookies, ids) are shown dimmed and not counted."}</span>
          <span class="spacer"></span>
          <div class="views small" role="group" aria-label="Layout">
            <button class:on={layout === "split"} aria-pressed={layout === "split"} onclick={() => (layout = "split")}>Side by side</button>
            <button class:on={layout === "unified"} aria-pressed={layout === "unified"} onclick={() => (layout = "unified")}>Unified</button>
          </div>
        </div>

        <h5>Status</h5>
        <div class="status" class:differs={!diff.status.same}>
          <span><span class="dim">Recorded</span> <b>{diff.status.recorded}</b></span>
          <span><span class="dim">This run</span> <b>{diff.status.executed}</b></span>
          <span class={diff.status.same ? "ok" : "bad"}>{diff.status.same ? "✓ same" : "✕ differs"}</span>
        </div>

        <h5>Headers <span class="count">{headerChanges === 0 ? "same" : `${headerChanges} line${headerChanges === 1 ? "" : "s"} differ`}</span></h5>
        <DiffView lines={diff.headers} {layout} label="Response headers, recorded against this run" dim={volatileHeader} />
        <p class="dim small">Names are in lower case and sorted, so order and case are not differences.</p>

        <h5>Body <span class="count">{diff.body.same === true ? "same" : diff.body.same === false ? (diff.body.lines ? `${changes(diff.body.lines)} line${changes(diff.body.lines) === 1 ? "" : "s"} differ` : "differs") : "not compared"}{#if diff.body.format !== "text"} · laid out as {diff.body.format === "markup" ? "XML / HTML" : diff.body.format === "json" ? "JSON, keys sorted" : "form fields"}{/if}</span></h5>
        {#each diff.body.notes as note}<p class="note">{note}</p>{/each}
        {#if diff.body.lines}<DiffView lines={diff.body.lines} {layout} label="Response body, recorded against this run" />{/if}
      {:else}
        {@const side = view === "request" ? recorded.request : recorded.response}
        <dl class="facts">
          {#if view === "request"}
            <div class="wide"><dt>Request</dt><dd>{recorded.request.method} {recorded.request.url}</dd></div>
          {:else}
            <div><dt>Status</dt><dd>{recorded.response.status} {recorded.response.statusText ?? ""}</dd></div>
          {/if}
          {#if side.httpVersion}<div><dt>Protocol</dt><dd>{side.httpVersion}</dd></div>{/if}
          {#if side.body}<div><dt>Body</dt><dd>{size(side.body.size)}{side.body.mimeType ? ` · ${side.body.mimeType}` : ""}</dd></div>{/if}
          {#if view === "response"}{#each timings as [phase, value]}<div><dt>{phase === "total" ? "Time" : phase}</dt><dd>{ms(value)}</dd></div>{/each}{/if}
        </dl>
        {#if bodyNote(side.body)}<p class="note">{bodyNote(side.body)}</p>{/if}
        {#key view}<MessageBody label={view === "request" ? "Recorded request" : "Recorded response"} headers={side.headers.join("\n")} body={bodyText(side.body)} />{/key}
      {/if}
    </div>
  </div>
</div>

<style>
  .backdrop { position: fixed; inset: 0; background: rgb(0 0 0 / 0.4); display: grid; place-items: center; z-index: 10; }
  .dialog { width: min(1180px, 96vw); height: min(820px, 92vh); display: flex; flex-direction: column; background: var(--panel); border: 1px solid var(--line); border-radius: 12px; box-shadow: 0 18px 50px rgb(0 0 0 / 0.4); outline: none; }
  header { display: flex; align-items: center; gap: 12px; padding: 12px 16px; border-bottom: 1px solid var(--line); }
  .title { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  h3 { margin: 0; font-size: 14px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .views { display: flex; gap: 2px; padding: 2px; border: 1px solid var(--line); border-radius: 8px; background: var(--bg); }
  .views button { border: 0; background: transparent; padding: 4px 10px; border-radius: 6px; white-space: nowrap; }
  .views button.on { background: var(--select); font-weight: 600; }
  .views.small button { font-size: 12px; padding: 2px 8px; }
  .content { flex: 1; min-height: 0; overflow: auto; padding: 12px 16px 18px; user-select: text; -webkit-user-select: text; }
  .summary { display: flex; align-items: center; flex-wrap: wrap; gap: 6px 12px; padding: 8px 12px; border: 1px solid var(--line); border-left: 3px solid var(--ok); border-radius: 6px; background: var(--bg); }
  .summary.differs { border-left-color: var(--warn); }
  .spacer { flex: 1; }
  h5 { margin: 16px 0 6px; font-size: 11px; color: var(--dim); font-weight: 600; text-transform: uppercase; letter-spacing: 0.05em; }
  .count { text-transform: none; letter-spacing: 0; font-weight: 400; margin-left: 6px; }
  .status { display: flex; gap: 24px; align-items: center; padding: 6px 12px; border: 1px solid var(--line); border-radius: 6px; background: var(--bg); font: 12px var(--mono); }
  .status.differs { background: color-mix(in srgb, var(--bad) 10%, var(--bg)); }
  .note { margin: 0 0 6px; padding: 6px 10px; border-radius: 6px; background: color-mix(in srgb, var(--warn) 12%, transparent); font-size: 12px; }
  .facts { display: grid; grid-template-columns: repeat(auto-fit, minmax(120px, 1fr)); gap: 8px 16px; margin: 0 0 10px; padding: 10px; background: var(--bg); border: 1px solid var(--line); border-radius: 6px; }
  .facts dt { color: var(--dim); font-size: 11px; text-transform: capitalize; }
  .facts dd { margin: 2px 0 0; font: 12px/1.5 var(--mono); overflow-wrap: anywhere; }
  .facts .wide { grid-column: 1 / -1; }
  .small { font-size: 12px; }
  .mono { font-family: var(--mono); }
  .ok { color: var(--ok); }
  .bad { color: var(--bad); }
  p { margin: 6px 0; }
</style>
