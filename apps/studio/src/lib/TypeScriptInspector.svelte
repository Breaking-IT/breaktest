<script lang="ts">
  // UI-mode for a TypeScript file. A step written as data gets the same form as in a plan; a
  // form edit changes only that option in the source. Anything else is edited as code.
  import type { Backend, OutlineNode } from "./backend";
  import Inspector from "./Inspector.svelte";
  import { replaceTypeScriptNode, sourceRevision, spanOf, typescriptOutline, type TypeScriptNode } from "./typescript-plan";
  import { controlFields, editControlField } from "./typescript-plan";
  import { applyForm, inheritedHeaders, csvColumns, formModel, profileCsvFiles, projectFlows, testFlowChoices, type FormModel, type FormProject, type ProjectFlow } from "./typescript-forms";
  import { fieldVariables } from "./input-complete";
  import { getIn, type Json } from "./form-value";
  import { lastSampleFor } from "./rule-preview";
  import { literalAccess, tsLiteralUses, tsUseVariable } from "./literal-use";

  let { onRenameProfile, node, text, onEdit, api, planPath, outline = [], validationSamples = [], validationStale = false, config, folder = "", files = [], readFile, onOpenFile, onFilesChanged }: {
    node: OutlineNode | null; text: string; onEdit: (text: string) => void; api: Backend; planPath: string; outline?: OutlineNode[]; validationSamples?: readonly unknown[]; validationStale?: boolean;
    /** The text of breaktest.config.ts as Studio holds it (unsaved edits too), whichever file is open. */
    config?: string;
    /** The project folder, and its files relative to it. */
    folder?: string; files?: string[]; readFile: (file:string)=>Promise<string>;
    /** Opens a file of the project (relative to `folder`) in the code view. */
    onOpenFile?: (file: string) => void;
    /** Files were added to the project. */
    onFilesChanged?: () => void;
    onRenameProfile?: (from:string, to:string)=>void;
  } = $props();

  // Modules of the project the config does not reach yet: their flows can be added to a test
  // (choosing one imports it). Read once per list of such modules.
  let loose = $state<ProjectFlow[]>([]);
  const reached = $derived(new Set(outline.map((n) => n.file ?? "")));
  const unreached = $derived(node?.kind === "test" ? files.filter((f) => /\.ts$/.test(f) && !/\.d\.ts$/.test(f) && !/(^|\/)node_modules\//.test(f) && f !== "breaktest.config.ts" && !reached.has(f)).slice(0, 200).join("\n") : "");
  $effect(() => {
    const candidates = unreached ? unreached.split("\n") : [];
    let cancelled = false;
    void Promise.all(candidates.map(async (file) => {
      try { return projectFlows(typescriptOutline(await api.readFile(folder ? `${folder}/${file}` : file), file).outline.map((n) => ({ ...n, file }))); } catch { return []; }
    })).then((found) => { if (!cancelled) loose = found.flat(); });
    return () => { cancelled = true; };
  });
  const project = $derived<FormProject>({ config, flows: [...projectFlows(outline), ...loose], headerSets: outline.filter((n) => n.kind === "headerProfile").map((n) => n.label) });
  const flowChoices = $derived(config !== undefined ? testFlowChoices(config, project.flows ?? []) : undefined);

  // The variables a form field completes: the config's, the CSV columns of the profiles' files
  // (their first line, read once per list of files) and what the file sets before the step.
  let columns = $state<string[]>([]);
  const csvFiles = $derived(JSON.stringify(config !== undefined ? profileCsvFiles(config) : []));
  $effect(() => {
    const csv = JSON.parse(csvFiles) as ReturnType<typeof profileCsvFiles>;
    let cancelled = false;
    void Promise.all(csv.map(async ({ file, columns, delimiter }) => {
      if (columns) return columns;
      try { return csvColumns(await api.readFile(folder ? `${folder}/${file}` : file), delimiter); } catch { return []; }
    })).then((found) => { if (!cancelled) columns = [...new Set(found.flat())]; });
    return () => { cancelled = true; };
  });

  /** The outline's positions are of the text it was made from; edits wait for the next outline. */
  const current = $derived(!!node && (node as TypeScriptNode).source?.revision === sourceRevision(text));
  const controls=$derived(current && node ? controlFields(text,node):[]);
  const variables = $derived(node && current ? fieldVariables(config, text, spanOf(node).start, columns) : { names: columns, secrets: [] });
  const key = $derived(node ? `${node.file ?? ""}:${node.path.join("/")}` : "");
  // The form keeps showing an edit until the outline of the new text arrives.
  // Replaced whole on each change, never changed in place: not made deeply reactive.
  let shown = $state.raw<{ key: string; model: FormModel } | null>(null);
  let error = $state(""), code = $state(""), codeOf = "", codeFrom = "", showCode = $state(false);
  $effect(() => {
    if (!node) { shown = null; return; }
    if (!current) { if (shown && shown.key !== key) shown = null; return; }
    const model = formModel(text, node, project);
    shown = model ? { key, model } : null;
    const span = text.slice(spanOf(node).start, spanOf(node).end), id = `${key}:${node.path.join("/")}`;
    // Another step, or this one changed by a form or the editor while its code box holds no
    // edit of its own: the box shows the code as it is now.
    if (id !== codeOf) { codeOf = id; code = codeFrom = span; error = ""; }
    else if (span !== codeFrom && code === codeFrom) code = codeFrom = span;
  });
  // The form's own state (tab, scroll) follows `file` and `path`: one identity per step.
  const formNode = $derived(shown && node ? { kind: shown.model.kind, label: node.label, detail: node.detail, line: node.line, path: shown.model.path, children: [], file: shown.key } as OutlineNode : null);

  // The request's last validation response: by its `id`, else by where the call is in the file
  // (the engine reports UTF-8 offsets).
  const bytes = (at: number) => new TextEncoder().encode(text.slice(0, at)).length;
  const validationSample = $derived.by(() => {
    if (!node || node.kind !== "request" || !current || !validationSamples.length) return null;
    const id = (node as TypeScriptNode).rec;
    const { start, end } = spanOf(node);
    return lastSampleFor(validationSamples, id ? { id } : { span: { start: bytes(start), end: bytes(end) } });
  });
  // Later requests that send an extracted value, and the edit that sends the variable instead.
  const literals = literalAccess(() => text, (next) => onEdit(next), (current, literal) => (node ? tsLiteralUses(current, node, literal) : []), (current_, literal, name) => {
    if (!node || !current) throw new Error("Wait a moment: the outline is updating.");
    return tsUseVariable(current_, text, node, literal, name);
  });

  let inherited = $state.raw<Record<string,[string,string][]>>({});
  $effect(() => {
    let cancelled = false;
    const model = shown?.model;
    const file = node?.file ?? "";
    const groups = model?.kind === "request" ? getIn(model.data,[...model.path,"useHeaders"]) : null;
    inherited = {};
    if (Array.isArray(groups) && groups.length) {
      inheritedHeaders(text,file,groups.map(String),files,readFile).then(values=>{
        if (!cancelled) inherited=values;
      }).catch(e=>{ if (!cancelled) error=String(e); });
    }
    return () => { cancelled=true; };
  });

  function formEdit(edited: Json) {
    try {
      if (!node || !shown) return;
      if (!current) throw new Error("Wait a moment: the outline is updating.");
      const next = applyForm(text, text, node, edited, project);
      shown = { key, model: { ...shown.model, data: edited } };
      error = "";
      if (next !== text) onEdit(next);
    } catch (e) { error = String(e).replace(/^Error: /, ""); }
  }
  function applyCode() {
    try {
      if (!node) return;
      if (!current) throw new Error("Wait a moment: the outline is updating.");
      onEdit(replaceTypeScriptNode(text, text, node, code)); error = "";
    } catch (e) { error = String(e).replace(/^Error: /, ""); }
  }
  const changed = $derived(!!node && current && code !== text.slice(spanOf(node).start, spanOf(node).end));
</script>

<div class="typescript-inspector">
  {#if !node}
    <p class="dim pad">Select an item in the outline to edit it.</p>
  {:else if node.disabled}
    <p class="dim pad">This step is disabled. Enable it in the explorer to edit it.</p>
  {:else if controls.length}
    <div class="pad"><header>{node.label}</header>
      {#each controls as field}
        <label>{field.name}<input value={field.value} onchange={(e)=>{try{onEdit(editControlField(text,node!,field.name,e.currentTarget.value));error="";}catch(ex){error=String(ex);}}}/></label>
      {/each}
      {#if error}<p role="alert">{error}</p>{/if}
    </div>
  {:else if formNode && shown}
    <div class="form"><Inspector {onRenameProfile} {inherited} node={formNode} data={shown.model.data} requestDefaults={shown.model.requestDefaults} textJson={shown.model.textJson} onEdit={formEdit} onError={(message) => (error = message)} {api} {planPath} {outline} plan={shown.model.plan ?? null} {validationSample} {validationStale} {literals} {flowChoices} {variables} {folder} {files} {onOpenFile} {onFilesChanged} /></div>
    {#if error}<p class="warning pad" role="alert">{error}</p>{/if}
    {#if shown.model.notes.length}<ul class="notes dim">{#each shown.model.notes as note}<li>{note}</li>{/each}</ul>{/if}
    <details class="code" bind:open={showCode}>
      <summary>Code of this step</summary>
      <textarea aria-label="Code of this step" bind:value={code} spellcheck="false" rows={Math.min(24, Math.max(4, code.split("\n").length + 1))}></textarea>
      <button onclick={applyCode} disabled={!changed}>Apply code</button>
    </details>
  {:else}
    <div class="pad">
      <header><span class="kind">{node.kind}</span><span class="title">{node.label}</span><span class="dim">line {node.line}</span></header>
      <p class="dim">{node.kind === "code" ? "This is code: Studio shows it and leaves what it does to you." : "This step is written with computed values, so it is edited as code."} Only this part of the file changes; comments and layout around it stay.</p>
      <textarea aria-label="Code" bind:value={code} spellcheck="false" rows={Math.min(30, Math.max(6, code.split("\n").length + 1))}></textarea>
      <button onclick={applyCode} disabled={!changed}>Apply code</button>
      {#if error}<p class="warning" role="alert">{error}</p>{/if}
    </div>
  {/if}
</div>

<style>
  .typescript-inspector { height: 100%; overflow: auto; display: flex; flex-direction: column; }
  .form { flex: none; }
  .form :global(.inspector) { height: auto; overflow: visible; }
  .pad { padding: 12px 16px; }
  header { display: flex; align-items: baseline; gap: 8px; margin-bottom: 12px; }
  .kind { text-transform: uppercase; font-size: 11px; color: var(--dim); }
  .title { font-weight: 600; overflow-wrap: anywhere; }
  .dim { color: var(--dim); }
  p { line-height: 1.5; margin: 0 0 10px; }
  .notes { margin: 0; padding: 0 16px 8px 32px; font-size: 12px; line-height: 1.6; }
  .code { margin: 4px 16px 24px; }
  .code summary { cursor: pointer; color: var(--dim); font-size: 12px; margin-bottom: 8px; }
  textarea { display: block; box-sizing: border-box; width: 100%; background: var(--panel); color: var(--text); border: 1px solid var(--line); border-radius: 5px; padding: 9px; font-family: var(--mono); font-size: 12px; line-height: 1.5; resize: vertical; white-space: pre; overflow: auto; margin-bottom: 8px; }
  .warning { color: var(--warn); }
  button { padding: 6px 12px; }
</style>
