<script lang="ts">
  import Dropdown from "./Dropdown.svelte";
  import { getContext } from "svelte";
  import type { OutlineNode } from "./backend";
  import ThresholdGrid from "./ThresholdGrid.svelte";
  import { scriptSampleNames, type RecentRun, comparisonOf, writeRule, type SourceRule, metricLabels, recentThresholdRuns, type Metric, type RecentRuns, type Rule } from "./thresholds";
  let { outline, rules, test, change, reference }: { reference?: RecentRun; outline: OutlineNode[]; rules: SourceRule[]; test: string; change: (rules: SourceRule[]) => void } = $props();
  const recent = getContext<RecentRuns>(recentThresholdRuns);
  let runs = $state.raw<RecentRun[]>([]);
  let loading = $state(false), historyError = $state(""), refresh = $state(0);
  let gridOpen = $state(false);
  $effect(() => {
    void refresh;
    if (reference) { runs = [reference]; return; }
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
      <Dropdown aria-label="Sample type" value={rule.scope} onchange={value => {
          customIndex = -1;
          patch(i, {scope:value as Rule["scope"], name:undefined, transaction:undefined, aggregation:undefined,
            ...(value === "test" ? {metric:"droppedArrivals", condition:"<=", limit:0} : rule.scope === "test" ? {metric:"p95Ms", condition:"<=", limit:500} : {})});
        }}
        options={[{value:"request", label:"Requests"}, {value:"transaction", label:"Transactions"}, {value:"test", label:"Test"}]} />
      {#if rule.scope === "test"}<span>Entire test</span>{:else}
      {#if rule.transaction}<span>{rule.transaction} ›</span>{/if}
      <Dropdown aria-label="Threshold target" value={customIndex === i ? "custom" : rule.name != null ? "name:" + rule.name : rule.aggregation ?? "combined"}
        options={[{value:"combined", label:"All Combined"}, {value:"individual", label:"All Individual"},
          ...[...new Set([...(names[rule.scope] ?? []), ...(rule.name ? [rule.name] : [])])].sort().map(name => ({value:"name:" + name, label:name})),
          {value:"custom", label:"Enter a name…"}]}
        onchange={target => {
          customIndex = target === "custom" ? i : -1;
          if (target !== "custom") patch(i, {transaction: undefined, name: target.startsWith("name:") ? target.slice(5) : undefined, aggregation: target === "individual" ? "individual" : undefined});
        }} />
      {#if customIndex === i}
        <input aria-label="Exact sample name" required pattern=".*\S.*" placeholder="Exact sample name" value={rule.name ?? ""} onchange={e => {
          if (e.currentTarget.value.trim()) { patch(i, {name: e.currentTarget.value, aggregation: undefined}); customIndex = -1; }
        }} />
      {/if}
      {/if}
      <Dropdown aria-label="Metric" value={rule.metric} options={metrics.filter(value => (value === "droppedArrivals") === (rule.scope === "test")).map(value => ({value, label:metricLabels[value]}))}
        onchange={value => patch(i, {metric:value as Metric, condition:value === "peakRpm" ? ">=" : rule.metric === "peakRpm" ? "<=" : rule.condition})} />
      <Dropdown aria-label="Condition" value={rule.condition ?? "<="} options={conditions.map(value => ({value, label:value}))}
        onchange={value => patch(i, {condition:value as Rule["condition"]})} />
      <input aria-label="Limit" type="number" step="any" min="0" max={rule.metric === "errorPct" ? 100 : undefined} required value={rule.limit}
        onchange={e => { if (e.currentTarget.reportValidity()) patch(i, {limit: e.currentTarget.valueAsNumber}); }} />
      <button aria-label="Remove threshold" onclick={() => change(rules.filter((_, n) => i !== n))}>Remove</button>
    </div>
  {/each}
  <button onclick={() => change([...rules, { scope: "request", metric: "p95Ms", lte: 500 }])}>Add threshold</button>
  <button onclick={() => gridOpen = true}>Open threshold grid…</button>
  {#if gridOpen}
    <ThresholdGrid fixed={!!reference} {runs} {names} {test} {rules} {loading} {historyError} retry={() => refresh++} {change} close={() => gridOpen = false} />
  {/if}
</fieldset>

<style>
  fieldset { margin: .8rem 0; min-width: 0; }
  .rule { display: flex; gap: .45rem; align-items: center; flex-wrap: wrap; margin-bottom: .55rem; }
  input[type=number] { width: 6rem; }
</style>
