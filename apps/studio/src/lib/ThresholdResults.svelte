<script lang="ts">
  import type { MetricsPrecision, ServerLimit, Summary } from "./backend";
  import { metricLabels } from "./thresholds";
  import { formatChartMetric, timingDigits } from "./live-chart";
  type Verdicts = (NonNullable<Summary["thresholds"]>[number] | ServerLimit)[];
  let { verdicts, precision = "milliseconds" }: { verdicts: Verdicts; precision?: MetricsPrecision } = $props();
  function observed(rule: Verdicts[number]) {
    const n = rule.observed;
    if (n == null) return "—";
    // An average of server readings has no useful digits beyond these, unless they decide.
    if (rule.scope === "server") return n.toFixed(2) === rule.limit.toFixed(2) ? n : Number(n.toFixed(2));
    if (!rule.metric.endsWith("Ms")) return n;
    const format = (v:number) => formatChartMetric(v, "ms", timingDigits(precision));
    if (n !== rule.limit && format(n) === format(rule.limit)) return (n > rule.limit ? "> " : "< ") + rule.limit;
    return format(n);
  }
</script>

<div class="scroll"><table>
  <thead><tr><th>Scope / metric</th><th>Required</th><th>Observed</th><th>Samples</th><th>Result</th></tr></thead>
  <tbody>{#each verdicts as rule}
    <tr>{#if rule.scope === "server"}<th scope="row">{rule.name}<small>server · {rule.metric}</small></th>{:else}<th scope="row">{rule.transaction ? rule.transaction + " › " : ""}{rule.name ?? (rule.scope === "test" ? "Entire test" : rule.scope === "request" ? "All requests" : "All transactions")}<small>{rule.aggregation === "individual" ? "All Individual · " : !rule.name && rule.scope !== "test" ? "All Combined · " : ""}{rule.name ? rule.scope + " · " : ""}{metricLabels[rule.metric]}</small>{#each Object.entries(rule.tags ?? {}) as [key,value]}<small>{key}={value}</small>{/each}</th>{/if}
      <td>{rule.condition ?? "<="} {rule.limit}</td><td>{observed(rule)}</td>
      <td>
        {#if rule.scope === "server" || rule.scope === "test"}—
        {:else if rule.sampleCount == null}Unavailable
        {:else}
          {@const percentile = /^p\d+Ms$/.test(rule.metric)}
          <span title={percentile ? "Interpolated at p × (n − 1) using successful timings in whole milliseconds." : undefined}>{rule.sampleCount.toLocaleString()} {percentile || rule.metric === "peakRpm" ? "successful" : "completed"}</span>
          {#if rule.limitedBelow}<small class="limited">⚠ Limited samples (below {rule.limitedBelow})</small>{/if}
        {/if}
      </td>
      <td><span class:passed={rule.passed} class:failed={!rule.passed}>{rule.passed ? "✓ Pass" : "× Fail"}</span>{#if rule.reason}<small>{rule.reason}</small>{/if}</td></tr>
  {/each}</tbody>
</table></div>

<style>
  .passed {color:var(--ok,#229d67)} .failed {color:var(--bad)}
  small {display:block;color:var(--dim);font-size:.8em;font-weight:normal}
  small.limited {color:var(--warn, #b7791f);font-weight:600}
  .scroll {overflow:auto;max-height:60vh}
  table {width:100%;border-collapse:collapse;font-size:.85rem;font-variant-numeric:tabular-nums}
  th,td {padding:.35rem .65rem;text-align:left;border-top:1px solid var(--line)}
  td {white-space:nowrap} tbody th {overflow-wrap:anywhere}
</style>
