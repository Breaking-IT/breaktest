<script lang="ts">
  // The rows that edit the pass/fail limits on server metrics.
  import {
    limitMetrics,
    statisticLabels,
    type Statistic,
    limitConditions,
    limitCondition,
    withCondition,
    type Limit,
    type LimitCondition,
  } from "./monitoring-setup";
  import type { LimitMachine } from "./server-limits";
  let {
    limits,
    machines,
    disabled = false,
    change,
  }: {
    limits: Limit[];
    machines: LimitMachine[];
    disabled?: boolean;
    change: (limits: Limit[]) => void;
  } = $props();
  function set(index: number, rule: Limit) {
    change(limits.map((l, i) => (i === index ? rule : l)));
  }
  const metricsOf = (id: string) =>
    machines.find((m) => m.id === id)?.metrics ?? Object.keys(limitMetrics);
</script>

<div class="limits">
{#each limits as rule, i}
  {@const metric = limitMetrics[rule.metric]}
  {@const condition = limitCondition(rule)}
  <fieldset class="limit" {disabled}>
    <select
      aria-label="Machine"
      value={rule.machine}
      onchange={(e) => {
        const machine = e.currentTarget.value;
        const metrics = metricsOf(machine);
        const { device, ...rest } = rule;
        set(i, metrics.includes(rule.metric) ? { ...rule, machine } : { ...rest, machine, metric: metrics[0] });
      }}
    >
      {#each [...new Set([...machines.map((m) => m.id), rule.machine])] as id}<option value={id}>{id}</option>{/each}
    </select>
    <select
      aria-label="Statistic"
      value={rule.statistic ?? "avg"}
      onchange={(e) => set(i, { ...rule, statistic: e.currentTarget.value as Statistic })}
    >
      {#each Object.entries(statisticLabels) as [name, label]}<option value={name}>{label}</option>{/each}
    </select>
    <select
      aria-label="Metric"
      value={rule.metric}
      onchange={(e) => {
        const { device, ...rest } = rule;
        set(i, { ...rest, metric: e.currentTarget.value });
      }}
    >
      {#each [...new Set([...metricsOf(rule.machine), rule.metric])] as name}<option value={name}
          >{limitMetrics[name]?.label ?? name}</option
        >{/each}
    </select>
    {#if metric?.device}<input
        aria-label="Device"
        placeholder={"Every " + metric.device}
        value={rule.device ?? ""}
        onchange={(e) => {
          const { device, ...rest } = rule;
          const name = e.currentTarget.value.trim();
          set(i, name ? { ...rest, device: name } : rest);
        }}
      />{/if}
    <select
      aria-label="Condition"
      value={condition}
      onchange={(e) => set(i, withCondition(rule, e.currentTarget.value as LimitCondition, rule[condition] ?? 80))}
    >
      {#each Object.entries(limitConditions) as [key, sign]}<option value={key}>{sign}</option>{/each}
    </select>
    <input
      class="number"
      type="number"
      min="0"
      step="any"
      aria-label="Limit"
      value={rule[condition]}
      onchange={(e) => {
        const value = e.currentTarget.valueAsNumber;
        if (Number.isFinite(value) && value >= 0) set(i, withCondition(rule, condition, value));
        else e.currentTarget.value = String(rule[condition] ?? "");
      }}
    />
    <span class="dim">{metric?.unit}</span>
    <button
      type="button"
      aria-label="Remove limit"
      title="Remove limit"
      onclick={() => change(limits.filter((_, n) => n !== i))}>×</button
    >
  </fieldset>
{/each}
</div>

<style>
  .limits {
    container-type: inline-size;
  }
  /* Beats the look that dialogs and forms give their own fieldsets. */
  fieldset.limit.limit {
    display: flex;
    flex-direction: row;
    align-items: center;
    gap: 6px;
    min-width: 0;
    margin: 8px 0 0;
    padding: 0;
    border: 0;
  }
  fieldset.limit input {
    flex: 1 1 6.5em;
    max-width: 12em;
    min-width: 0;
  }
  fieldset.limit .number {
    flex: 0 0 5em;
  }
  select {
    flex: 0 1 auto;
    min-width: 3.4em;
    text-overflow: ellipsis;
  }
  /* The metric gives up its spare room before a name is cut off. */
  select[aria-label="Metric"] {
    flex-shrink: 20;
    min-width: 6em;
  }
  .dim,
  button {
    flex: none;
  }
  button {
    margin-left: auto;
  }
  @container (max-width: 26rem) {
    fieldset.limit.limit {
      flex-wrap: wrap;
    }
  }
  .dim {
    color: var(--dim);
  }
</style>
