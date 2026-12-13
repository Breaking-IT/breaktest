<script lang="ts">
  import type { Summary } from "./backend";
  import { metricLabels } from "./thresholds";
  let { verdicts }: { verdicts: NonNullable<Summary["thresholds"]> } = $props();
</script>

<div class="scroll"><table>
  <thead><tr><th>Scope / metric</th><th>Required</th><th>Observed</th><th>Result</th></tr></thead>
  <tbody>{#each verdicts as rule}
    <tr><th scope="row">{rule.transaction ? rule.transaction + " › " : ""}{rule.name ?? (rule.scope === "request" ? "All requests" : "All transactions")}<small>{rule.aggregation === "individual" ? "All Individual · " : !rule.name ? "All Combined · " : ""}{rule.name ? rule.scope + " · " : ""}{metricLabels[rule.metric]}</small></th>
      <td>{rule.condition ?? "<="} {rule.limit}</td><td>{rule.observed ?? "—"}</td>
      <td><span class:passed={rule.passed} class:failed={!rule.passed}>{rule.passed ? "✓ Pass" : "× Fail"}</span>{#if rule.reason}<small>{rule.reason}</small>{/if}</td></tr>
  {/each}</tbody>
</table></div>

<style>
  .passed {color:var(--ok,#229d67)} .failed {color:var(--bad)}
  small {display:block;color:var(--dim);font-size:.8em;font-weight:normal}
  .scroll {overflow:auto;max-height:60vh}
  table {width:100%;border-collapse:collapse;font-size:.85rem;font-variant-numeric:tabular-nums}
  th,td {padding:.35rem .65rem;text-align:left;border-top:1px solid var(--line)}
  td {white-space:nowrap} tbody th {overflow-wrap:anywhere}
</style>
