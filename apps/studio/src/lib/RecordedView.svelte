<script lang="ts">
  // What was recorded for a request: its response and its request, as they were stored.
  import RecordedStreamTrail from "./RecordedStreamTrail.svelte";
  import RecordedMessage from "./RecordedMessage.svelte";
  import type { Backend, Sample } from "./backend";
  import type { Recorded } from "./recorded";
  import type { ResponseActions } from "./response-actions";

  let { api, plan, sample, initial = "response", onClose, actions }: { api: Backend; plan: string; sample: Sample; initial?: "response" | "request"; onClose: () => void; actions?: ResponseActions } = $props();

  // svelte-ignore state_referenced_locally
  let view = $state<"response" | "request">(initial);
  let recorded = $state<Recorded | null>(null);
  let error = $state("");
  let dialog = $state<HTMLDivElement>();
  const paneId = $props.id();
  const views = [["response", "Recorded response"], ["request", "Recorded request"]] as const;

  $effect(() => {
    const id = sample.rec;
    recorded = null; error = "";
    if (!id) return;
    api.recordedRead(plan, id).then((read) => { if (sample.rec === id) recorded = read; }, (problem) => { if (sample.rec === id) error = String(problem); });
  });
  $effect(() => { dialog?.focus(); });
</script>

<div class="backdrop" role="presentation" onclick={(event) => { if (event.target === event.currentTarget) onClose(); }}>
  <div class="dialog" role="dialog" aria-modal="true" aria-label={`Recording of ${sample.name}`} tabindex="-1" bind:this={dialog} onkeydown={(event) => { if (event.key === "Escape") { event.stopPropagation(); onClose(); } }}>
    <header>
      <div class="title">
        <h3>{sample.name}</h3>
        <span class="dim small">Recording <span class="mono">{sample.rec}</span>{[recorded?.source ? `from ${recorded.source}` : "", recorded?.startedAt ? recorded.startedAt.replace("T", " ").replace(/\.\d+/, "").replace(/Z$/, " UTC") : ""].filter(Boolean).map((part) => ` · ${part}`).join("")}</span>
      </div>
      <div class="views" role="tablist" aria-label="What to show">
        {#each views as [id, name]}<button role="tab" aria-controls={paneId} aria-selected={view === id} class:on={view === id} onclick={() => (view = id)}>{name}</button>{/each}
      </div>
      <button class="ghost" onclick={onClose} aria-label="Close">✕</button>
    </header>

    <div class="content" id={paneId}>
      {#if error}
        <p class="bad" role="alert">{error}</p>
        <p class="dim">The request names the recording <span class="mono">{sample.rec}</span>, but the project's <span class="mono">recorded/</span> folder does not have it. Recordings are written when a HAR file is imported.</p>
      {:else if !recorded}
        <p class="dim" role="status">Reading the recording…</p>
      {:else}
        <RecordedStreamTrail {recorded} />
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
  .content { flex: 1; min-height: 0; overflow: auto; padding: 12px 16px 18px; user-select: text; -webkit-user-select: text; }
  .small { font-size: 12px; }
  .mono { font-family: var(--mono); }
  .bad { color: var(--bad); }
  p { margin: 6px 0; }
</style>
