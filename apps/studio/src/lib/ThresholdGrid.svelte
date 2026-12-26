<script lang="ts">
  import Dropdown from "./Dropdown.svelte";
  import { onMount } from "svelte";
  import { scriptSampleNames, comparisonOf, metricLabels, suggestedLimit, suggestionSamples, writeRule, type Metric, type RecentRun, type Rule, type SourceRule } from "./thresholds";

  type Scope = Rule["scope"];
  let { runs, names, test, rules, loading, historyError, retry, change, close, fixed = false }: {
    fixed?: boolean;
    runs: RecentRun[]; names: ReturnType<typeof scriptSampleNames>; test: string; rules: SourceRule[];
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
  // Column order: response times from fastest to slowest, then throughput, then errors.
  const metrics: Metric[] = ["minMs", "avgMs", "p50Ms", "p75Ms", "p90Ms", "p95Ms", "p99Ms", "maxMs", "peakRpm", "errorPct", "failedCount"];
  type Draft = { rule: Rule; value: string };
  let drafts = $state<Record<string, Draft>>({});
  const count = $derived(Object.keys(drafts).length);
  type Row = { scope: Scope; name: string | null; label: string; transaction?: string; individual?: boolean; expandable?: boolean };
  let expanded = $state<Record<string, boolean>>({});
  const rows = $derived.by(() => {
    const result: Row[] = [];
    for (const scope of scopes) {
      const label = scope === "transaction" ? "transactions" : "requests";
      result.push({scope, name:null, label:"All " + label + " combined"}, {scope, name:null, label:"Each " + label.slice(0,-1), individual:true});
    }
    const nested = new Set<string>();
    for (const name of [...names.transaction].sort()) {
      const children = [...(names.children.get(name) ?? [])].sort();
      result.push({scope:"transaction", name, label:name, expandable:!!children.length});
      for (const child of children) {
        nested.add(child);
        if (expanded[JSON.stringify(name)]) result.push({scope:"request", name:child, label:child, transaction:name});
      }
    }
    for (const name of [...names.request].sort()) {
      if (!nested.has(name) || names.standalone.has(name)) result.push({scope:"request", name, label:name});
    }
    return result;
  });
  const identity = (r: {scope: Scope; name?: string | null; individual?: boolean; transaction?: string}) =>
    JSON.stringify([r.scope, r.name, !!r.individual, r.transaction]);
  const observations = $derived.by(() => {
    const source = reference?.observations ?? [];
    return new Map([...scopes.flatMap(scope => suggestionSamples(source, scope)), ...source.filter(r => r.transaction)].map(r => [identity(r), r.values]));
  });
  const shortLabels: Record<Metric,string> = {droppedArrivals:"Dropped arrivals",minMs:"Min",avgMs:"Avg",p50Ms:"P50",p75Ms:"P75",p90Ms:"P90",p95Ms:"P95",p99Ms:"P99",maxMs:"Max",peakRpm:"Peak",errorPct:"Errors",failedCount:"Failed"};
  const unit = (metric: Metric) => metric.endsWith("Ms") ? "ms" : metric === "errorPct" ? "%" : metric === "peakRpm" ? "RPM" : "#";
  function edit(key: string, rule: Rule, value: string) {
    if (value === "") delete drafts[key];
    else drafts[key] = {rule, value};
  }
  function sameThreshold(a: Rule, b: Rule) {
    return (a.transaction ?? null) === (b.transaction ?? null) && a.scope === b.scope && (a.name ?? null) === (b.name ?? null)
      && (a.aggregation ?? "combined") === (b.aggregation ?? "combined") && a.metric === b.metric
      && (a.condition ?? "<=") === b.condition;
  }
  const validDrafts = $derived(Object.values(drafts).every(({rule,value}) => value.trim() && Number.isFinite(Number(value)) && Number(value) >= 0 && (rule.metric !== "errorPct" || Number(value) <= 100)));
  function apply() {
    if (!validDrafts) return;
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
      <label>Reference run <Dropdown aria-label="Reference run" value={reference ? runKey(reference) : ""} onchange={value => selectedRun = value} disabled={fixed || !runs.length}
        placeholder={loading ? "Loading runs…" : "No saved run with samples"}
        options={runs.map(run => ({value:runKey(run), label:(run.name ?? test) + " · " + new Date(run.at).toLocaleString() + (run.stopped ? " · Stopped" : "")}))} /></label>
      <label>Headroom (%) <input type="number" min="0" max="100" step="any" required bind:value={margin} /></label>
      {#if !fixed}<button type="button" disabled={loading} onclick={retry}>Refresh runs</button>{/if}
    </div>
    {#if historyError}<p role="alert">{historyError}</p>{/if}
    <div class="scroll">
      <table style:--metrics={metrics.length}>
        <colgroup><col class="target" />{#each metrics as _}<col class="metric" />{/each}</colgroup>
        <thead><tr><th scope="col">Target</th>{#each metrics as metric}<th scope="col" title={metricLabels[metric]}><small>{unit(metric)}</small>{shortLabels[metric]}</th>{/each}</tr></thead>
        <tbody>
          {#each rows as row (identity(row))}
            <tr><th scope="row" class:child={!!row.transaction}>
              {#if row.expandable && row.name}
                <button type="button" aria-expanded={!!expanded[JSON.stringify(row.name)]} onclick={() => {const key = JSON.stringify(row.name); expanded[key] = !expanded[key];}}>{expanded[JSON.stringify(row.name)] ? "▾" : "▸"} {row.label}</button>
              {:else}{row.label}{/if}
            </th>
                {#each metrics as metric}
                  {@const key = JSON.stringify([identity(row), metric])}
                  {@const rule = {scope: row.scope, name: row.name, transaction: row.transaction, aggregation: row.individual ? "individual" as const : undefined, metric, condition: metric === "peakRpm" ? ">=" as const : "<=" as const, limit: 0}}
                  {@const observed = observations.get(identity(row))?.[metric]}
                  {@const hint = observed !== undefined && validMargin ? String(suggestedLimit(metric, observed, margin!)) : ""}
                  <td><input aria-label={[row.transaction, row.scope, row.label].filter(Boolean).join(" ") + " " + metricLabels[metric]}
                    title={observed === undefined ? "Enter a limit" : "Observed " + Number(observed.toFixed(metric === "errorPct" ? 2 : 0)) + " · Click or press Enter to use suggestion"}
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
      </table>
    </div>
    <footer><span aria-live="polite">{count} selected</span><button type="button" onclick={close}>Cancel</button><button class="apply" disabled={!count || !validDrafts}>Apply thresholds</button></footer>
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
  /* Every metric column is equally wide; Target takes the rest but never less than its minimum, so a
     narrow dialog scrolls sideways with Target pinned on the left. */
  table {--target:13rem;--metric:4.25rem;table-layout:fixed;border-spacing:0;width:100%;min-width:calc(var(--target) + var(--metrics) * var(--metric));font-size:.84rem;font-variant-numeric:tabular-nums}
  col.target {width:auto;min-width:var(--target)} col.metric {width:var(--metric)}
  th,td {box-sizing:border-box;padding:.2rem .25rem;text-align:left;border-bottom:1px solid var(--line)}
  thead th {position:sticky;top:0;z-index:2;background:var(--panel);white-space:nowrap;vertical-align:bottom}
  /* Above the inputs, whose dimmed placeholders paint in a layer of their own. */
  th:first-child {position:sticky;left:0;z-index:1;background:var(--panel);overflow-wrap:anywhere}
  thead th:first-child {z-index:3}
  th small {display:block;color:var(--dim);font-weight:normal}
  th.child {padding-left:1.8rem;font-weight:normal} th button {background:none;border:0;text-align:left;color:inherit;font:inherit;padding:0} thead th:not(:first-child) {text-align:right}
  td input {box-sizing:border-box;width:100%;min-width:0;margin:0;padding:.25rem;text-align:right;font:inherit}
  td input::placeholder {color:var(--dim);opacity:.8}
  td input.chosen {border-color:var(--accent);color:var(--text)}
  td input:invalid {border-color:var(--bad)}
  footer {justify-content:flex-end} footer span {margin-right:auto;color:var(--dim)}
</style>
