<script lang="ts">
  import { getContext } from "svelte";
  import type { OutlineNode } from "./backend";
  import ThresholdGrid from "./ThresholdGrid.svelte";
  import { scriptSampleNames, type RecentRun, comparisonOf, writeRule, type SourceRule, metricLabels, recentThresholdRuns, type Metric, type RecentRuns, type Rule } from "./thresholds";
  let { outline, rules, test, change }: { outline: OutlineNode[]; rules: SourceRule[]; test: string; change: (rules: SourceRule[]) => void } = $props();
  const recent = getContext<RecentRuns>(recentThresholdRuns);
  let runs = $state.raw<RecentRun[]>([]);
  let loading = $state(false), historyError = $state(""), refresh = $state(0);
  let gridOpen = $state(false);
  $effect(() => {
    void refresh;
    const pending = recent(test);
    let current = true;
    loading = true; historyError = ""; runs = [];
    pending.then(found => {
      if (!current) return;
      runs = found;
    }).catch(error => { if (current) historyError = String(error); })
      .finally(() => { if (current) loading = false; });
    return () => { current = false; };
  });
  const names = $derived.by(() => {
    const result = scriptSampleNames(outline);
    for (const run of runs) for (const row of run.observations) if (row.name !== null) {
      result[row.scope].add(row.name);
      if (row.transaction) {
        result.transaction.add(row.transaction);
        const children = result.children.get(row.transaction) ?? new Set<string>();
        children.add(row.name);
        result.children.set(row.transaction, children);
      }
    }
    return result;
  });
  let customIndex = $state(-1);
  const metrics = Object.keys(metricLabels) as Metric[];
  const conditions = ["<=", "<", ">=", ">", "==", "!="] as const;
  function patch(index: number, fields: Partial<Rule>) {
    change(rules.map((r, i) => i === index ? writeRule({ ...comparisonOf(r), ...fields }) : r));
  }
</script>

<fieldset>
  <legend>Thresholds</legend>
  {#each rules as source, i}
    {@const rule = comparisonOf(source)}
    <div class="rule">
      <select aria-label="Sample type" value={rule.scope} onchange={e => patch(i, {scope: e.currentTarget.value as Rule["scope"], name: undefined, transaction: undefined})}>
        <option value="request">Requests</option><option value="transaction">Transactions</option>
      </select>
      {#if rule.transaction}<span>{rule.transaction} ›</span>{/if}
      <select aria-label="Threshold target" value={customIndex === i ? "custom" : rule.name != null ? "name:" + rule.name : rule.aggregation ?? "combined"} onchange={e => {
        const target = e.currentTarget.value;
        customIndex = target === "custom" ? i : -1;
        if (target !== "custom") patch(i, {transaction: undefined, name: target.startsWith("name:") ? target.slice(5) : undefined, aggregation: target === "individual" ? "individual" : undefined});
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
  <button onclick={() => gridOpen = true}>Open threshold grid…</button>
  {#if gridOpen}
    <ThresholdGrid {runs} {names} {test} {rules} {loading} {historyError} retry={() => refresh++} {change} close={() => gridOpen = false} />
  {/if}
</fieldset>

<style>
  fieldset { margin: .8rem 0; min-width: 0; }
  .rule { display: flex; gap: .45rem; align-items: center; flex-wrap: wrap; margin-bottom: .55rem; }
  input[type=number] { width: 6rem; }
</style>
