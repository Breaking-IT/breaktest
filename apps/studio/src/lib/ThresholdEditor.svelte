<script lang="ts">
  import { getContext } from "svelte";
  import type { OutlineNode } from "./backend";
  import { scriptSampleNames, suggestionSamples, type RecentRun, comparisonOf, writeRule, type SourceRule, metricLabels, recentThresholdRuns, suggestedLimit, type Metric, type RecentRuns, type Rule } from "./thresholds";
  let { outline, rules, test, change }: { outline: OutlineNode[]; rules: SourceRule[]; test: string; change: (rules: SourceRule[]) => void } = $props();
  const recent = getContext<RecentRuns>(recentThresholdRuns);
  let runs = $state.raw<RecentRun[]>([]);
  let loading = $state(false), historyError = $state(""), refresh = $state(0);
  let runIndex = $state(0), sampleIndex = $state(0), scope = $state<Rule["scope"]>("request");
  let margin = $state(25), metric = $state<Metric>("p95Ms");
  $effect(() => {
    void refresh;
    const pending = recent(test);
    let current = true;
    loading = true; historyError = ""; runs = [];
    pending.then(found => {
      if (!current) return;
      runs = found; runIndex = sampleIndex = 0;
      scope = found[0]?.observations.some(r => r.scope === "request") ? "request" : "transaction";
    }).catch(error => { if (current) historyError = String(error); })
      .finally(() => { if (current) loading = false; });
    return () => { current = false; };
  });
  const names = $derived.by(() => {
    const result = scriptSampleNames(outline);
    for (const run of runs) for (const row of run.observations) if (row.name !== null) result[row.scope].add(row.name);
    return result;
  });
  const run = $derived(runs[runIndex]);
  const samples = $derived(suggestionSamples(run?.observations ?? [], scope));
  const observation = $derived(samples[sampleIndex]);
  const observed = $derived(observation?.values[metric]);
  const validSuggestion = $derived(Number.isFinite(observed) && Number.isFinite(margin) && margin >= 0 && (metric !== "peakRpm" || margin <= 100));
  let customIndex = $state(-1);
  const metrics = Object.keys(metricLabels) as Metric[];
  const conditions = ["<=", "<", ">=", ">", "==", "!="] as const;
  function patch(index: number, fields: Partial<Rule>) {
    change(rules.map((r, i) => i === index ? writeRule({ ...comparisonOf(r), ...fields }) : r));
  }
  function addSuggestion() {
    if (!observation || observed === undefined || !validSuggestion) return;
    const { scope, name, individual } = observation;
    change([...rules, writeRule({ scope, name, aggregation: individual ? "individual" : undefined, metric, condition: metric === "peakRpm" ? ">=" : "<=", limit: suggestedLimit(metric, observed, margin) })]);
  }
</script>

<fieldset>
  <legend>Thresholds</legend>
  {#each rules as source, i}
    {@const rule = comparisonOf(source)}
    <div class="rule">
      <select aria-label="Sample type" value={rule.scope} onchange={e => patch(i, {scope: e.currentTarget.value as Rule["scope"], name: undefined})}>
        <option value="request">Requests</option><option value="transaction">Transactions</option>
      </select>
      <select aria-label="Threshold target" value={customIndex === i ? "custom" : rule.name != null ? "name:" + rule.name : rule.aggregation ?? "combined"} onchange={e => {
        const target = e.currentTarget.value;
        customIndex = target === "custom" ? i : -1;
        if (target !== "custom") patch(i, {name: target.startsWith("name:") ? target.slice(5) : undefined, aggregation: target === "individual" ? "individual" : undefined});
      }}>
        <option value="combined">All Combined</option><option value="individual">All Individual</option>
        {#each [...new Set([...(names[rule.scope] ?? []), ...(rule.name ? [rule.name] : [])])].sort() as name}
          <option value={"name:" + name}>{name}</option>
        {/each}
        <option value="custom">Enter a name…</option>
      </select>
      {#if customIndex === i}
        <input aria-label="Exact sample name" placeholder="Exact sample name" value={rule.name ?? ""} onchange={e => {
          if (e.currentTarget.value.trim()) { patch(i, {name: e.currentTarget.value, aggregation: undefined}); customIndex = -1; }
        }} />
      {/if}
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
    {#if loading}<p>Loading saved runs…</p>
    {:else if historyError}<p role="alert">{historyError}</p>
    {:else if run}
      <div class="rule">
        <label>Run <select bind:value={runIndex} onchange={e => { sampleIndex = 0; const next = runs[e.currentTarget.selectedIndex]; scope = next.observations.some(r => r.scope === "request") ? "request" : "transaction"; }}>{#each runs as item, i}<option value={i}>{item.name ?? test} · {new Date(item.at).toLocaleString()}</option>{/each}</select></label>
        <label>Sample type <select aria-label="Suggestion sample type" bind:value={scope} onchange={() => sampleIndex = 0}><option value="request">Requests</option><option value="transaction">Transactions</option></select></label>
        <label>Samples <select aria-label="Suggestion target" bind:value={sampleIndex}>{#each samples as row, i}<option value={i}>{row.name ?? (row.individual ? "All Individual" : "All Combined")} ({row.count})</option>{/each}</select></label>
        <label>Metric <select bind:value={metric}>{#each metrics as m}<option value={m}>{metricLabels[m]}</option>{/each}</select></label>
        <label>Headroom (%) <input type="number" min="0" step="any" max={metric === "peakRpm" ? 100 : undefined} bind:value={margin} /></label>
      </div>
      {#if observed !== undefined}
      <p>Observed {observed.toLocaleString(undefined, {maximumFractionDigits: 6})}
        {#if validSuggestion} · Suggested limit {metric === "peakRpm" ? "≥" : "≤"} {suggestedLimit(metric, observed, margin)}{/if}</p>
      {:else}<p>This run has no observation for this metric.</p>{/if}
      <button disabled={!validSuggestion} onclick={addSuggestion}>Add suggested threshold</button>
    {:else}
      <p>No completed load runs with measurements were found for this project.</p>
    {/if}
    <button disabled={loading} onclick={() => refresh++}>Refresh runs</button>
  </details>
</fieldset>

<style>
  fieldset { margin: .8rem 0; min-width: 0; }
  .rule { display: flex; gap: .45rem; align-items: center; flex-wrap: wrap; margin-bottom: .55rem; }
  input[type=number] { width: 6rem; }
  details { margin-top: .6rem; }
  summary { cursor: pointer; }
</style>
