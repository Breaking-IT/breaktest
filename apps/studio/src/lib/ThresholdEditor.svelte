<script lang="ts">
  import { getContext } from "svelte";
  import { metricLabels, recentThresholdRuns, suggestedLimit, type Metric, type RecentRuns, type Rule } from "./thresholds";
  let { rules, test, change }: { rules: Rule[]; test: string; change: (rules: Rule[]) => void } = $props();
  const recent = getContext<RecentRuns>(recentThresholdRuns);
  const runs = $derived(recent?.(test) ?? []);
  let runIndex = $state(0), sampleIndex = $state(0), margin = $state(25), metric = $state<Metric>("p95Ms");
  const run = $derived(runs[runIndex] ?? runs[0]);
  const observation = $derived(run?.observations[sampleIndex] ?? run?.observations[0]);
  const metrics = Object.keys(metricLabels) as Metric[];
  const conditions = ["<=", "<", ">=", ">", "==", "!="] as const;
  function patch(index: number, fields: Partial<Rule>) {
    change(rules.map((r, i) => i === index ? { ...r, ...fields } : r));
  }
  function addSuggestion() {
    if (!observation || !Number.isFinite(margin) || margin < 0) return;
    const { scope, name, values } = observation;
    change([...rules, { scope, ...(name === null ? {} : { name }), metric, condition: "<=", limit: suggestedLimit(metric, values[metric], margin) }]);
  }
</script>

<fieldset>
  <legend>Thresholds</legend>
  {#each rules as rule, i}
    <div class="rule">
      <select aria-label="Sample type" value={rule.scope} onchange={e => patch(i, {scope: e.currentTarget.value as Rule["scope"]})}>
        <option value="request">Requests</option><option value="transaction">Transactions</option>
      </select>
      <input aria-label="Exact sample name" placeholder="All names" value={rule.name ?? ""} onchange={e => {
        const name = e.currentTarget.value;
        if (name) patch(i, {name});
        else change(rules.map((r, n) => { if (n !== i) return r; const {name, ...rest} = r; return rest; }));
      }} />
      <select aria-label="Metric" value={rule.metric} onchange={e => patch(i, {metric: e.currentTarget.value as Metric})}>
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
  <button onclick={() => change([...rules, { scope: "request", metric: "p95Ms", limit: 500 }])}>Add threshold</button>
  <details>
    <summary>Suggest from a recent run</summary>
    {#if run && observation}
      <div class="rule">
        <label>Run <select bind:value={runIndex} onchange={() => sampleIndex = 0}>{#each runs as item, i}<option value={i}>{new Date(item.at).toLocaleString()}</option>{/each}</select></label>
        <label>Samples <select bind:value={sampleIndex}>{#each run.observations as row, i}<option value={i}>{row.scope} · {row.name ?? "All names"} ({row.count})</option>{/each}</select></label>
        <label>Metric <select bind:value={metric}>{#each metrics as m}<option value={m}>{metricLabels[m]}</option>{/each}</select></label>
        <label>Headroom (%) <input type="number" min="0" step="any" bind:value={margin} /></label>
      </div>
      <p>Observed {observation.values[metric].toLocaleString(undefined, {maximumFractionDigits: 6})}
        {#if Number.isFinite(margin) && margin >= 0} · Suggested limit ≤ {suggestedLimit(metric, observation.values[metric], margin)}{/if}</p>
      <button disabled={!Number.isFinite(margin) || margin < 0} onclick={addSuggestion}>Add suggested threshold</button>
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
