<script lang="ts">
  import LocalFind from "./LocalFind.svelte";
  import Dropdown from "./Dropdown.svelte";
  // UI-mode for a TypeScript file. A step written as data gets the same form as in a plan; a
  // form edit changes only that option in the source. Anything else is edited as code.
  import { readHead, type Backend, type OutlineNode } from "./backend";
  import { isMatchKind, isStreamKind, matchLabels, streamLabels } from "./stream-steps";
  import RecordedStreamTrail from "./RecordedStreamTrail.svelte";
  import type { Recorded } from "./recorded";
  import HeaderTable from "./HeaderTable.svelte";
  import TagEditor from "./TagEditor.svelte";
  import type { UsedTag } from "./tags";
  import { untrack } from "svelte";
  import UdpFieldEditor from "./UdpField.svelte";
  import { udpFields, editUdpField, socketHeaders, editSocketHeaders, type UdpField, type Mode } from "./udp-form";
  import Inspector from "./Inspector.svelte";
  import { replaceTypeScriptNode, sourceRevision, spanOf, typescriptOutline, type TypeScriptNode } from "./typescript-plan";
  import { controlFields, editControlField, wrapperCode } from "./typescript-plan";
  import { applyForm, inheritedHeaders, csvColumns, formModel, profileCsvFiles, projectFlows, testFlowChoices, usedTags, type FormModel, type FormProject, type ProjectFlow } from "./typescript-forms";
  import { fieldVariables, inputCompletions } from "./input-complete";
  import { deleteIn, getIn, setIn, type Json } from "./form-value";
  import { lastSampleFor } from "./rule-preview";
  import { literalAccess, tsLiteralUses, tsUseVariable } from "./literal-use";

  let { browserUse, onReviewExtractor, onRenameTest, onRenameProfile, node, text, onEdit, api, planPath, outline = [], validationSamples = [], validationStale = false, config, folder = "", files = [], readFile, onOpenFile, onFilesChanged }: {
    onReviewExtractor: (node: OutlineNode, name: string, matcher: string, index?: number) => void;
    node: OutlineNode | null; text: string; onEdit: (text: string) => void; api: Backend; planPath: string; outline?: OutlineNode[]; validationSamples?: readonly unknown[]; validationStale?: boolean;
    /** The text of breaktest.config.ts as Studio holds it (unsaved edits too), whichever file is open. */
    config?: string;
    /** The project folder, and its files relative to it. */
    folder?: string; files?: string[]; readFile: (file:string)=>Promise<string>;
    /** Opens a file of the project (relative to `folder`) in the code view. */
    onOpenFile?: (file: string) => void;
    /** Files were added to the project. */
    onFilesChanged?: () => void;
    onRenameTest?: (from:string, to:string)=>void;
    onRenameProfile?: (from:string, to:string)=>void;
    /** The flows and tests that drive a browser, as the engine's check found them. */
    browserUse?: import("./browser-support").BrowserUse;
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
      try { return csvColumns((await readHead(api, folder ? `${folder}/${file}` : file, 64 * 1024)).text, delimiter); } catch { return []; }
    })).then((found) => { if (!cancelled) columns = [...new Set(found.flat())]; });
    return () => { cancelled = true; };
  });

  // The metric tags the project uses, to suggest where one is added. The other files are read
  // when another file is opened; the open one is followed as it is edited.
  const tagged = $derived(!!node && ["flow", "transaction", "request"].includes(node.kind));
  const otherModules = $derived(tagged ? files.filter((f) => /\.ts$/.test(f) && !/\.d\.ts$/.test(f) && !/(^|\/)(node_modules|recorded)\//.test(f) && f !== node?.file).join("\n") : "");
  let tagsElsewhere = $state.raw<UsedTag[]>([]);
  $effect(() => {
    const modules = otherModules ? otherModules.split("\n") : [];
    let cancelled = false;
    void Promise.all(modules.map((file) => untrack(() => readFile(file)).then(usedTags).catch(() => [])))
      .then((found) => { if (!cancelled) tagsElsewhere = found.flat(); });
    return () => { cancelled = true; };
  });
  const projectTags = $derived(tagged ? [...usedTags(text), ...(node?.file && config ? usedTags(config) : []), ...tagsElsewhere] : []);

  /** The outline's positions are of the text it was made from; edits wait for the next outline. */
  const current = $derived(!!node && (node as TypeScriptNode).source?.revision === sourceRevision(text));
  const isSocket = $derived(!!node && (isStreamKind(node.kind) || isMatchKind(node.kind) || node.kind === "udpSend" || node.kind === "udpReceive"));
  const connectForm = $derived(node?.kind === "wsConnect" || node?.kind === "sseConnect");
  const recordingId = $derived(connectForm ? (node as TypeScriptNode).rec : undefined);
  let trail = $state<Recorded | null>(null);
  let trailFailed = $state(false);
  $effect(() => {
    const id = recordingId;
    let active = true;
    trail = null;
    trailFailed = false;
    if (id) api.recordedRead(planPath, id).then(
      recording => { if (active) trail = recording; },
      () => { if (active) trailFailed = true; },
    );
    return () => { active = false; };
  });
  type SocketTab = "settings" | "headers" | "recorded";
  const socketTabsId = $props.id();
  const recordedTab = $derived(node?.kind === "sseConnect" ? "Recorded events" : "Recorded messages");
  const socketTabs = $derived([
    ["settings", node?.kind === "wsConnect" ? "WebSocket settings" : "SSE settings"],
    ["headers", "Headers"],
    ["recorded", recordedTab],
  ] as const);
  let socketTab = $state<SocketTab>("settings");
  const socketKey = $derived(connectForm && node ? `${node.file ?? ""}:${node.path.join("/")}` : "");
  $effect(() => { socketKey; socketTab = "settings"; });
  const fields = $derived(isSocket && current && node ? udpFields(text, node) : []);
  const streamHeaders = $derived(connectForm && current && node ? socketHeaders(text, node) : null);
  function socketTabKeys(event: KeyboardEvent) {
    const at = socketTabs.findIndex(([tab]) => tab === socketTab);
    const last = socketTabs.length - 1;
    const next = { ArrowLeft: (at + last) % socketTabs.length, ArrowRight: (at + 1) % socketTabs.length, Home: 0, End: last }[event.key];
    if (next === undefined) return;
    event.preventDefault();
    socketTab = socketTabs[next][0];
    document.getElementById(`${socketTabsId}-tab-${socketTab}`)?.focus();
  }
  function changeSocketHeaders(data: Json) {
    if (!node || !current || !data || typeof data !== "object" || Array.isArray(data)) return;
    try {
      const next = editSocketHeaders(text, node, data as Record<string, string>);
      if (next !== text) onEdit(next);
      error = "";
    } catch (e) { error = e instanceof Error ? e.message : String(e); }
  }
  const udpGroups = $derived.by(() => {
    const groups = new Map<string, UdpField[]>();
    for (const field of fields) {
      if (connectForm && field.key === "headers") continue;
      if (!groups.has(field.section)) groups.set(field.section, []);
      groups.get(field.section)!.push(field);
    }
    return [...groups];
  });
  function changeUdp(field: UdpField, mode: Mode, input?: string) {
    if (!current || !node) return;
    try {
      const next = editUdpField(text, node, field, mode, input);
      if (next !== text) onEdit(next);
      error = "";
    } catch (e) { error = e instanceof Error ? e.message : String(e); }
  }
  const controls=$derived(current && node ? controlFields(text,node):[]);
  /** The code a native call is written in (`const request = (await vu.udpReceive(…)).text();`): the forms leave it as it is. */
  const wrapped = $derived.by(() => { try { return node && current && !node.disabled ? wrapperCode(text, node) : null; } catch { return null; } });
  const controllerTitles: Record<string,string> = {allowBrowserError:"Allow browser errors", removeBrowserAllowance:"Remove browser allowance", background:"Background task", retry:"Retry", repeat:"Loop", custom:"Custom sampler", if:"If condition", transaction:"Transaction"};
  const labels: Record<string,string> = {url:"URL or pattern", method:"HTTP method (optional)", status:"HTTP status (optional)", networkError:"Network error (optional)", key:"Task key", ifRunning:"When already running", onIterationEnd:"At iteration end", onTestEnd:"At test end", onError:"On failure", times:"Additional attempts", wait:"Delay between attempts", backoff:"Backoff multiplier", report:"Attempts to record"};
  const choiceLabels: Record<string,string> = {skip:"Skip", restart:"Restart", wait:"Wait", stop:"Stop", cancel:"Cancel", keep:"Keep running", continue:"Continue", endIteration:"End iteration", endIterationNow:"End iteration immediately", all:"All attempts", last:"Final attempt"};
  const defaults: Record<string,string> = {url:"https://example.com/ or api.example.com/v1/**", wait:"0 ms", backoff:"1", ifRunning:"skip", onIterationEnd:"stop", onTestEnd:"stop", onError:"continue", report:"all"};
  const sections = $derived.by(() => {
    if (!node) return [];
    const layout: Record<string,[string,string[]][]> = {
      background:[["Task",["key"]],["Execution",["ifRunning","onError"]],["Lifecycle",["onIterationEnd","onTestEnd"]]],
      retry:[["Retry policy",["times","wait","backoff"]],["Results",["report"]]],
      custom:[["Sample",["Name","Response time (ms)","Successful","Timestamp (Unix ms)"]],["Response",["Status code","Error message","Latency (ms)","Connect time (ms)"]],["Transfer",["Sent bytes","Received bytes"]]],
    };
    const groups = layout[node.kind] ?? [["",controls.map(f=>f.name)]];
    return groups.map(([title,names]) => ({title,fields:controls.filter(f=>names.includes(f.name))})).filter(g=>g.fields.length);
  });
  function changeControl(name:string, value:string) {
    if (!node || !current) return;
    try {
      const next = editControlField(text,node,name,value);
      if (next !== text) onEdit(next);
      error = "";
    } catch (e) { error = e instanceof Error ? e.message : String(e); }
  }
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
    return lastSampleFor(validationSamples, id ? { id } : { span: { file: node.file || planPath.split(/[\\/]/).at(-1), start: bytes(start), end: bytes(end) } });
  });
  // Later requests that send an extracted value, and the edit that sends the variable instead.
  const literals = literalAccess(() => text, (next) => onEdit(next), (current, literal) => (node ? tsLiteralUses(current, node, literal) : []), (current_, literal, name, index) => {
    if (!node || !current) throw new Error("Wait a moment: the outline is updating.");
    return tsUseVariable(current_, text, node, literal, name, index);
  });

  literals.review = (name, matcher, index) => { if (node) onReviewExtractor(node, name, matcher, index); };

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
  // A setting written as code opens the code of the item, in view.
  let codeBox = $state<HTMLDetailsElement>();
  function revealCode() { showCode = true; requestAnimationFrame(() => codeBox?.scrollIntoView({ block: "nearest", behavior: "smooth" })); }
</script>

{#snippet wrapperNote()}
  {#if wrapped}<p class="wrapped dim" title="The form changes only the call's options; the code around the call stays as written.">In code: <code>{wrapped}</code></p>{/if}
{/snippet}

{#snippet socketFields(items: UdpField[])}
  <div class="field-grid" class:rows={connectForm}>
    {#each items as field (field.key)}
      <UdpFieldEditor {field} horizontal={connectForm} change={(mode, value) => changeUdp(field, mode, value)} />
    {/each}
  </div>
{/snippet}

{#snippet socketSettings()}
  {#each udpGroups as [section, items] (section)}
    <fieldset>
      <legend>{section}</legend>
      {@render socketFields(items)}
    </fieldset>
  {/each}
{/snippet}

<div class="typescript-inspector">
  {#if !node}
    <p class="dim pad">Select an item in the outline to edit it.</p>
  {:else if node.disabled}
    <p class="dim pad">This step is disabled. Enable it in the explorer to edit it.</p>
  {:else if isSocket}
    <div class="controller pad" class:connection={connectForm} use:inputCompletions={variables}>
      <header><h3>{isStreamKind(node.kind) ? streamLabels[node.kind] : isMatchKind(node.kind) ? matchLabels[node.kind] : node.kind === "udpSend" ? "UDP Send" : "UDP Receive"}</h3></header>
      {@render wrapperNote()}
      {#key key}
        {#if connectForm}
          <div class="socket-tabs" role="tablist" aria-label="Connection settings">
            {#each socketTabs as [tab, label] (tab)}
              <button role="tab" id={`${socketTabsId}-tab-${tab}`} aria-controls={`${socketTabsId}-panel-${tab}`}
                class:active={socketTab === tab} aria-selected={socketTab === tab} tabindex={socketTab === tab ? 0 : -1}
                onclick={() => socketTab = tab} onkeydown={socketTabKeys}>{label}</button>
            {/each}
          </div>
          <div role="tabpanel" id={`${socketTabsId}-panel-settings`} aria-labelledby={`${socketTabsId}-tab-settings`} hidden={socketTab !== "settings"}>
            {@render socketSettings()}
          </div>
          <div role="tabpanel" id={`${socketTabsId}-panel-headers`} aria-labelledby={`${socketTabsId}-tab-headers`} hidden={socketTab !== "headers"}>
            {#if streamHeaders !== null}
              <HeaderTable data={streamHeaders} path={[]} title={node.kind === "wsConnect" ? "Handshake headers" : "Request headers"} onEdit={changeSocketHeaders} />
            {:else}
              {@const field = fields.find(f => f.key === "headers")}
              {#if field}<p class="dim">These headers are computed in TypeScript.</p>{@render socketFields([field])}{/if}
            {/if}
          </div>
          <div role="tabpanel" id={`${socketTabsId}-panel-recorded`} aria-labelledby={`${socketTabsId}-tab-recorded`} hidden={socketTab !== "recorded"}>
            {#if socketTab === "recorded"}
              {#if trail}
                <LocalFind label="recorded messages"><RecordedStreamTrail recorded={trail} standalone={node.kind === "sseConnect" ? "sse" : "websocket"} /></LocalFind>
              {:else if !recordingId}
                <p class="dim">This connection has no linked recording.</p>
              {:else if trailFailed}
                <p class="warning" role="alert">Could not open recording {recordingId}.</p>
              {:else}
                <p class="dim" role="status">Loading recording…</p>
              {/if}
            {/if}
          </div>
        {:else}
          {@render socketSettings()}
        {/if}
      {/key}
      {#if error}<p class="warning" role="alert">{error}</p>{/if}
    </div>
  {:else if controls.length}
    <div class="controller pad">
      <header><h3>{controllerTitles[node.kind] ?? node.label}</h3></header>
      {@render wrapperNote()}
      {#each sections as section}
        <fieldset>
          {#if section.title}<legend>{section.title}</legend>{/if}
          <div class="field-grid">
            {#each section.fields as field}
              <label class:wide={field.type === "code"}>
                <span>{labels[field.name] ?? field.name}</span>
                {#if field.choices}
                  <Dropdown aria-label={labels[field.name] ?? field.name} value={field.value} onchange={v=>changeControl(field.name,v)} placeholder={`Default (${choiceLabels[defaults[field.name]] ?? defaults[field.name] ?? "unset"})`} options={field.choices.map(choice=>({value:choice,label:field.type === "boolean" ? (choice === "" ? "Successful (default)" : choice === "true" ? "Successful" : "Failed") : choiceLabels[choice] ?? choice}))} />
                {:else}
                  <input type={field.type === "number" ? "number" : "text"} step="any" value={field.value} placeholder={defaults[field.name] ?? ""} onchange={e=>changeControl(field.name,e.currentTarget.value)} />
                {/if}
              </label>
            {/each}
          </div>
        </fieldset>
      {/each}
      {#if node.kind === "transaction" && shown?.key === key && shown.model.kind === "transaction"}
        {@const model = shown.model}
        <fieldset>
          <legend>Tags</legend>
          {#key key}<TagEditor tags={getIn(model.data, ["transaction", "tags"])} code={model.computed?.tags} inherited={model.inheritedTags} used={projectTags}
            onChange={(tags) => formEdit(tags ? setIn(model.data, ["transaction", "tags"], tags) : deleteIn(model.data, ["transaction", "tags"]))} />{/key}
        </fieldset>
      {/if}
      {#if error}<p class="warning" role="alert">{error}</p>{/if}
    </div>
  {:else if formNode && shown}
    {#if wrapped}<div class="pad wrapped-pad">{@render wrapperNote()}</div>{/if}
    <div class="form"><Inspector {browserUse} computed={shown.model.computed} onShowCode={revealCode} {onRenameTest} {onRenameProfile} {inherited} inheritedTags={shown.model.inheritedTags} usedTags={projectTags} node={formNode} data={shown.model.data} requestDefaults={shown.model.requestDefaults} textJson={shown.model.textJson} onEdit={formEdit} onError={(message) => (error = message)} {api} {planPath} {outline} plan={shown.model.plan ?? null} {validationSample} {validationStale} {literals} {flowChoices} {variables} {folder} {files} {onOpenFile} {onFilesChanged} /></div>
    {#if error}<p class="warning pad" role="alert">{error}</p>{/if}
    {#if shown.model.notes.length}<ul class="notes dim">{#each shown.model.notes as note}<li>{note}</li>{/each}</ul>{/if}
    <details class="code" bind:open={showCode} bind:this={codeBox}>
      <summary>Code of this step</summary>
      <LocalFind editable label="code block"><textarea aria-label="Code of this step" bind:value={code} spellcheck="false" rows={Math.min(24, Math.max(4, code.split("\n").length + 1))}></textarea></LocalFind>
      <button onclick={applyCode} disabled={!changed}>Apply code</button>
    </details>
  {:else}
    <div class="pad">
      <header><span class="kind">{node.kind}</span><span class="title">{node.label}</span><span class="dim">line {node.line}</span></header>
      <p class="dim">{node.kind === "code" ? "This is code: Studio shows it and leaves what it does to you." : node.kind === "auth" ? "The user's credentials for requests whose URL starts with `url` (JMeter's HTTP Authorization Manager): edited as code." : "This step is written with computed values, so it is edited as code."} Only this part of the file changes; comments and layout around it stay.</p>
      <LocalFind editable label="code block"><textarea aria-label="Code" bind:value={code} spellcheck="false" rows={Math.min(30, Math.max(6, code.split("\n").length + 1))}></textarea></LocalFind>
      <button onclick={applyCode} disabled={!changed}>Apply code</button>
      {#if error}<p class="warning" role="alert">{error}</p>{/if}
    </div>
  {/if}
</div>

<style>
  .socket-tabs { display:flex; gap:3px; border-bottom:1px solid var(--line); margin:18px -4px 12px; overflow-x:auto; }
  .socket-tabs button { border:0; border-radius:5px 5px 0 0; padding:9px 12px; background:transparent; color:var(--dim); border-bottom:2px solid transparent; }
  .socket-tabs button.active { color:var(--accent); background:var(--raised); border-bottom-color:var(--accent); }
  .typescript-inspector { height: 100%; overflow: auto; display: flex; flex-direction: column; }
  .form { flex: none; }
  .form :global(.inspector) { height: auto; overflow: visible; }
  .pad { padding: 12px 16px; }
  header { display: flex; align-items: baseline; gap: 8px; margin-bottom: 12px; }
  .controller { max-width: 780px; container-type: inline-size; }
  .controller.connection { max-width: none; }
  .controller h3 { margin: 2px 0 4px; font-size: 16px; }
  .controller fieldset { margin: 0 0 18px; padding: 0; border: 0; min-width: 0; }
  .controller legend { width: 100%; padding: 0 0 6px; margin: 0 0 10px; border-bottom: 1px solid var(--line); font-size: 12px; color: var(--dim); }
  .field-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px 16px; }
  .field-grid.rows { grid-template-columns: minmax(0, 1fr); }
  .field-grid label { display: grid; align-content: start; gap: 5px; min-width: 0; }
  .field-grid label span { font-size: 12px; }
  .field-grid input, .field-grid :global(.dropdown) { width: 100%; min-width: 0; box-sizing: border-box; margin: 0; }
  .field-grid .wide { grid-column: 1 / -1; }
  @container (max-width: 400px) { .field-grid { grid-template-columns: minmax(0, 1fr); } }
  .wrapped { font-size: 12px; margin: -4px 0 14px; overflow-wrap: anywhere; }
  .wrapped code { font-family: var(--mono); color: var(--text); }
  .wrapped-pad { padding-bottom: 0; }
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
