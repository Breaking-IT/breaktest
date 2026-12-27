<script lang="ts">
  import { formatDateTime } from "./date-time";
  import Dropdown from "./Dropdown.svelte";
  import { getContext, onMount, untrack } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { currentLimits, limitRows, monitoredProject, putLimit, suggestedServerLimit, upperStatistics, type LimitMachine, type LimitRow, type MonitoredProject, type ServerMetric } from "./server-limits";
  import { statisticLabels, type Limit, type Statistic } from "./monitoring-setup";
  import type { RunHistory } from "./recent-runs.svelte";
  import { scriptSampleNames, comparisonOf, metricLabels, suggestedLimit, suggestionSamples, writeRule, type Metric, type RecentRun, type Rule, type SourceRule } from "./thresholds";

  type Scope = Rule["scope"];
  /** The script's thresholds, the limits on servers, or both as two tabs that apply together. */
  let { history, test, samples, servers, retry, close }: {
    history: Pick<RunHistory, "runs" | "loading" | "error">; test: string;
    samples?: { names: ReturnType<typeof scriptSampleNames>; rules: SourceRule[]; change: (rules: SourceRule[]) => void };
    servers?: { machines: LimitMachine[]; limits: Limit[]; change: (limits: Limit[]) => void };
    /** Absent when there is only one run to choose from. */
    retry?: () => void;
    close: () => void;
  } = $props();
  const runs = $derived(history.runs), loading = $derived(history.loading);
  const names = $derived(samples?.names ?? scriptSampleNames([]));
  let tab = $state<"samples" | "servers">(untrack(() => samples ? "samples" : "servers"));
  let dialog: HTMLDialogElement;
  onMount(() => dialog.showModal());
  const project = getContext<MonitoredProject>(monitoredProject);
  let selectedRun = $state("");
  const runKey = (run: RecentRun) => run.id ?? String(run.at);
  // Server metrics are read when they are first shown. Without a choice, the latest run that has any.
  let measured = $state.raw<Record<string, ServerMetric[]>>({});
  let serverError = $state("");
  const picked = $derived(runs.find(run => runKey(run) === selectedRun));
  const monitored = $derived(runs.find(run => run.id && measured[run.id]?.length));
  const reference = $derived(picked ?? (tab === "servers" ? monitored : undefined) ?? runs[0]);
  const pendingRun = $derived(tab !== "servers" || serverError ? undefined
    : (picked ? [picked] : monitored ? [] : runs).find(run => run.id && !measured[run.id]));
  $effect(() => {
    const id = pendingRun?.id;
    if (!id) return;
    let current = true;
    invoke<ServerMetric[] | null>("monitoring_servers", { path: project(), id })
      .then(found => { if (current) measured = { ...measured, [id]: found ?? [] }; })
      .catch(error => { if (current) serverError = String(error); });
    return () => { current = false; };
  });
  const series = $derived(reference?.id ? measured[reference.id] ?? [] : []);
  const machineRows = $derived((servers?.machines ?? []).map(machine => ({ machine, rows: limitRows([machine], series) })));
  // Servers are open unless there are many. What the user toggles stays.
  let folded = $state<Record<string, boolean>>({});
  const isFolded = (id: string) => folded[id] ?? machineRows.length > 3;
  const chosenOn = (id: string) => Object.values(limitDrafts).filter(d => d.row.machine === id).length;
  let limitDrafts = $state<Record<string, { row: LimitRow; statistic: Statistic; value: string }>>({});
  function editLimit(key: string, row: LimitRow, statistic: Statistic, value: string) {
    if (value === "") delete limitDrafts[key];
    else limitDrafts[key] = { row, statistic, value };
  }
  const number = (n: number) => n.toLocaleString("en-US", { maximumFractionDigits: n >= 100 ? 0 : n >= 10 ? 1 : 2 });
  let margin = $state<number | undefined>(25);
  const validMargin = $derived(margin !== undefined && Number.isFinite(margin) && margin >= 0 && margin <= 100);
  const scopes: Scope[] = ["transaction", "request"];
  // Column order: response times from fastest to slowest, then throughput, then errors.
  const metrics: Metric[] = ["minMs", "avgMs", "p50Ms", "p75Ms", "p90Ms", "p95Ms", "p99Ms", "maxMs", "peakRpm", "errorPct", "failedCount"];
  type Draft = { rule: Rule; value: string };
  let drafts = $state<Record<string, Draft>>({});
  const sampleCount = $derived(Object.keys(drafts).length), serverCount = $derived(Object.keys(limitDrafts).length);
  const count = $derived(sampleCount + serverCount);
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
    return new Map([...scopes.flatMap(scope => suggestionSamples(source, scope)), ...source.filter(r => r.transaction && !r.tags)].map(r => [identity(r), r.values]));
  });
  const shortLabels: Record<Metric,string> = {droppedArrivals:"Dropped arrivals",minMs:"Min",avgMs:"Avg",p50Ms:"P50",p75Ms:"P75",p90Ms:"P90",p95Ms:"P95",p99Ms:"P99",maxMs:"Max",peakRpm:"Peak",errorPct:"Errors",failedCount:"Failed"};
  const unit = (metric: Metric) => metric.endsWith("Ms") ? "ms" : metric === "errorPct" ? "%" : metric === "peakRpm" ? "RPM" : "#";
  function edit(key: string, rule: Rule, value: string) {
    if (value === "") delete drafts[key];
    else drafts[key] = {rule, value};
  }
  function sameThreshold(a: Rule, b: Rule) {
    return !Object.keys(a.tags ?? {}).length && !Object.keys(b.tags ?? {}).length && (a.transaction ?? null) === (b.transaction ?? null) && a.scope === b.scope && (a.name ?? null) === (b.name ?? null)
      && (a.aggregation ?? "combined") === (b.aggregation ?? "combined") && a.metric === b.metric
      && (a.condition ?? "<=") === b.condition;
  }
  // Visiting a cell changes nothing. Its suggestion is taken with Tab or Enter.
  type Cell = { label: string; hint: string; value: string; measured: string; limit?: number; set: (value: string) => void };
  let visited = $state<Cell>();
  let cleared = false;
  function keydown(e: KeyboardEvent, cell: Cell) {
    const enter = e.key === "Enter";
    if (enter) e.preventDefault();
    // Tab after clearing a cell leaves it out.
    if ((enter || e.key === "Tab" && !e.shiftKey && !cleared) && !cell.value && cell.hint) cell.set(cell.hint);
  }
  const validDrafts = $derived(Object.values(drafts).every(({rule,value}) => value.trim() && Number.isFinite(Number(value)) && Number(value) >= 0 && (rule.metric !== "errorPct" || Number(value) <= 100))
    && Object.values(limitDrafts).every(({value}) => value.trim() && Number.isFinite(Number(value)) && Number(value) >= 0));
  function apply() {
    if (!validDrafts) return;
    const next = [...samples?.rules ?? []];
    for (const {rule, value} of Object.values(drafts)) {
      const index = next.findIndex(source => sameThreshold(comparisonOf(source), rule));
      const updated = writeRule({...rule, limit: Number(value)});
      if (index < 0) next.push(updated);
      else next[index] = updated;
    }
    if (sampleCount) samples?.change(next);
    if (serverCount && servers) {
      servers.change(Object.values(limitDrafts).reduce((list, {row, statistic, value}) => putLimit(list, row, statistic, Number(value)), servers.limits));
    }
    close();
  }
</script>

{#snippet cell(cell: Cell)}
  <input aria-label={cell.label} title={cell.measured ? "Measured " + cell.measured : undefined}
    type="text" inputmode="decimal" placeholder={cell.hint || "—"} value={cell.value} class:chosen={!!cell.value}
    onfocus={() => { visited = cell; cleared = false; }} onblur={() => visited = undefined}
    oninput={e => {
      const input = e.currentTarget, n = Number(input.value);
      input.setCustomValidity(input.value && (!input.value.trim() || !Number.isFinite(n) || n < 0 || n > (cell.limit ?? Infinity))
        ? (cell.limit ? `Enter a percentage from 0 to ${cell.limit}.` : "Enter a nonnegative number.") : "");
      cleared = !input.value;
      cell.set(input.value);
    }}
    onkeydown={e => keydown(e, cell)} />
{/snippet}

<dialog bind:this={dialog} onclose={close} aria-labelledby="threshold-grid-title">
  <form onsubmit={e => { e.preventDefault(); if (count) apply(); }}>
    <header>
      <div><h2 id="threshold-grid-title">{samples ? "Threshold grid" : "Suggest server limits"}</h2><p>Press Tab or Enter in a cell to accept its grey suggestion, or type your own limit. Clear a cell to leave it out.</p></div>
      <button type="button" aria-label="Close threshold grid" onclick={close}>×</button>
    </header>
    <div class="controls">
      <label>Reference run <Dropdown aria-label="Reference run" value={reference ? runKey(reference) : ""} onchange={value => selectedRun = value} disabled={!retry || !runs.length}
        placeholder={loading ? "Loading runs…" : "No saved run with samples"}
        options={runs.map(run => ({value:runKey(run), label:(run.name ?? test) + " · " + formatDateTime(run.at) + (run.stopped ? " · Stopped" : "")}))} /></label>
      <label>Headroom (%) <input type="number" min="0" max="100" step="any" required bind:value={margin} /></label>
      {#if retry}<button type="button" disabled={loading} onclick={() => { serverError = ""; measured = {}; retry(); }}>Refresh runs</button>{/if}
    </div>
    {#if samples && servers}
      <div class="tabs" role="tablist" aria-label="Limits on">
        {#each [["samples", "Requests and transactions", sampleCount], ["servers", "Servers", serverCount]] as const as [id, label, chosen]}
          <button type="button" role="tab" id={"threshold-tab-" + id} aria-controls="threshold-panel" aria-selected={tab === id} tabindex={tab === id ? 0 : -1}
            onclick={() => tab = id}
            onkeydown={e => { if (e.key === "ArrowLeft" || e.key === "ArrowRight") { tab = id === "samples" ? "servers" : "samples"; document.getElementById("threshold-tab-" + tab)?.focus(); } }}
            >{label}{#if chosen}<span class="badge" aria-label={chosen + " selected"}>{chosen}</span>{/if}</button>
        {/each}
      </div>
    {/if}
    {#if history.error}<p class="note" role="alert">{history.error}</p>{/if}
    {#if tab === "servers" && serverError}<p class="note" role="alert">{serverError}</p>{/if}
    {#if tab === "servers"}
      <p class="note" role="status">
        {#if loading || pendingRun}Reading server metrics…
        {:else if !runs.length}No saved run to suggest limits from. You can type your own.
        {:else if !series.length}{picked ? "This run has no server metrics. Choose another run or type your own limits." : "None of these runs has server metrics. Run the test with monitoring, or type your own limits."}
        {:else if !machineRows.some(({rows}) => rows.some(row => row.values.avg !== undefined))}This run monitored other machines. Choose another run or type your own limits.
        {:else}Measurements cover the whole run, including ramp-up.{/if}
      </p>
    {/if}
    <div class="scroll" id="threshold-panel" role={samples && servers ? "tabpanel" : undefined} aria-labelledby={samples && servers ? "threshold-tab-" + tab : undefined}>
      {#if tab === "servers"}
      <table class="servers" style:--metrics={upperStatistics.length}>
        <colgroup><col class="target" />{#each upperStatistics as _}<col class="metric" />{/each}</colgroup>
        <thead><tr><th scope="col">Server metric</th>{#each upperStatistics as statistic}<th scope="col" title={statisticLabels[statistic]}><small>at most</small>{statistic[0].toUpperCase() + statistic.slice(1)}</th>{/each}</tr></thead>
        {#each machineRows as { machine, rows } (machine.id)}
          {@const chosen = chosenOn(machine.id)}
          <tbody>
            <tr class="machine"><th scope="rowgroup" colspan={upperStatistics.length + 1}>
              <button type="button" aria-expanded={!isFolded(machine.id)} onclick={() => folded[machine.id] = !isFolded(machine.id)}>{isFolded(machine.id) ? "▸" : "▾"} {machine.id}</button>{#if chosen}<span class="badge" aria-label={chosen + " selected"}>{chosen}</span>{/if}
            </th></tr>
            {#each isFolded(machine.id) ? [] : rows as row (JSON.stringify([row.metric, row.device]))}
              {@const current = currentLimits(servers?.limits ?? [], row)}
              <tr><th scope="row" class="child">{row.label}{#if row.unit}<span class="unit">{row.unit}</span>{/if}{#if current}<small>Now {current}</small>{/if}</th>
                {#each upperStatistics as statistic}
                  {@const key = JSON.stringify([row.machine, row.metric, row.device, statistic])}
                  {@const value = row.values[statistic]}
                  <td>{@render cell({label: [row.machine, row.label, statisticLabels[statistic]].join(" "),
                    hint: value !== undefined && validMargin ? String(suggestedServerLimit(row.metric, value, margin!) ?? "") : "",
                    value: limitDrafts[key]?.value ?? "", measured: value === undefined ? "" : [number(value), row.unit].filter(Boolean).join(" "),
                    set: value => editLimit(key, row, statistic, value)})}</td>
                {/each}
              </tr>
            {/each}
          </tbody>
        {/each}
      </table>
      {:else}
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
                  <td>{@render cell({label: [row.transaction, row.scope, row.label].filter(Boolean).join(" ") + " " + metricLabels[metric], hint, value: drafts[key]?.value ?? "",
                    measured: observed === undefined ? "" : Number(observed.toFixed(metric === "errorPct" ? 2 : 0)) + (unit(metric) === "#" ? "" : " " + unit(metric)),
                    limit: metric === "errorPct" ? 100 : undefined, set: value => edit(key, rule, value)})}</td>
                {/each}
              </tr>
            {/each}
          </tbody>
      </table>
      {/if}
    </div>
    <footer><span aria-live="polite">{count} selected</span>
      {#if visited}<span class="visited">{visited.label}{#if visited.measured}{" · measured " + visited.measured}{/if}{#if visited.hint}{" · suggested " + visited.hint}{:else if visited.measured}{" · no suggestion"}{/if}</span>{/if}<button type="button" onclick={close}>Cancel</button><button class="apply" disabled={!count || !validDrafts}>{samples ? "Apply thresholds" : "Apply limits"}</button></footer>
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
  .tabs {display:flex;gap:.25rem;padding:0 1rem}
  .tabs button {background:none;border:0;border-bottom:2px solid transparent;border-radius:0;padding:.45rem .6rem;color:var(--dim)}
  .tabs button[aria-selected=true] {border-color:var(--accent);color:var(--text)}
  .badge {margin-left:.4rem;padding:0 .4rem;border-radius:1rem;background:var(--accent);color:var(--panel);font-size:.75rem}
  .note {margin:0;padding:.5rem 1rem} .note[role=alert] {color:var(--bad)}
  .servers .child {padding-left:1rem}
  .servers .machine th {padding:.7rem .25rem .3rem .5rem;font-weight:600} .unit {margin-left:.35rem;color:var(--dim);font-weight:normal}
  footer {justify-content:flex-end} footer span {color:var(--dim);white-space:nowrap} footer > button:first-of-type {margin-left:auto}
  .visited {overflow:hidden;text-overflow:ellipsis;min-width:0}
</style>
