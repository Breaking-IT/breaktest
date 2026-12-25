<script lang="ts">
  import { formatDateTime } from "./date-time";
  import { untrack } from "svelte";
  import EvaluateRun from "./EvaluateRun.svelte";
  import type { Backend, HistoryEdit, RunRecord } from "./backend";

  let {api, plan, config, runs, deleting, onClose, onSaved}: {
    api: Backend; plan: string; config?: string; runs: RunRecord[]; deleting: boolean;
    onClose: () => void; onSaved: (message: string) => void;
  } = $props();
  const run = $derived(runs[0]);
  let name = $state(untrack(() => run.name)), description = $state(untrack(() => run.description ?? ""));
  const duration = $derived(run.trimOriginUs == null && run.endedMs != null
    ? Math.max(run.seconds ?? 0,(run.endedMs - run.startedMs) / 1000) : run.seconds);
  let start = $state<number | undefined>(0);
  let end = $state<number | undefined>(untrack(() => duration == null ? undefined : Math.floor(duration * 1e6) / 1e6));
  const validRange = $derived(start != null && end != null && start >= 0 && end > start && (duration == null || end <= duration));
  let raw = $state(false), errors = $state(false);
  let tab = $state<"details" | "trim" | "clear" | "thresholds">("details");
  type Choice = { edit: HistoryEdit; title: string; description: string; success: string };
  function deletion(): Choice {
    const count = runs.length, label = count === 1 ? "run" : count + " runs";
    return { edit:{action:"delete",ids:runs.map(r => r.id)}, title:"Delete " + label,
      description:"Permanently delete all saved results for the following " + (count === 1 ? "run?" : "runs?"),
      success:count === 1 ? "Run deleted." : count + " runs deleted." };
  }
  let pending = $state<Choice | null>(untrack(() => deleting ? deletion() : null));
  let busy = $state(false), error = $state("");
  function close() { if (!busy) onClose(); }
  async function apply(edit: HistoryEdit, message: string) {
    if (busy) return;
    busy = true; error = "";
    try { await api.editResult(plan,edit); onSaved(message); }
    catch (e) { error = String(e); }
    finally { busy = false; }
  }
  async function exportRun() {
    if (busy) return;
    busy=true; error="";
    try { if (await api.exportResult(plan,run)) onSaved("Result exported."); }
    catch (e) { error=String(e); }
    finally { busy=false; }
  }
  function trim(copy: boolean) {
    if (!validRange || start == null || end == null) return;
    const edit: HistoryEdit = {action:"trim",id:run.id,start,end,copy};
    if (copy) { void apply(edit,"Trimmed copy saved."); return; }
    pending = {edit,title:"Trim original",description:`Keep ${start}–${end} s of “${run.name}” and permanently remove data outside this interval?`,success:"Run trimmed."};
  }
  function clearData() {
    const what = [raw && "raw request samples", errors && "error details"].filter(Boolean).join(" and ");
    pending = {edit:{action:"clear",id:run.id,raw,errors},title:"Clear data",description:`Permanently remove ${what} from “${run.name}”? Aggregate charts and error counts are kept.`,success:"Selected data cleared."};
  }
  function cancelConfirmation() {
    if (deleting) close();
    else {pending = null; error = "";}
  }
</script>

<dialog use:show class:wide={tab === "thresholds"} aria-labelledby="edit-run-title" oncancel={e=>{e.preventDefault();close();}}>
  <header><h2 id="edit-run-title">{pending?.title ?? (tab === "thresholds" ? "Evaluate thresholds" : "Edit test")}</h2><button aria-label="Close" disabled={busy} onclick={close}>×</button></header>
  {#if pending}
    <p>{pending.description}</p>
    {#if pending.edit.action === "delete"}<ul>{#each runs as item}<li>{item.name} <small>{formatDateTime(item.startedMs)}</small></li>{/each}</ul>{/if}
    <footer><button disabled={busy} onclick={cancelConfirmation}>Cancel</button>
      <button class="danger" disabled={busy} onclick={()=>pending && apply(pending.edit,pending.success)}>{busy ? "Working…" : pending.title}</button></footer>
  {:else}
    <p class="context">{run.test || run.name} · {formatDateTime(run.startedMs)}</p>
    <nav aria-label="Run settings">
      {#if tab === "details"}
        <button disabled={busy || !run.totals} onclick={()=>{tab="thresholds";error="";}}>{run.thresholds?.length ? "Re-evaluate thresholds…" : "Evaluate thresholds…"}</button>
        <button disabled={busy || !run.totals} onclick={exportRun}>Export result…</button>
        <button disabled={busy || !run.totals} onclick={()=>{tab="trim";error="";}}>Trim</button>
        <button disabled={busy || !run.totals} onclick={()=>{tab="clear";error="";}}>Clear data</button>
      {:else}
        <button disabled={busy} onclick={()=>{tab="details";error="";}}>Back</button>
      {/if}
    </nav>
    {#if tab === "details"}
      <form onsubmit={e=>{e.preventDefault();if(name.trim())void apply({action:"rename",id:run.id,name,description},"Run updated.");}}>
        <label>Run name<input required bind:value={name} disabled={busy} /></label>
        <label>Description<textarea rows="3" bind:value={description} disabled={busy}></textarea></label>
        <footer><button type="button" class="danger left" disabled={busy} onclick={()=>pending=deletion()}>Delete run…</button>
          <button type="button" disabled={busy} onclick={close}>Cancel</button><button class="primary" disabled={busy || !name.trim()}>Save changes</button></footer>
      </form>
    {:else if tab === "thresholds"}
      <EvaluateRun {api} {plan} {config} {run} {busy} {apply}/>
    {:else if tab === "trim"}
      {#if run.rawCleared}<p>Trimming requires the original raw requests, which were cleared.</p>
      {:else}
        <p>Keep a time range and recalculate the results for that interval.</p>
        <div class="range"><label>Start (s)<input type="number" min="0" step="any" bind:value={start} disabled={busy}/></label>
          <label>End (s)<input type="number" min="0" max={duration} step="any" bind:value={end} disabled={busy}/></label></div>
        <footer><button disabled={busy || !validRange} onclick={()=>trim(false)}>Trim original…</button>
          <button class="primary" disabled={busy || !validRange} onclick={()=>trim(true)}>{busy ? "Trimming…" : "Save trimmed copy"}</button></footer>
      {/if}
    {:else}
      <p>Keep the aggregate charts, percentiles, and error counts.</p>
      <label class="check"><input type="checkbox" bind:checked={raw} disabled={busy || run.rawCleared}/> Raw request samples{run.rawCleared ? " (cleared)" : ""}</label>
      <label class="check"><input type="checkbox" bind:checked={errors} disabled={busy || run.errorsCleared}/> Error details{run.errorsCleared ? " (cleared)" : ""}</label>
      <footer><button disabled={busy || !(raw || errors)} onclick={clearData}>Clear selected data…</button></footer>
    {/if}
  {/if}
  {#if error}<p role="alert">{error}</p>{/if}
</dialog>

<script module lang="ts">
  function show(el: HTMLDialogElement) { el.showModal(); }
</script>
<style>
  dialog{width:min(540px,90vw);box-sizing:border-box;padding:20px;border:1px solid var(--line);border-radius:9px;color:var(--text);background:var(--panel)}
  dialog::backdrop{background:#0008} header,footer,nav,.range,.check{display:flex;align-items:center;gap:8px}
  header{justify-content:space-between} h2{font-size:18px;margin:0} header button{font-size:18px;line-height:1}
  dialog.wide{width:min(870px,94vw);max-height:90vh;overflow:auto}
  nav{flex-wrap:wrap;border-bottom:1px solid var(--line);padding-bottom:10px;margin:12px 0}
  label{display:grid;gap:5px;margin:10px 0} input:not([type=checkbox]),textarea{box-sizing:border-box;width:100%}
  .range label{flex:1;min-width:0}.context,small{color:var(--dim)}ul{max-height:26vh;overflow:auto;padding-left:20px}li{overflow-wrap:anywhere;margin:5px 0}
  footer{justify-content:flex-end;margin-top:18px}.left{margin-right:auto}.danger,[role=alert]{color:var(--bad,#d64848)}
</style>
