<script lang="ts">
  import { tick } from "svelte";
  import type { MetricsPrecision, ServerLimit, Summary } from "./backend";
  import ThresholdResults from "./ThresholdResults.svelte";
  import { savedVerdict } from "./thresholds";
  import { formatDuration } from "./load-model";

  let { precision, status, rules, limits, scriptErrors = 0, warmup, error, name = "", showLabel = false }: {
    precision?: MetricsPrecision; status?: string; scriptErrors?:number; warmup?:number; error?:string; rules?: Summary["thresholds"]; limits?: ServerLimit[]; name?: string; showLabel?: boolean;
  } = $props();
  const verdicts = $derived([...(rules ?? []).map(savedVerdict), ...(limits ?? [])]);
  const failed = $derived(verdicts.filter(rule => !rule.passed).length);
  const outcome = $derived(!verdicts.length ? "neutral" : failed ? "failed" : "passed");
  const label = $derived(outcome === "neutral" ? "No thresholds" : outcome === "passed" ? "Thresholds passed" : "Thresholds failed");
  const execution = $derived(scriptErrors ? `${scriptErrors.toLocaleString()} flow execution ${scriptErrors === 1 ? "error" : "errors"}`
    : error ? "Run error" : status === "failed" && !failed ? "Execution failed"
    : status === "unfinalized" ? "Running"
    : status && !["finished","failed"].includes(status) ? status.charAt(0).toUpperCase()+status.slice(1) : "");
  const limited = $derived((rules ?? []).filter(rule => rule.limitedBelow).length);
  const description = $derived([name,label,limited ? "Limited percentile samples" : "",execution,error].filter(Boolean).join(" · "));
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
{#if verdicts.length}
  <button class="trigger" aria-label={description} title={description} aria-haspopup="dialog" onclick={open}>
    {@render icon()}{#if showLabel} Thresholds{/if}{#if limited}<span class="limited" aria-hidden="true">⚠{showLabel ? " Limited samples" : ""}</span>{/if}
  </button>
{:else}
  <span class="static" role="img" aria-label={description} title={description}>{@render icon()}{#if showLabel} {label}{/if}</span>
{/if}
{#if execution}<small class="execution" title={error ?? execution}>{execution}</small>{/if}
{#if opened && verdicts.length}
  <dialog bind:this={dialog} onclose={() => opened = false} aria-label="Threshold results">
    <header><div><strong>Thresholds</strong><small>{name ? name + " · " : ""}{verdicts.length - failed} passed · {failed} failed</small>
      {#if warmup && rules?.length}<small>The first {formatDuration(warmup)} of the load is left out as warm-up.</small>{/if}</div>
      <form method="dialog"><button aria-label="Close threshold results">Close</button></form>
    </header>
    <ThresholdResults {precision} {verdicts} />
  </dialog>
{/if}

<style>
  .trigger,.static {display:inline-flex;align-items:center;justify-content:center;gap:.45rem;vertical-align:middle}
  .trigger {padding:3px 6px}
  .mark {display:inline-grid;place-items:center;width:1.2rem;height:1.2rem;border:1.5px solid currentColor;border-radius:50%;font-weight:700;line-height:1;color:var(--dim)}
  .passed {color:var(--ok,#229d67)} .failed {color:var(--bad)}
  .limited {color:var(--warn,#b7791f)}
  dialog {color:var(--text);background:var(--panel);border:1px solid var(--line);border-radius:8px;padding:0;width:min(52rem,94vw);max-height:80vh;box-shadow:0 12px 48px #0004}
  dialog::backdrop {background:#0006}
  header {display:flex;align-items:center;justify-content:space-between;padding:.8rem 1rem}
  small {display:block;color:var(--dim);font-size:.8em;font-weight:normal}
</style>
