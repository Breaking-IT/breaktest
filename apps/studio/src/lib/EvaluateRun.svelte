<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { settings, type Limit } from "./monitoring-setup";
  import { measuredMachines, testMachines, type ServerMetric } from "./server-limits";
  import type { Backend, HistoryEdit, RunRecord, ServerLimit } from "./backend";
  import ThresholdEditor from "./ThresholdEditor.svelte";
  import ThresholdResults from "./ThresholdResults.svelte";
  import { testThresholds } from "./test-thresholds";
  import { formatDuration } from "./load-model";
  import { canEvaluate, evaluateThresholds, leftOutSeconds, savedRules, storedObservations, unavailableMetric, type RecentRun, type SourceRule } from "./thresholds";

  let { api, plan, config, run, busy, apply }: {
    api: Backend; plan: string; config?: string; run: RunRecord; busy: boolean;
    apply: (edit: HistoryEdit, message: string) => Promise<void>;
  } = $props();

  let reference = $state.raw<RecentRun>();
  let error = $state("");
  let warmup = $state<number>();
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
      warmup = leftOutSeconds(run, detail);
      reference = {id:run.id, name:run.name, at:run.startedMs, stopped:run.status === "stopped", observations};
    }).catch(e => error = String(e));
    void loadLimits();
  });

  // Limits on servers, for a run that monitored any. Until they are changed or the test has its
  // own, the run keeps the verdicts it was saved with: those name no rule to start from.
  let series = $state.raw<ServerMetric[]>([]);
  let limits = $state.raw<Limit[]>([]);
  let judged = $state(false), limitError = $state("");
  let limitResults = $state.raw<ServerLimit[]>(untrack(() => run.serverLimits ?? []));
  let judging = $state(false);
  async function loadLimits() {
    try {
      series = await invoke<ServerMetric[] | null>("monitoring_servers", {path:plan, id:run.id}) ?? [];
      if (!series.length) return;
      const config = settings(await invoke<string | null>("monitoring_settings", {path:plan}) ?? "");
      const selected = testMachines(config, run.test).map(m => m.id);
      const current = (config.limits?.[run.test] ?? []).filter(l => selected.includes(l.machine));
      if (current.length) await judge(current);
    } catch (e) { limitError = String(e); }
  }
  let turn = 0;
  async function judge(next: Limit[]) {
    const mine = ++turn;
    limits = next; judged = true; judging = true; limitError = "";
    try {
      const verdicts = await invoke<ServerLimit[]>("monitoring_limits", {path:plan, id:run.id, limits:next});
      if (mine === turn) limitResults = verdicts;
    } catch (e) { if (mine === turn) limitError = String(e); }
    finally { if (mine === turn) judging = false; }
  }

  const results = $derived(evaluateThresholds(rules, reference?.observations ?? []));
  const verdicts = $derived([...results, ...limitResults]);
  const failed = $derived(verdicts.filter(r => !r.passed).length);
  const unavailable = $derived(results.some(r => r.reason === unavailableMetric));
  const saveable = $derived(!busy && !judging && !unavailable && !(judged && limitError) && !!(results.length || judged && limitResults.length));
  function save() {
    if (!editor || !saveable) return;
    for (const input of editor.querySelectorAll("input")) if (!input.reportValidity()) return;
    void apply({action:"thresholds", id:run.id, trimOriginUs:run.trimOriginUs, seconds:run.seconds, results, ...(judged ? {serverLimits:limitResults} : {})},
      `Thresholds saved. ${verdicts.length - failed} passed · ${failed} failed.`);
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
    {#if warmup}The first {formatDuration(warmup)} of the load is left out, as when the test ran.
    {:else if run.thresholdWarmupSeconds}The run’s warm-up can’t be left out here: this evaluates all saved samples.{/if}
    {#if projectRules?.length && previous.length}
      <button disabled={busy} onclick={() => loadRules(!fromProject)}>{fromProject ? "Use saved thresholds" : "Use current test thresholds"}</button>
    {/if}
  </p>
  <div bind:this={editor} inert={busy}>
    {#key fromProject}
      <ThresholdEditor outline={[]} test={run.test} {rules} {reference}
        servers={series.length ? {machines:measuredMachines(series), limits, change:next => void judge(next)} : {machines:[], limits:[], change:() => {}}} change={next => rules = next} />
    {/key}
  </div>
  {#if limitError}<p role="alert">{limitError}</p>{/if}
  {#if verdicts.length}
    <h3 aria-live="polite">Preview · {verdicts.length - failed} passed · {failed} failed</h3>
    <ThresholdResults precision={run.metricsPrecision} {verdicts}/>
    {#if unavailable}<p role="alert">Some measurements weren’t saved. Choose another metric or remove those rules before saving.</p>{/if}
  {/if}
  <footer>
    <button class="primary" disabled={!saveable} onclick={save}>{busy ? "Saving…" : "Save evaluation"}</button>
  </footer>
{/if}

<style>
  p {line-height:1.45}
  h3 {font-size:1em}
  footer {display:flex;justify-content:flex-end;margin-top:16px}
  [role=alert] {color:var(--bad)}
  div :global(fieldset) {border:1px solid var(--line);border-radius:6px}
</style>
