<script lang="ts">
  import { onMount } from "svelte";
  import { comparisonOf, metricLabels, suggestedLimit, suggestionSamples, writeRule, type Metric, type RecentRun, type Rule, type SourceRule } from "./thresholds";

  type Scope = Rule["scope"];
  let { runs, names, test, rules, loading, historyError, retry, change, close }: {
    runs: RecentRun[]; names: Record<Scope, Set<string>>; test: string; rules: SourceRule[];
    loading: boolean; historyError: string; retry: () => void; change: (rules: SourceRule[]) => void; close: () => void;
  } = $props();
  let dialog: HTMLDialogElement;
  onMount(() => dialog.showModal());
  let selectedRun = $state("");
  const runKey = (run: RecentRun) => run.id ?? String(run.at);
  const reference = $derived(runs.find(run => runKey(run) === selectedRun) ?? runs[0]);
  let margin = $state<number | undefined>(25);
  const validMargin = $derived(margin !== undefined && Number.isFinite(margin) && margin >= 0 && margin <= 100);
  const scopes: Scope[] = ["transaction", "request"];
  const metrics: Metric[] = ["p95Ms", "errorPct", "peakRpm", "avgMs", "p99Ms", "failedCount", "minMs", "p50Ms", "p75Ms", "p90Ms", "maxMs"];
  type Draft = { rule: Rule; value: string };
  let drafts = $state<Record<string, Draft>>({});
  const count = $derived(Object.keys(drafts).length);
  const groups = $derived.by(() => scopes.map(scope => {
    const observations = suggestionSamples(reference?.observations ?? [], scope);
    const rows = [
      { name: null, individual: false, label: "All Combined" },
      { name: null, individual: true, label: "All Individual" },
      ...Array.from(names[scope]).sort((a,b) => a.localeCompare(b)).map(name => ({ name, individual: false, label: name })),
    ];
    const observed = new Map(observations.map(row => [JSON.stringify([row.name, !!row.individual]), row.values]));
    return { scope, rows: rows.map(row => ({ ...row, values: observed.get(JSON.stringify([row.name, row.individual])) })) };
  }));
  function edit(key: string, rule: Rule, value: string) {
    if (value === "") delete drafts[key];
    else drafts[key] = {rule, value};
  }
  function sameThreshold(a: Rule, b: Rule) {
    return a.scope === b.scope && (a.name ?? null) === (b.name ?? null)
      && (a.aggregation ?? "combined") === (b.aggregation ?? "combined") && a.metric === b.metric
      && (a.condition ?? "<=") === b.condition;
  }
  function apply() {
    const next = [...rules];
    for (const {rule, value} of Object.values(drafts)) {
      const index = next.findIndex(source => sameThreshold(comparisonOf(source), rule));
      const updated = writeRule({...rule, limit: Number(value)});
      if (index < 0) next.push(updated);
      else next[index] = updated;
    }
    change(next);
    close();
  }
</script>

<dialog bind:this={dialog} onclose={close} aria-labelledby="threshold-grid-title">
  <form onsubmit={e => { e.preventDefault(); if (count) apply(); }}>
    <header>
      <div><h2 id="threshold-grid-title">Threshold grid</h2><p>Click a grey suggestion to use it, or type your own limit. Clear a cell to leave it out.</p></div>
      <button type="button" aria-label="Close threshold grid" onclick={close}>×</button>
    </header>
    <div class="controls">
      <label>Reference run <select value={reference ? runKey(reference) : ""} onchange={e => selectedRun = e.currentTarget.value} disabled={!runs.length}>
        {#if !runs.length}<option value="">{loading ? "Loading runs…" : "No reference run"}</option>{/if}
        {#each runs as run}<option value={runKey(run)}>{run.name ?? test} · {new Date(run.at).toLocaleString()}</option>{/each}
      </select></label>
      <label>Headroom (%) <input type="number" min="0" max="100" step="any" required bind:value={margin} /></label>
      <button type="button" disabled={loading} onclick={retry}>Refresh runs</button>
    </div>
    {#if historyError}<p role="alert">{historyError}</p>{/if}
    <div class="scroll">
      <table>
        <thead><tr><th scope="col">Target</th>{#each metrics as metric}<th scope="col">{metricLabels[metric]}<small>{metric === "peakRpm" ? "≥ minimum" : "≤ maximum"}</small></th>{/each}</tr></thead>
        {#each groups as group}
          <tbody>
            <tr class="group"><th scope="rowgroup" colspan={metrics.length + 1}>{group.scope === "request" ? "Requests" : "Transactions"}</th></tr>
            {#each group.rows as row}
              <tr><th scope="row">{row.label}</th>
                {#each metrics as metric}
                  {@const key = JSON.stringify([group.scope, row.name, row.individual, metric])}
                  {@const rule = {scope: group.scope, name: row.name, aggregation: row.individual ? "individual" as const : undefined, metric, condition: metric === "peakRpm" ? ">=" as const : "<=" as const, limit: 0}}
                  {@const observed = row.values?.[metric]}
                  {@const hint = observed !== undefined && validMargin ? String(suggestedLimit(metric, observed, margin!)) : ""}
                  <td><input aria-label={group.scope + " " + row.label + " " + metricLabels[metric]}
                    title={observed === undefined ? "Enter a limit" : "Observed " + observed + " · Click or press Enter to use suggestion"}
                    type="text" inputmode="decimal" placeholder={hint || "—"} value={drafts[key]?.value ?? ""}
                    class:chosen={!!drafts[key]}
                    oninput={e => {
                      const input = e.currentTarget;
                      const n = Number(input.value);
                      input.setCustomValidity(input.value && (!input.value.trim() || !Number.isFinite(n) || n < 0 || (metric === "errorPct" && n > 100))
                        ? (metric === "errorPct" ? "Enter a percentage from 0 to 100." : "Enter a nonnegative number.") : "");
                      edit(key, rule, input.value);
                    }}
                    onclick={e => { if (!drafts[key] && hint) { e.currentTarget.value = hint; edit(key, rule, hint); e.currentTarget.select(); } }}
                    onkeydown={e => { if (e.key === "Enter") { e.preventDefault(); if (!drafts[key] && hint) edit(key, rule, hint); } }}
                  /></td>
                {/each}
              </tr>
            {/each}
          </tbody>
        {/each}
      </table>
    </div>
    <footer><span aria-live="polite">{count} selected</span><button type="button" onclick={close}>Cancel</button><button class="apply" disabled={!count}>Apply thresholds</button></footer>
  </form>
</dialog>

<style>
  dialog {box-sizing:border-box;width:min(94vw,84rem);max-width:none;max-height:90vh;padding:0;color:var(--text);background:var(--panel);border:1px solid var(--line);border-radius:10px;box-shadow:0 15px 60px #0005}
  dialog::backdrop {background:#0007}
  form {display:flex;flex-direction:column;max-height:88vh}
  header,.controls,footer {display:flex;align-items:center;gap:.8rem;padding:.85rem 1rem}
  header {justify-content:space-between;align-items:flex-start}
  h2 {font-size:1.15rem;margin:0} p {margin:.35rem 0 0;color:var(--dim)}
  .controls {flex-wrap:wrap;padding-top:.2rem} label {display:flex;align-items:center;gap:.45rem}
  .controls input {width:4rem} .scroll {overflow:auto;border-block:1px solid var(--line)}
  table {border-spacing:0;width:100%;font-size:.84rem;font-variant-numeric:tabular-nums}
  th,td {padding:.35rem .45rem;text-align:left;border-bottom:1px solid var(--line)}
  thead th {position:sticky;top:0;z-index:1;background:var(--panel);white-space:nowrap}
  th:first-child {position:sticky;left:0;background:var(--panel);max-width:18rem;min-width:9rem;overflow-wrap:anywhere}
  thead th:first-child {z-index:2}
  th small {display:block;color:var(--dim);font-weight:normal}
  .group th {background:var(--bg);font-weight:650}
  td input {box-sizing:border-box;width:100%;min-width:5rem;text-align:right;font:inherit}
  td input::placeholder {color:var(--dim);opacity:.8}
  td input.chosen {border-color:var(--accent);color:var(--text)}
  td input:invalid {border-color:var(--bad)}
  footer {justify-content:flex-end} footer span {margin-right:auto;color:var(--dim)}
</style>
