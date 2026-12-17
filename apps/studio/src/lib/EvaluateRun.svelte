<script lang="ts">
  import { onMount } from "svelte";
  import type { Backend, HistoryEdit, RunRecord } from "./backend";
  import ThresholdEditor from "./ThresholdEditor.svelte";
  import ThresholdResults from "./ThresholdResults.svelte";
  import { testThresholds } from "./test-thresholds";
  import { canEvaluate, evaluateThresholds, savedRules, storedObservations, unavailableMetric, type RecentRun, type SourceRule } from "./thresholds";

  let { api, plan, config, run, busy, apply }: {
    api: Backend; plan: string; config?: string; run: RunRecord; busy: boolean;
    apply: (edit: HistoryEdit, message: string) => Promise<void>;
  } = $props();

  let reference = $state.raw<RecentRun>();
  let error = $state("");
  let rules = $state.raw<SourceRule[]>([]);
  const projectRules = $derived(testThresholds(config, run.test));
  const previous = $derived(savedRules(run.thresholds ?? []));
  let fromProject = $state(false);
  function loadRules(project: boolean) {
    fromProject = project;
    rules = project ? projectRules ?? [] : previous;
  }
  let editor = $state<HTMLDivElement>();
  onMount(() => {
    if (!canEvaluate(run)) return;
    loadRules(!!projectRules?.length);
    api.runDetail(plan, run.id).then(detail => {
      const observations = storedObservations(run, detail);
      reference = {id:run.id, name:run.name, at:run.startedMs, stopped:run.status === "stopped", observations};
    }).catch(e => error = String(e));
  });

  const results = $derived(evaluateThresholds(rules, reference?.observations ?? []));
  const failed = $derived(results.filter(r => !r.passed).length);
  const unavailable = $derived(results.some(r => r.reason === unavailableMetric));
  function save() {
    if (!editor || busy || !results.length || unavailable) return;
    for (const input of editor.querySelectorAll("input")) if (!input.reportValidity()) return;
    void apply({action:"thresholds", id:run.id, trimOriginUs:run.trimOriginUs, seconds:run.seconds, results},
      `Thresholds saved. ${results.length - failed} passed · ${failed} failed.`);
  }
</script>

{#if !canEvaluate(run)}
  <p>This run has incomplete results or execution errors. Its threshold status can’t be changed.</p>
{:else if error}
  <p role="alert">{error}</p>
{:else if !reference}
  <p role="status">Loading saved measurements…</p>
{:else if !reference.observations.length}
  <p>This run has no request or transaction measurements to evaluate.</p>
{:else}
  <p>
    {#if !projectRules}Couldn’t read threshold settings for this test.{/if}
    {#if fromProject}Loaded the current test thresholds.
    {:else if previous.length}Loaded this run’s saved thresholds.
    {:else}Add a threshold or use the grid to choose limits from this run.{/if}
    Saving updates only this run.
    {#if projectRules?.length && previous.length}
      <button disabled={busy} onclick={() => loadRules(!fromProject)}>{fromProject ? "Use saved thresholds" : "Use current test thresholds"}</button>
    {/if}
  </p>
  <div bind:this={editor} inert={busy}>
    {#key fromProject}
      <ThresholdEditor outline={[]} test={run.test} {rules} {reference} change={next => rules = next} />
    {/key}
  </div>
  {#if results.length}
    <h3 aria-live="polite">Preview · {results.length - failed} passed · {failed} failed</h3>
    <ThresholdResults precision={run.metricsPrecision} verdicts={results}/>
    {#if unavailable}<p role="alert">Some measurements weren’t saved. Choose another metric or remove those rules before saving.</p>{/if}
  {/if}
  <footer>
    <button class="primary" disabled={busy || !results.length || unavailable} onclick={save}>{busy ? "Saving…" : "Save evaluation"}</button>
  </footer>
{/if}

<style>
  p {line-height:1.45}
  h3 {font-size:1em}
  footer {display:flex;justify-content:flex-end;margin-top:16px}
  [role=alert] {color:var(--bad)}
  div :global(fieldset) {border:1px solid var(--line);border-radius:6px}
</style>
