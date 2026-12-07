<script lang="ts">
  // File › Export Single File…: writes the chosen flows of the open project as one `.ts` plan
  // that runs on its own: the code they use from other files, one profile and the chosen
  // tests. The project stays as it is. Data files the flows read are not part of the file;
  // they must be beside it, at the paths listed. The file is proposed beside the project's
  // folder, not in it: there the project's check would report it as a flow module that
  // nothing imports.
  import { onMount } from "svelte";
  import type { Backend } from "./backend.ts";
  import Dropdown from "./Dropdown.svelte";
  import { isProjectPlan, parentFolder } from "./save-as.ts";
  import { singleFileProject, suggestedFileName, type SingleFile, type SingleFileProject } from "./single-file.ts";

  let { api, plan, folder, sources, onClose }: {
    api: Backend;
    /** The project's breaktest.config.ts (or the .ts file of a single-file plan). */
    plan: string;
    /** The project folder: the file is proposed beside it (in it, for a plan in one file). */
    folder: string;
    /** The project's TypeScript files as Studio holds them (unsaved edits too), by path relative to the project folder, the configuration under "". */
    sources: () => Promise<Record<string, string>>;
    onClose: () => void;
  } = $props();

  let project = $state<SingleFileProject | null>(null);
  let loadError = $state("");
  // What the user unticked, so that what appears later is selected by default.
  let excludedFlows = $state<string[]>([]);
  let excludedTests = $state<string[]>([]);
  let profile = $state<string | null>(null);
  let phase = $state<"ask" | "checking" | "writing" | "done" | "failed">("ask");
  let error = $state("");
  let exported = $state<{ path: string; file: SingleFile; flows: number; profile: string | null; tests: number; inProject: boolean } | null>(null);

  onMount(async () => {
    try {
      const loaded = singleFileProject(await sources(), plan.split(/[\\/]/).pop()!);
      profile = loaded.defaultProfile;
      project = loaded;
    } catch (e) {
      loadError = e instanceof Error ? e.message : String(e);
    }
  });

  const chosenFlows = $derived(project ? project.flows.filter(f => !excludedFlows.includes(f.id)).map(f => f.id) : []);
  const offers = $derived(project ? project.testsFor(chosenFlows) : []);
  const chosenTests = $derived(offers.filter(o => !o.blocked && !excludedTests.includes(o.name)).map(o => o.name));
  const preview = $derived.by((): { file?: SingleFile; error?: string } => {
    if (!project || !chosenFlows.length) return {};
    try { return { file: project.build({ flows: chosenFlows, profile, tests: chosenTests }) }; }
    catch (e) { return { error: e instanceof Error ? e.message : String(e) }; }
  });
  const busy = $derived(phase === "checking" || phase === "writing");
  const profileOptions = $derived((project?.profiles ?? []).map(p => ({ value: p.name, label: p.isDefault ? `${p.name} (default)` : p.name })));

  function toggle(list: string[], key: string, on: boolean) {
    return on ? list.filter(k => k !== key) : list.includes(key) ? list : [...list, key];
  }

  async function exportFile() {
    if (!project) return;
    error = "";
    try {
      const built = project.build({ flows: chosenFlows, profile, tests: chosenTests });
      const separator = folder.includes("\\") && !folder.includes("/") ? "\\" : "/";
      const where = isProjectPlan(plan) ? parentFolder(folder) : folder;
      const picked = await api.pickSavePlan(`${where}${where && !/[\\/]$/.test(where) ? separator : ""}${suggestedFileName(project, chosenFlows)}`);
      if (!picked) return;
      const out = picked.toLowerCase().endsWith(".ts") ? picked : `${picked}.ts`;
      const target = out.replace(/\\/g, "/");
      const keys = Object.keys(await sources()).filter(k => k);
      if (target === plan.replace(/\\/g, "/") || keys.some(k => target === `${folder.replace(/\\/g, "/")}/${k}`)) {
        error = `${out} is a file of the project; choose another name or location.`;
        phase = "failed";
        return;
      }
      if (api.configurationCheck) {
        phase = "checking";
        const virtual = `${folder}/.single-file-export.ts`;
        let problems: string[] = [];
        try {
          const checked = await api.configurationCheck(virtual, { [virtual]: built.text });
          problems = (checked.diagnostics ?? []).filter(d => d.severity === "error").map(d => `line ${d.line}: ${d.message}`);
        } catch { /* the engine is not available: the file is written unchecked */ }
        if (problems.length) {
          error = `The file does not check, so nothing was written:\n${problems.join("\n")}`;
          phase = "failed";
          return;
        }
      }
      phase = "writing";
      await api.save(out, built.text);
      const inside = `${folder.replace(/\\/g, "/").replace(/\/+$/, "")}/`;
      exported = { path: out, file: built, flows: chosenFlows.length, profile, tests: chosenTests.length, inProject: isProjectPlan(plan) && inside !== "/" && target.startsWith(inside) };
      phase = "done";
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
      phase = "failed";
    }
  }

  function close() { if (!busy) onClose(); }
  /** What a test or flow that names another profile does in the file. */
  const runsWith = $derived(profile ? `runs with ${profile} in the file` : "runs without a profile in the file");
  const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;
</script>

<svelte:window onkeydown={(event) => { if (event.key === "Escape") { event.preventDefault(); close(); } }} />

{#snippet dataFiles(files: string[])}
  <div class="warn">
    <p>The file reads data files that are not part of it. Put them in the folder you save it in, at these paths:</p>
    <ul>{#each files as file (file)}<li><code>{file}</code></li>{/each}</ul>
  </div>
{/snippet}

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={close}>
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="sheet" role={phase === "failed" || loadError ? "alertdialog" : "dialog"} tabindex="-1" aria-labelledby="export-single-title" aria-busy={busy} onclick={(event) => event.stopPropagation()}>
    {#if loadError}
      <h3 id="export-single-title">Export single file</h3>
      <pre class="error">{loadError}</pre>
      <div class="actions"><button class="primary" onclick={onClose}>Close</button></div>
    {:else if !project}
      <h3 id="export-single-title">Export single file</h3>
      <p class="dim">Reading the project…</p>
    {:else if phase === "done" && exported}
      <h3 id="export-single-title">Single file exported</h3>
      <p class="path">{exported.path}</p>
      <p class="dim">{plural(exported.flows, "flow")}{exported.profile ? `, profile ${exported.profile}` : ""}{exported.tests ? `, ${plural(exported.tests, "test")}` : ""}. Run it as it is with <code>bt run</code>, or open it in Studio with File › Open Plan File.</p>
      {#if exported.file.dataFiles.length}{@render dataFiles(exported.file.dataFiles)}{/if}
      {#if exported.inProject}<p class="warn">The file is in the project's folder, where the project's check reports it as a flow module that nothing imports. Move it out of the folder to keep the project as it was.</p>{/if}
      {#if exported.file.notes.length}
        <ul class="dim">{#each exported.file.notes as note (note)}<li>{note}</li>{/each}</ul>
      {/if}
      <div class="actions"><button class="primary" onclick={onClose}>OK</button></div>
    {:else}
      <h3 id="export-single-title">Export single file</h3>
      <p class="dim">Writes the chosen flows as one <code>.ts</code> plan that runs on its own: the code they use from other files, one profile and the chosen tests. The project stays as it is.</p>

      <div class="head">
        <span class="label">Flows</span>
        {#if project.flows.length > 1}
          <span class="bulk">
            <button class="link" onclick={() => (excludedFlows = [])} disabled={busy}>All</button>
            <button class="link" onclick={() => (excludedFlows = project!.flows.map(f => f.id))} disabled={busy}>None</button>
          </span>
        {/if}
      </div>
      <div class="list" class:scroll={project.flows.length > 6}>
        {#each project.flows as flow (flow.id)}
          <label class="check">
            <input type="checkbox" checked={!excludedFlows.includes(flow.id)} onchange={(event) => (excludedFlows = toggle(excludedFlows, flow.id, event.currentTarget.checked))} disabled={busy} />
            <span>
              {flow.name}
              <span class="dim">{flow.file || "the configuration"}</span>
              {#if flow.profile && flow.profile !== profile}<span class="dim">names profile {flow.profile}; {runsWith}</span>{/if}
            </span>
          </label>
        {/each}
      </div>

      <div class="head"><span class="label">Profile</span></div>
      {#if project.profiles.length}
        <Dropdown aria-label="Profile" options={profileOptions} value={profile ?? ""} onchange={(v) => (profile = v)} disabled={busy} />
        <p class="dim hint">The file gets this one profile, as its default.</p>
      {:else}
        <p class="dim">The project has no profiles.</p>
      {/if}

      <div class="head"><span class="label">Tests</span></div>
      {#if offers.length}
        <div class="list" class:scroll={offers.length > 6}>
          {#each offers as offer (offer.name)}
            <label class="check" class:off={!!offer.blocked}>
              <input type="checkbox" checked={!offer.blocked && !excludedTests.includes(offer.name)} onchange={(event) => (excludedTests = toggle(excludedTests, offer.name, event.currentTarget.checked))} disabled={busy || !!offer.blocked} />
              <span>
                {offer.name}
                {#if offer.blocked}<span class="dim">{offer.blocked}</span>{/if}
                {#if offer.without.length}<span class="dim">without {offer.without.join(", ")} (not chosen)</span>{/if}
                {#if offer.profile && offer.profile !== profile}<span class="dim">names profile {offer.profile}; {runsWith}</span>{/if}
              </span>
            </label>
          {/each}
        </div>
      {:else}
        <p class="dim">No test runs the chosen flows: the file gets the flows without a test.</p>
      {/if}

      {#if !chosenFlows.length}
        <p class="warn">Choose at least one flow.</p>
      {:else if preview.error}
        <p class="warn">{preview.error}</p>
      {/if}
      {#if preview.file?.dataFiles.length}{@render dataFiles(preview.file.dataFiles)}{/if}
      {#if phase === "failed"}<pre class="error">{error}</pre>{/if}
      <div class="actions">
        <button onclick={onClose} disabled={busy}>Cancel</button>
        <button class="primary" onclick={exportFile} disabled={busy || !chosenFlows.length || !!preview.error}>{phase === "checking" ? "Checking…" : phase === "writing" ? "Writing…" : "Export…"}</button>
      </div>
    {/if}
  </div>
</div>

<style>
  .backdrop { position: fixed; inset: 0; background: rgb(0 0 0 / 0.35); display: grid; place-items: center; z-index: 10; }
  .sheet { background: var(--panel); border: 1px solid var(--line); border-radius: 10px; padding: 16px 20px; width: min(520px, calc(100vw - 48px)); max-height: calc(100vh - 80px); overflow-y: auto; user-select: text; }
  h3 { margin: 0 0 10px; }
  p { margin: 0 0 10px; }
  code { overflow-wrap: anywhere; }
  .path { font-family: var(--mono, ui-monospace, monospace); font-size: 12px; overflow-wrap: anywhere; }
  .head { display: flex; justify-content: space-between; align-items: baseline; margin: 12px 0 4px; }
  .label { font-size: 12px; font-weight: 600; }
  .bulk { display: flex; gap: 8px; }
  .link { background: none; border: 0; padding: 0; font-size: 12px; color: var(--accent, inherit); cursor: pointer; text-decoration: underline; }
  .list.scroll { max-height: 150px; overflow-y: auto; }
  .check { display: flex; gap: 8px; align-items: flex-start; margin: 4px 0; cursor: pointer; }
  .check input { flex: none; margin-top: 3px; }
  .check > span { display: flex; flex-direction: column; gap: 2px; overflow-wrap: anywhere; }
  .check .dim { font-size: 12px; }
  .check.off { cursor: default; }
  .hint { margin-top: 4px; font-size: 12px; }
  .warn { color: var(--warn, var(--bad)); font-size: 12px; margin-top: 10px; }
  .warn p { margin-bottom: 4px; }
  ul { margin: 0 0 10px; padding-left: 18px; font-size: 12px; }
  .error { white-space: pre-wrap; overflow-wrap: anywhere; margin: 0 0 8px; padding: 10px 12px; border: 1px solid var(--line); border-radius: 8px; background: var(--raised); color: var(--bad); font-size: 12px; }
  .actions { display: flex; justify-content: flex-end; gap: 8px; margin-top: 12px; }
</style>
