<script lang="ts">
  import { tick } from "svelte";
  import type { Summary } from "./backend";
  import { metricLabels, savedVerdict } from "./thresholds";

  let { status, rules, scriptErrors = 0, error, name = "", showLabel = false }: {
    status?: string; scriptErrors?:number; error?:string; rules?: Summary["thresholds"]; name?: string; showLabel?: boolean;
  } = $props();
  const verdicts = $derived(rules?.map(savedVerdict));
  const failed = $derived(verdicts?.filter(rule => !rule.passed).length ?? 0);
  const outcome = $derived(!verdicts?.length ? "neutral" : failed ? "failed" : "passed");
  const label = $derived(outcome === "neutral" ? "No thresholds" : outcome === "passed" ? "Thresholds passed" : "Thresholds failed");
  const execution = $derived(scriptErrors ? `${scriptErrors.toLocaleString()} flow execution ${scriptErrors === 1 ? "error" : "errors"}`
    : error ? "Run error" : status === "failed" && !failed ? "Execution failed"
    : status && !["finished","failed"].includes(status) ? status.charAt(0).toUpperCase()+status.slice(1) : "");
  const description = $derived([name,label,execution,error].filter(Boolean).join(" · "));
  let opened = $state(false);
  let dialog = $state<HTMLDialogElement>();
  async function open() {
    opened = true;
    await tick();
    dialog?.showModal();
  }
</script>

{#snippet icon()}
  <span class="mark" class:passed={outcome === "passed"} class:failed={outcome === "failed"} aria-hidden="true">{outcome === "passed" ? "✓" : outcome === "failed" ? "×" : "–"}</span>
{/snippet}
{#if rules?.length}
  <button class="trigger" aria-label={description} title={description} aria-haspopup="dialog" onclick={open}>
    {@render icon()}{#if showLabel} Thresholds{/if}
  </button>
{:else}
  <span class="static" role="img" aria-label={description} title={description}>{@render icon()}{#if showLabel} {label}{/if}</span>
{/if}
{#if execution}<small class="execution" title={error ?? execution}>{execution}</small>{/if}
{#if opened && verdicts?.length}
  <dialog bind:this={dialog} onclose={() => opened = false} aria-label="Threshold results">
    <header><div><strong>Thresholds</strong><small>{name ? name + " · " : ""}{verdicts.length - failed} passed · {failed} failed</small></div>
      <form method="dialog"><button aria-label="Close threshold results">Close</button></form>
    </header>
    <div class="scroll"><table>
      <thead><tr><th>Scope / metric</th><th>Required</th><th>Observed</th><th>Result</th></tr></thead>
      <tbody>{#each verdicts as rule}
        <tr><th scope="row">{rule.transaction ? rule.transaction + " › " : ""}{rule.name ?? (rule.scope === "request" ? "All requests" : "All transactions")}<small>{rule.aggregation === "individual" ? "All Individual · " : !rule.name ? "All Combined · " : ""}{rule.name ? rule.scope + " · " : ""}{metricLabels[rule.metric]}</small></th>
          <td>{rule.condition ?? "<="} {rule.limit}</td><td>{rule.observed ?? "—"}</td>
          <td><span class:passed={rule.passed} class:failed={!rule.passed}>{rule.passed ? "✓ Pass" : "× Fail"}</span>{#if rule.reason}<small>{rule.reason}</small>{/if}</td></tr>
      {/each}</tbody>
    </table></div>
  </dialog>
{/if}

<style>
  .trigger,.static {display:inline-flex;align-items:center;justify-content:center;gap:.45rem;vertical-align:middle}
  .trigger {padding:3px 6px}
  .mark {display:inline-grid;place-items:center;width:1.2rem;height:1.2rem;border:1.5px solid currentColor;border-radius:50%;font-weight:700;line-height:1;color:var(--dim)}
  .passed {color:var(--ok,#229d67)} .failed {color:var(--bad)}
  dialog {color:var(--text);background:var(--panel);border:1px solid var(--line);border-radius:8px;padding:0;width:min(32rem,90vw);max-height:80vh;box-shadow:0 12px 48px #0004}
  dialog::backdrop {background:#0006}
  header {display:flex;align-items:center;justify-content:space-between;padding:.8rem 1rem}
  small {display:block;color:var(--dim);font-size:.8em;font-weight:normal}
  .scroll {overflow:auto;max-height:60vh}
  table {width:100%;border-collapse:collapse;font-size:.85rem;font-variant-numeric:tabular-nums}
  th,td {padding:.35rem .65rem;text-align:left;border-top:1px solid var(--line)}
  td {white-space:nowrap} tbody th {overflow-wrap:anywhere}
</style>
