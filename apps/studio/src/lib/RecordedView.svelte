<script lang="ts">
  // What was recorded for a request, on its own or against the request and response of a
  // validation run.
  import DiffView from "./DiffView.svelte";
  import HeaderDiffTable from "./HeaderDiffTable.svelte";
  import RecordedMessage from "./RecordedMessage.svelte";
  import type { Backend, Sample } from "./backend";
  import { changes, diffRecording, type BodyDiff, type Recorded } from "./recorded";
  import { diffRequest } from "./request-compare";
  import type { ResponseActions } from "./response-actions";

  let { api, plan, sample, initial = "diff", onClose, actions }: { api: Backend; plan: string; sample: Sample; initial?: "diff" | "response" | "request"; onClose: () => void; actions?: ResponseActions } = $props();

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
  const request = $derived(recorded ? diffRequest(recorded, sample) : null);
  const total = $derived((diff?.differences ?? 0) + (request?.differences ?? 0));
  const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;
  const differ = (n: number, word: string) => `${plural(n, word)} ${n === 1 ? "differs" : "differ"}`;
  const bodyCount = (body: BodyDiff) => body.same === true ? "same" : body.same === false ? (body.lines ? differ(changes(body.lines), "line") : "differs") : "not compared";
  const bodyFormat = (body: BodyDiff) => body.format === "text" ? "" : ` · laid out as ${body.format === "markup" ? "XML / HTML" : body.format === "json" ? "JSON, keys sorted" : "form fields"}`;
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
      {:else if !recorded || !diff || !request}
        <p class="dim" role="status">Reading the recording…</p>
      {:else if view === "diff"}
        <div class="summary" class:differs={total > 0}>
          <strong>{total === 0 ? "This run sent and got what was recorded" : `${plural(total, "difference")} from the recording`}</strong>
          <span class="dim small">{request.differences} in the request, {diff.differences} in the response. Values that change with every run (dates, cookies, ids) are shown dimmed and not counted.</span>
          <span class="spacer"></span>
          <div class="views small" role="group" aria-label="Layout">
            <button class:on={layout === "split"} aria-pressed={layout === "split"} onclick={() => (layout = "split")}>Side by side</button>
            <button class:on={layout === "unified"} aria-pressed={layout === "unified"} onclick={() => (layout = "unified")}>Unified</button>
          </div>
        </div>

        <h4>Request <span class="count">{request.differences === 0 ? "as recorded" : `${plural(request.differences, "difference")}`}</span></h4>
        <h5>Request line</h5>
        <div class="status request-line" class:differs={!request.line.same}>
          <span><span class="dim">Recorded</span> <b>{request.line.method.recorded} {request.line.path.recorded}</b></span>
          <span><span class="dim">This run</span> <b>{request.line.method.run} {request.line.path.run}</b></span>
          <span class={request.line.same ? "ok" : "bad"}>{request.line.same ? "✓ same" : `✕ ${[!request.line.method.same && "method", !request.line.path.same && "path", request.line.query.rows.some((row) => row.state !== "same") && "query"].filter(Boolean).join(", ")} differ${request.line.method.same && request.line.path.same ? "s" : ""}`}</span>
        </div>
        {#if !request.line.origin.same}<p class="dim small">Host: recorded <span class="mono">{request.line.origin.recorded || "—"}</span>, this run <span class="mono">{request.line.origin.run || "—"}</span>. Another base URL changes it; not counted.</p>{/if}
        {#if request.line.query.rows.length}
          <h5>Query parameters <span class="count">{request.line.query.counted === 0 ? "same" : differ(request.line.query.counted, "parameter")}</span></h5>
          <HeaderDiffTable diff={request.line.query} label="Query parameters, recorded against this run" noun="parameter" />
        {/if}
        <h5>Headers <span class="count">{request.headers.counted === 0 ? "same" : differ(request.headers.counted, "header")}</span></h5>
        <HeaderDiffTable diff={request.headers} label="Request headers, recorded against this run" />
        <h5>Body <span class="count">{bodyCount(request.body)}{bodyFormat(request.body)}</span></h5>
        {#each request.body.notes as note}<p class="note">{note}</p>{/each}
        {#if request.body.lines?.length}<DiffView lines={request.body.lines} {layout} label="Request body, recorded against this run" />{/if}

        <h4>Response <span class="count">{diff.differences === 0 ? "as recorded" : `${plural(diff.differences, "difference")}`}</span></h4>
        <h5>Status</h5>
        <div class="status" class:differs={!diff.status.same}>
          <span><span class="dim">Recorded</span> <b>{diff.status.recorded}</b></span>
          <span><span class="dim">This run</span> <b>{diff.status.executed}</b></span>
          <span class={diff.status.same ? "ok" : "bad"}>{diff.status.same ? "✓ same" : "✕ differs"}</span>
        </div>

        <h5>Headers <span class="count">{diff.headerTable.counted === 0 ? "same" : differ(diff.headerTable.counted, "header")}</span></h5>
        <HeaderDiffTable diff={diff.headerTable} label="Response headers, recorded against this run" />

        <h5>Body <span class="count">{bodyCount(diff.body)}{bodyFormat(diff.body)}</span></h5>
        {#each diff.body.notes as note}<p class="note">{note}</p>{/each}
        {#if diff.body.lines?.length}<DiffView lines={diff.body.lines} {layout} label="Response body, recorded against this run" />{/if}
      {:else}
        <RecordedMessage {recorded} side={view} {actions} />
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
  h4 { margin: 22px 0 0; padding-top: 10px; border-top: 1px solid var(--line); font-size: 13px; }
  .small { font-size: 12px; }
  .mono { font-family: var(--mono); }
  .ok { color: var(--ok); }
  .bad { color: var(--bad); }
  p { margin: 6px 0; }
</style>
