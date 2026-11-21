<script lang="ts">
  import { getContext } from "svelte";
  import { comparisonOf, writeRule, type SourceRule, metricLabels, recentThresholdRuns, suggestedLimit, type Metric, type RecentRuns, type Rule } from "./thresholds";
  let { rules, test, change }: { rules: SourceRule[]; test: string; change: (rules: SourceRule[]) => void } = $props();
  const recent = getContext<RecentRuns>(recentThresholdRuns);
  const runs = $derived(recent?.(test) ?? []);
  let runIndex = $state(0), sampleIndex = $state(0), margin = $state(25), metric = $state<Metric>("p95Ms");
  const run = $derived(runs[runIndex] ?? runs[0]);
  const observation = $derived(run?.observations[sampleIndex] ?? run?.observations[0]);
  const observed = $derived(observation?.values[metric]);
  const validSuggestion = $derived(Number.isFinite(observed) && Number.isFinite(margin) && margin >= 0 && (metric !== "peakRpm" || margin <= 100));
  const metrics = Object.keys(metricLabels) as Metric[];
  const conditions = ["<=", "<", ">=", ">", "==", "!="] as const;
  function patch(index: number, fields: Partial<Rule>) {
    change(rules.map((r, i) => i === index ? writeRule({ ...comparisonOf(r), ...fields }) : r));
  }
  function addSuggestion() {
    if (!observation || !validSuggestion) return;
    const { scope, name, values } = observation;
    change([...rules, writeRule({ scope, name, metric, condition: metric === "peakRpm" ? ">=" : "<=", limit: suggestedLimit(metric, values[metric], margin) })]);
  }
</script>

<fieldset>
  <legend>Thresholds</legend>
  {#each rules as source, i}
    {@const rule = comparisonOf(source)}
    <div class="rule">
      <select aria-label="Sample type" value={rule.scope} onchange={e => patch(i, {scope: e.currentTarget.value as Rule["scope"]})}>
        <option value="request">Requests</option><option value="transaction">Transactions</option>
      </select>
      <input aria-label="Exact sample name" placeholder="All names" value={rule.name ?? ""} onchange={e => {
        const name = e.currentTarget.value;
        patch(i, {name: name || undefined});
      }} />
      <select aria-label="Metric" value={rule.metric} onchange={e => patch(i, {metric: e.currentTarget.value as Metric, condition: e.currentTarget.value === "peakRpm" ? ">=" : rule.metric === "peakRpm" ? "<=" : rule.condition})}>
        {#each metrics as m}<option value={m}>{metricLabels[m]}</option>{/each}
      </select>
      <select aria-label="Condition" value={rule.condition ?? "<="} onchange={e => patch(i, {condition: e.currentTarget.value as Rule["condition"]})}>
        {#each conditions as op}<option value={op}>{op}</option>{/each}
      </select>
      <input aria-label="Limit" type="number" step="any" min="0" max={rule.metric === "errorPct" ? 100 : undefined} required value={rule.limit}
        onchange={e => { if (e.currentTarget.reportValidity()) patch(i, {limit: e.currentTarget.valueAsNumber}); }} />
      <button aria-label="Remove threshold" onclick={() => change(rules.filter((_, n) => i !== n))}>Remove</button>
    </div>
  {/each}
  <button onclick={() => change([...rules, { scope: "request", metric: "p95Ms", lte: 500 }])}>Add threshold</button>
  <details>
    <summary>Suggest from a recent run</summary>
    {#if run && observation}
      <div class="rule">
        <label>Run <select bind:value={runIndex} onchange={() => sampleIndex = 0}>{#each runs as item, i}<option value={i}>{new Date(item.at).toLocaleString()}</option>{/each}</select></label>
        <label>Samples <select bind:value={sampleIndex}>{#each run.observations as row, i}<option value={i}>{row.scope} · {row.name ?? "All names"} ({row.count})</option>{/each}</select></label>
        <label>Metric <select bind:value={metric}>{#each metrics as m}<option value={m}>{metricLabels[m]}</option>{/each}</select></label>
        <label>Headroom (%) <input type="number" min="0" step="any" max={metric === "peakRpm" ? 100 : undefined} bind:value={margin} /></label>
      </div>
      {#if observed !== undefined}
      <p>Observed {observed.toLocaleString(undefined, {maximumFractionDigits: 6})}
        {#if validSuggestion} · Suggested limit {metric === "peakRpm" ? "≥" : "≤"} {suggestedLimit(metric, observed, margin)}{/if}</p>
      {:else}<p>This run has no observation for this metric.</p>{/if}
      <button disabled={!validSuggestion} onclick={addSuggestion}>Add suggested threshold</button>
    {:else}
      <p>Complete a load run of this test in Studio to see measured values.</p>
    {/if}
  </details>
</fieldset>

<style>
  fieldset { margin: .8rem 0; min-width: 0; }
  .rule { display: flex; gap: .45rem; align-items: center; flex-wrap: wrap; margin-bottom: .55rem; }
  input[type=number] { width: 6rem; }
  details { margin-top: .6rem; }
  summary { cursor: pointer; }
</style>
