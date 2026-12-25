<script lang="ts">
  // The rows that edit the pass/fail limits on server metrics.
  import {
    limitMetrics,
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
      onchange={(e) => set(i, { ...rule, statistic: e.currentTarget.value as "avg" | "max" })}
    >
      <option value="avg">Average</option><option value="max">Maximum</option>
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

<style>
  /* Beats the look that dialogs and forms give their own fieldsets. */
  fieldset.limit.limit {
    display: flex;
    flex-direction: row;
    flex-wrap: wrap;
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
  button {
    margin-left: auto;
  }
  .dim {
    color: var(--dim);
  }
</style>
