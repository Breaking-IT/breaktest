<script lang="ts">
  import Dropdown from "./Dropdown.svelte";
  import { getContext, onMount, untrack } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import ServerLimits from "./ServerLimits.svelte";
  import { RunHistory } from "./recent-runs.svelte";
  import { settings, setLimits, type Config, type Limit } from "./monitoring-setup";
  import { monitoredProject, settingsSaved, testMachines, type LimitMachine, type MonitoredProject } from "./server-limits";
  import type { OutlineNode } from "./backend";
  import ThresholdGrid from "./ThresholdGrid.svelte";
  import { scriptSampleNames, type RecentRun, comparisonOf, writeRule, type SourceRule, metricLabels, recentThresholdRuns, type Metric, type RecentRuns, type Rule } from "./thresholds";
  type ServerLimitList = { machines: LimitMachine[]; limits: Limit[]; change: (limits: Limit[]) => void };
  let { outline, rules, test, change, reference, servers: given }: { reference?: RecentRun; servers?: ServerLimitList; outline: OutlineNode[]; rules: SourceRule[]; test: string; change: (rules: SourceRule[]) => void } = $props();
  const recent = getContext<RecentRuns>(recentThresholdRuns);
  const history = new RunHistory();
  const load = () => void history.load(recent, test);
  let gridOpen = $state(false);
  $effect(() => {
    if (reference) { history.runs = [reference]; return; }
    void test;
    untrack(load);
  });
  const runs = $derived(history.runs);
  // The limits of the test are in monitoring.json, unless the caller has its own list.
  const project = getContext<MonitoredProject>(monitoredProject);
  let original = "", limitError = $state(""), saving = $state(false);
  let config = $state.raw<Config>();
  async function read() {
    try {
      original = await invoke<string | null>("monitoring_settings", { path: project() }) ?? "";
      config = settings(original);
      limitError = "";
    } catch (error) { limitError = String(error); }
  }
  onMount(() => {
    if (given) return;
    const reread = () => void read();
    reread();
    window.addEventListener(settingsSaved, reread);
    return () => window.removeEventListener(settingsSaved, reread);
  });
  async function changeLimits(limits: Limit[]) {
    const next = settings(original);
    setLimits(next, test, limits);
    saving = true;
    try {
      await invoke("monitoring_settings", { path: project(), expected: original || null, text: JSON.stringify(next, null, 2) + "\n" });
      window.dispatchEvent(new Event(settingsSaved));
    } catch (error) { limitError = String(error); }
    finally { saving = false; }
  }
  const servers = $derived.by<ServerLimitList | undefined>(() => {
    if (given) return given;
    if (!config) return undefined;
    const machines = testMachines(config, test), limits = config.limits?.[test] ?? [];
    return machines.length || limits.length ? { machines, limits, change: list => void changeLimits(list) } : undefined;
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
      <Dropdown aria-label="Sample type" value={rule.scope} onchange={value => patch(i, {scope:value as Rule["scope"], name:undefined, transaction:undefined})}
        options={[{value:"request", label:"Requests"}, {value:"transaction", label:"Transactions"}]} />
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
      <Dropdown aria-label="Metric" value={rule.metric} options={metrics.map(value => ({value, label:metricLabels[value]}))}
        onchange={value => patch(i, {metric:value as Metric, condition:value === "peakRpm" ? ">=" : rule.metric === "peakRpm" ? "<=" : rule.condition})} />
      <Dropdown aria-label="Condition" value={rule.condition ?? "<="} options={conditions.map(value => ({value, label:value}))}
        onchange={value => patch(i, {condition:value as Rule["condition"]})} />
      <input aria-label="Limit" type="number" step="any" min="0" max={rule.metric === "errorPct" ? 100 : undefined} required value={rule.limit}
        onchange={e => { if (e.currentTarget.reportValidity()) patch(i, {limit: e.currentTarget.valueAsNumber}); }} />
      <button aria-label="Remove threshold" onclick={() => change(rules.filter((_, n) => i !== n))}>Remove</button>
    </div>
  {/each}
  {#if servers?.limits.length}
    <div class="servers" role="group" aria-label="Server limits">
      <h4>Servers</h4>
      <ServerLimits limits={servers.limits} machines={servers.machines} disabled={saving} change={servers.change} />
      {#if !given}<small>Saved in monitoring.json.</small>{/if}
    </div>
  {/if}
  <button onclick={() => change([...rules, { scope: "request", metric: "p95Ms", lte: 500 }])}>Add threshold</button>
  {#if servers?.machines.length}<button disabled={saving} onclick={() => servers.change([...servers.limits, { machine: servers.machines[0].id, metric: servers.machines[0].metrics[0], statistic: "avg", lte: 80 }])}>Add server limit</button>{/if}
  <button onclick={() => gridOpen = true}>Open threshold grid…</button>
  {#if limitError}<p role="alert">{limitError} <button onclick={read}>Reload server limits</button></p>{/if}
  {#if gridOpen}
    <ThresholdGrid {history} {test} samples={{ names, rules, change }} servers={servers?.machines.length ? servers : undefined}
      retry={reference ? undefined : load} close={() => gridOpen = false} />
  {/if}
</fieldset>

<style>
  fieldset { margin: .8rem 0; min-width: 0; }
  .rule { display: flex; gap: .45rem; align-items: center; flex-wrap: wrap; margin-bottom: .55rem; }
  input[type=number] { width: 6rem; }
  .servers { margin: .8rem 0; } h4 { margin: 0; font-size: 1em; } small { display: block; margin-top: .4rem; color: var(--dim); }
  [role=alert] { color: var(--bad); }
</style>
