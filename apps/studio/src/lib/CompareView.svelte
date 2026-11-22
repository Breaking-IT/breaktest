<script lang="ts">
  import LocalFind from "./LocalFind.svelte";
  // The request or the response of a validation run against the recording of it: one text
  // document on each side, as a line diff, side by side or in one column.
  import DiffView from "./DiffView.svelte";
  import type { Backend, Sample } from "./backend";
  import { compareDocuments, compareTitle, type Side } from "./compare-document";
  import type { Recorded } from "./recorded";

  let { api, plan, sample, side, onClose }: { api: Backend; plan: string; sample: Sample; side: Side; onClose: () => void } = $props();

  let layout = $state<"split" | "unified">("split");
  let recorded = $state<Recorded | null>(null);
  let error = $state("");
  let dialog = $state<HTMLDivElement>();

  $effect(() => {
    const id = sample.rec;
    recorded = null; error = "";
    if (!id) return;
    api.recordedRead(plan, id).then((read) => { if (sample.rec === id) recorded = read; }, (problem) => { if (sample.rec === id) error = String(problem); });
  });
  $effect(() => { dialog?.focus(); });

  const compared = $derived(recorded ? compareDocuments(recorded, sample, side) : null);
</script>

<div class="backdrop" role="presentation" onclick={(event) => { if (event.target === event.currentTarget) onClose(); }}>
  <div class="dialog" role="dialog" aria-modal="true" aria-label={`${side === "request" ? "Request" : "Response"} of ${sample.name} against the recording`} tabindex="-1" bind:this={dialog} onkeydown={(event) => { if (event.key === "Escape") { event.stopPropagation(); onClose(); } }}>
    <header>
      <div class="title">
        <h3>{sample.name}</h3>
        <span class="dim small">{compareTitle(side, recorded?.startedAt)}</span>
      </div>
      <div class="views" role="group" aria-label="Layout">
        <button class:on={layout === "split"} aria-pressed={layout === "split"} onclick={() => (layout = "split")}>Side by side</button>
        <button class:on={layout === "unified"} aria-pressed={layout === "unified"} onclick={() => (layout = "unified")}>Unified</button>
      </div>
      <button class="ghost" onclick={onClose} aria-label="Close">✕</button>
    </header>
    <div class="content">
      {#if error}
        <p class="bad" role="alert">{error}</p>
      {:else if !compared}
        <p class="dim" role="status">Reading the recording…</p>
      {:else}
        <LocalFind label={side+" comparison"}><DiffView lines={compared.lines} {layout} label={`${side === "request" ? "Request" : "Response"}, recorded against this run`} dim={(text) => compared.volatile.has(text)} /></LocalFind>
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
  .small { font-size: 12px; }
  .views { display: flex; gap: 2px; padding: 2px; border: 1px solid var(--line); border-radius: 8px; background: var(--bg); }
  .views button { border: 0; background: transparent; padding: 2px 8px; font-size: 12px; border-radius: 6px; white-space: nowrap; }
  .views button.on { background: var(--select); font-weight: 600; }
  .content { flex: 1; min-height: 0; overflow: auto; padding: 12px 16px 18px; user-select: text; -webkit-user-select: text; }
  .bad { color: var(--bad); }
</style>
