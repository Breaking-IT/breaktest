<script lang="ts">
  // UI-mode: edit the selected step with a form. The form edits the step's form model (the step
  // as plain data, typescript-forms.ts) with the helpers of form-value.ts; TypeScriptInspector
  // writes each change back into the TypeScript source.
  import { addIn, deleteIn, getIn, isEmpty, isObject, renameIn, setIn, type Json } from "./form-value";
  import { inputCompletions, type FieldVariables } from "./input-complete";
  import TestEditor from "./TestEditor.svelte";
  import FlowEditor from "./FlowEditor.svelte";
  import ProfileEditor from "./ProfileEditor.svelte";
  import SchemaForm from "./SchemaForm.svelte";
  import Dropdown from "./Dropdown.svelte";
  import type { Backend } from "./backend";
  import DelayEditor from "./DelayEditor.svelte";
  import HeaderTable from "./HeaderTable.svelte";
  import TagEditor from "./TagEditor.svelte";
  import type { InheritedTag, Tags, UsedTag } from "./tags";
  import { requestHeaders } from "./header-edit";
  import HeaderGroups from "./HeaderGroups.svelte";
  import type { OutlineNode } from "./backend";
  import RecordedMessage from "./RecordedMessage.svelte";
  import type { Recorded } from "./recorded";
  import { applyAddition, type ResponseActions } from "./response-actions";
  import { onRequestTab } from "./inspector-tab";
  import { untrack } from "svelte";
  import ResponseRules from "./ResponseRules.svelte";
  import { lastSampleFor, responseFromRecorded, responseFromSample, type PreviewResponse } from "./rule-preview";
  import type { LiteralAccess } from "./literal-use";
  import type { PickedPart } from "./rule-builder";

  let { browserUse, computed, onShowCode, onRenameTest, onRenameProfile, node, data, inherited = {}, inheritedTags = [], usedTags = [], textJson, requestDefaults, onEdit, onError = () => {}, api, planPath, outline = [], plan = data, folder = "", files = [], onOpenFile, onFilesChanged, validationSamples = [], validationSample, validationStale = false, literals, flowChoices, variables = { names: [], secrets: [] } }: {
    /** The results of the last validation run: a request's last response is tested against too. */
    validationSamples?: readonly unknown[];
    /** The request's last validation response, when the caller found it. */
    validationSample?: Parameters<typeof responseFromSample>[0] | null;
    /** The plan changed since the validation run. */
    validationStale?: boolean;
    /** Later requests that send an extracted value, and the edit that sends the variable instead. */
    literals: LiteralAccess;
    api: Backend; planPath: string; node: OutlineNode | null;
    textJson?: string;
    inherited?: Record<string,[string,string][]>;
    /** The tags set around the item: the project's, its flow's and its transactions'. */
    inheritedTags?: InheritedTag[];
    /** The tags written in the project, to suggest. */
    usedTags?: readonly UsedTag[];
    requestDefaults?: Record<string,Json>;
    /** The form model, and where an edited copy of it goes. */
    data: Json; onEdit: (data: Json) => void;
    /** An edit the form model refused (a name that is taken), for the user. */
    onError?: (message: string) => void;
    /** The explorer's nodes: flows, header sets and profiles of the whole project. */
    outline?: OutlineNode[];
    /** A plan with the profiles of the project (`{ profiles: { … } }`), for the forms that choose one. */
    plan?: Json;
    /** The folder the plan's file paths are relative to, and the files in it. */
    folder?: string; files?: string[];
    onOpenFile?: (file: string) => void;
    onFilesChanged?: () => void;
    onRenameTest?: (from:string, to:string)=>void;
    onRenameProfile?: (from:string, to:string)=>void;
    /** The flows a test can choose, by the name its entries write (testFlowChoices); else the outline's. */
    flowChoices?: { id: string; name: string }[];
    /** What `${…}` completes in the form's fields. */
    variables?: FieldVariables;
    /** The flows and tests that drive a browser, as the engine's check found them. */
    browserUse?: import("./browser-support").BrowserUse;
    /** Settings of the item the form could not read, by key, with their source. */
    computed?: Record<string, string>;
    /** Shows the code of the item. */
    onShowCode?: () => void;
  } = $props();
  // A newly picked item starts at the top of its screen.
  let pane = $state<HTMLDivElement>();
  let shownKey = "";
  $effect(() => { const key = node ? `${node.file ?? ""}:${node.path.join("/")}` : ""; if (key !== shownKey) { shownKey = key; if (pane) pane.scrollTop = 0; } });
  const flows = $derived(flowChoices ?? outline.filter((n) => n.kind === "flow").map((n) => ({ id: n.detail, name: n.label })));
  const headerSets = $derived(outline.filter((n) => n.kind === "headerProfile").map((n) => n.label));
  const profiles = $derived.by(() => {
    const map = getIn(plan, ["profiles"]);
    return isObject(map) ? Object.entries(map).map(([id, value]) => { const data: any = value ?? {}; return { id, isDefault: data?.default === true, data }; }) : [];
  });

  type Key = string | number;
  const METHODS = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

  const segments = (path: string[]): Key[] => path.map((s) => (/^\d+$/.test(s) ? Number(s) : s));

  const base = $derived(node ? segments(node.path) : []);
  let jsonError = $state("");
  const RECORDED_TABS = ["Recorded request", "Recorded response"];
  // The recording of the request (its `id`, or the old `rec`), read from the store beside the plan.
  const rec = $derived(node?.kind === "request" ? show(get("id")) || show(get("rec")) : "");
  let recorded = $state<{ id: string; read: Recorded | null; error: string } | null>(null);
  $effect(() => {
    const id = rec, plan = planPath, key = `${plan}\n${id}`;
    if (!id) { recorded = null; return; }
    // Read once per recording: an edit of the request does not read it again.
    if (untrack(() => recorded?.id) === key) return;
    recorded = { id: key, read: null, error: "" };
    api.recordedRead(plan, id).then((read) => { if (untrack(() => recorded?.id) === key) recorded = { id: key, read, error: "" }; }, (problem) => { if (untrack(() => recorded?.id) === key) recorded = { id: key, read: null, error: String(problem) }; });
  });
  const requestTabs = $derived(["Parameters", "Body", "Headers", "Assertions", "Extractors", "Tags", "Advanced", ...(rec ? RECORDED_TABS : [])]);
  const tabDisabled = (tab: string) => RECORDED_TABS.includes(tab) && !recorded?.read;
  const tabId = (tab: string) => tab.replace(/\s+/g, "-");
  let requestTab = $state("Parameters");
  // A tab that went away (no recording on this request) falls back to the first.
  $effect(() => { if (!requestTabs.includes(requestTab) || (tabDisabled(requestTab) && recorded?.error)) requestTab = "Parameters"; });
  // The results ask for a tab after adding an assertion or an extractor.
  $effect(() => onRequestTab((tab) => { requestTab = tab; }));
  /** A pick handed from the right-click menu to a builder. */
  let pendingPick = $state<{ tab: "Assertions" | "Extractors"; pick: PickedPart; n: number } | null>(null);
  /** The raw schema form instead of the builder, per tab. */
  let asForm = $state({ Assertions: false, Extractors: false });
  /** Right-click on the recorded response: added to this request as the form tabs would. */
  const responseActions: ResponseActions = {
    pick: (pick, tab) => { asForm[tab] = false; requestTab = tab; pendingPick = { tab, pick, n: (pendingPick?.n ?? 0) + 1 }; },
    add: async (addition) => {
      try {
        const done = applyAddition(data, base, addition);
        if (done.data !== data) onEdit(done.data);
        if (addition.kind === "extract" && done.name) literals?.review?.(done.name, addition.matcher ?? "");
        return { ok: true, message: done.message };
      } catch (error) { return { ok: false, message: error instanceof Error ? error.message : String(error) }; }
    },
    show: (tab) => { requestTab = tab; },
  };
  // ---- The builders of the Assertions and Extractors tabs ------------------------------------
  const sample = $derived(node?.kind === "request" ? (validationSample !== undefined ? validationSample : lastSampleFor(validationSamples, rec ? { id: rec } : { path: node.path })) : null);
  const previewResponses = $derived.by((): PreviewResponse[] => {
    const out: PreviewResponse[] = [];
    if (recorded?.read) out.push(responseFromRecorded(recorded.read));
    if (sample) out.push(responseFromSample(sample, validationStale ? "Last validation (before edits)" : "Last validation"));
    return out;
  });
  const checks = $derived.by(() => { const list = get("assert"); return Array.isArray(list) ? list : []; });
  function setCheck(index: number, value: unknown) { edit((next) => setIn(next, [...base, "assert", index], value)); }
  function setExtractor(from: string | null, name: string, value: unknown) {
    edit((next) => {
      const at = [...base, "extract"], map = getIn(next, at);
      // A renamed extractor keeps its place.
      if (from !== null && isObject(map) && Object.prototype.hasOwnProperty.call(map, from)) return setIn(renameIn(next, at, from, name), [...at, name], value);
      if (isObject(map)) return setIn(next, [...at, name], value);
      return setIn(next, at, { [name]: value });
    });
  }

  // ---- The name, edited in the title -------------------------------------------------------
  let titleEditing = $state(false), titleDraft = $state("");
  let titleInput = $state<HTMLInputElement>();
  const nameEditable = $derived(!!node && (["request", "transaction", "sample"].includes(node.kind) || (node.kind === "profile" && !!onRenameProfile)));
  const currentName = $derived(node?.kind === "profile" ? node.label : nameEditable ? show(get("name")) : "");
  function startTitle() { titleDraft = currentName; titleEditing = true; queueMicrotask(() => { titleInput?.focus(); titleInput?.select(); }); }
  function saveTitle() {
    if (!titleEditing) return;
    titleEditing = false;
    const next = titleDraft.trim();
    if (next === currentName) return;
    if (node?.kind === "profile") { onRenameProfile?.(currentName, next); return; }
    // A transaction needs its name; a request without one is named after its path.
    if (!next && node?.kind === "transaction") return;
    set(node?.kind === "request" && next === defaultName ? "" : next, "name");
  }
  function titleKeys(event: KeyboardEvent) {
    if (event.key === "Enter") { event.preventDefault(); saveTitle(); }
    else if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); titleEditing = false; }
  }
  $effect(() => { void shownKeyOf(node); titleEditing = false; });
  function shownKeyOf(n: OutlineNode | null) { return n ? `${n.file ?? ""}:${n.path.join("/")}` : ""; }

  function tabKeys(event: KeyboardEvent) {
    if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    const tabs = requestTabs.filter((tab) => !tabDisabled(tab));
    const index = tabs.indexOf(requestTab);
    requestTab = tabs[event.key === "Home" ? 0 : event.key === "End" ? tabs.length - 1 : (index + (event.key === "ArrowRight" ? 1 : -1) + tabs.length) % tabs.length];
    const parent = (event.currentTarget as HTMLElement).parentElement;
    queueMicrotask(() => parent?.querySelector<HTMLButtonElement>(`[aria-selected="true"]`)?.focus());
  }
  const headers = $derived(requestHeaders(get("useHeaders"), inherited, get("headers")));
  function tabCount(tab: string): number {
    if (tab === "Parameters") return entries("query").length;
    if (tab === "Body") return storedKind !== "none" || computed?.body ? 1 : 0;
    if (tab === "Headers") return headers.count;
    if (tab === "Assertions") return count("assert");
    if (tab === "Extractors") return entries("extract").length;
    if (tab === "Tags") return computed?.tags || typeof get("tags") === "string" ? 1 : entries("tags").length;
    return 0;
  }

  /// Numbers and true/false are written as such; everything else stays text.
  function typed(raw: string): unknown {
    const trimmed = raw.trim();
    if (/^-?\d+(\.\d+)?$/.test(trimmed)) return Number(trimmed);
    if (trimmed === "true") return true;
    if (trimmed === "false") return false;
    return raw;
  }

  function show(value: unknown): string {
    return value === undefined || value === null ? "" : String(value);
  }

  function get(...more: Key[]): unknown {
    return getIn(data, [...base, ...more]);
  }

  /// The entries of a mapping at a path, in the order of the form model.
  function entries(...more: Key[]): [string, unknown][] {
    const found = getIn(data, [...base, ...more]);
    return isObject(found) ? Object.entries(found) : [];
  }

  function count(...more: Key[]): number {
    const found = getIn(data, [...base, ...more]);
    return Array.isArray(found) ? found.length : 0;
  }

  /// Hands an edited copy of the form model on; one the form model refuses is told to the user.
  function edit(change: (next: Json) => Json) {
    let next: Json;
    try { next = change(data); } catch (error) { onError(error instanceof Error ? error.message : String(error)); return; }
    onEdit(next);
  }

  function set(raw: string, ...more: Key[]) {
    edit((next) => {
      const defaults: Record<string, unknown> = { 'request:method': 'GET' };
      const key = `${node?.kind}:${more.join('.')}`;
      if ((raw.trim() === "" && more.length) || (key in defaults && typed(raw) === defaults[key])) return deleteIn(next, [...base, ...more]);
      return setIn(next, [...base, ...more], typed(raw));
    });
  }

  function setTags(tags: Tags | undefined) {
    edit((next) => tags ? setIn(next, [...base, "tags"], tags) : deleteIn(next, [...base, "tags"]));
  }

  function remove(...more: Key[]) {
    edit((next) => {
      next = deleteIn(next, [...base, ...more]);
      // An emptied list or mapping is taken out too, rather than left as `{}` or `[]`.
      const parent = [...base, ...more.slice(0, -1)];
      return more.length > 1 && isEmpty(getIn(next, parent)) ? deleteIn(next, parent) : next;
    });
  }

  function rename(from: string, to: string, ...more: Key[]) {
    if (!to.trim() || to === from) return;
    edit((next) => renameIn(next, [...base, ...more], from, to));
  }

  function addEntry(name: string, value: unknown, ...more: Key[]) {
    let unique = name;
    for (let n = 2; entries(...more).some(([key]) => key === unique); n++) unique = `${name}${n}`;
    edit((next) => setIn(next, [...base, ...more, unique], value));
  }

  function addItem(value: unknown, ...more: Key[]) {
    edit((next) => addIn(next, [...base, ...more], value));
  }

  // --- request body -----------------------------------------------------------------------

  let textViewFor = $state<string|null>(null);
  const storedKind = $derived.by(() => {
    const body = get("body");
    if (body === undefined || body === null) return "none";
    if (typeof body !== "object") return "text";
    return ["json", "form", "file", "multipart"].find((kind) => kind in (body as object)) ?? "text";
  });

  const bodyKind = $derived(storedKind === "json" && textViewFor === shownKeyOf(node) ? "text" : storedKind);
  function setBodyKind(kind: string) {
    jsonError = "";
    if (storedKind === "json" && (kind === "text" || kind === "json")) {
      textViewFor = kind === "text" ? shownKeyOf(node) : null;
      return;
    }
    textViewFor = null;
    if (storedKind === "text" && kind === "json" && get("body") !== "") {
      try {
        const json = JSON.parse(String(get("body")));
        edit(next => setIn(next,[...base,"body"],{json}));
      } catch { jsonError = "The text is not valid JSON."; }
      return;
    }
    edit((next) => {
      const path = [...base, "body"];
      if (kind === "none") return deleteIn(next, path);
      if (kind === "text") return setIn(next, path, "");
      if (kind === "json") return setIn(next, path, { json: {} });
      if (kind === "form") return setIn(next, path, { form: { field: "" } });
      if (kind === "multipart") return setIn(next, path, { multipart: { fields: { field: "" } } });
      return setIn(next, path, { file: "" });
    });
  }

  function setBodyText(value: string) {
    if (storedKind === "json" && textJson === undefined) {
      try {
        const json = JSON.parse(value);
        edit(next => setIn(next, [...base, "body"], {json}));
        return;
      } catch { /* Non-JSON input becomes a plain text request body. */ }
    }
    edit(next => setIn(next, [...base, "body"], value));
  }

  function setJson(raw: string) {
    try {
      const parsed = JSON.parse(raw);
      jsonError = "";
      edit((next) => setIn(next, [...base, "body", "json"], parsed));
    } catch (error) {
      jsonError = String(error).replace("SyntaxError: ", "");
    }
  }


  const target_kind = $derived(get("url") !== undefined ? "url" : "path");
  /** A request's name in the results when it has none: its path as written, without the query
   * string; with a URL, the part after the host. */
  const defaultName = $derived.by(() => {
    const target = show(get(target_kind)).split("?")[0];
    return target_kind === "url" ? target.replace(/^[a-z][a-z0-9+.-]*:[/][/][^/]*/i, "") || "/" : target;
  });
</script>

{#snippet pairs(title: string, at: Key[], newKey: string, keyHint: string)}
  <section>
    <h4>{title} <button class="ghost add" onclick={() => addEntry(newKey, "", ...at)}>+ Add</button></h4>
    {#each entries(...at) as [key, value] (key)}
      <div class="pair">
        <input aria-label={`${title} name`} value={key} placeholder={keyHint} onchange={(e) => rename(key, e.currentTarget.value, ...at)} />
        <input aria-label={`${title} ${key} value`} value={show(value)} placeholder="value" onchange={(e) => { const value = e.currentTarget.value; edit((next) => setIn(next, [...base, ...at, key], value)); }} />
        <button class="ghost" title="Remove" onclick={() => remove(...at, key)}>✕</button>
      </div>
    {/each}
  </section>
{/snippet}

{#snippet tagEditor()}
  {#key shownKeyOf(node)}<TagEditor tags={get("tags")} code={computed?.tags} inherited={inheritedTags} used={usedTags} onChange={setTags} {onShowCode} />{/key}
{/snippet}

<div class="inspector" bind:this={pane} use:inputCompletions={variables}>
  {#if !node}
    <p class="dim">Select an item in the outline to edit it.</p>
  {:else}
    <header>
      <span class="kind">{node.kind}</span>
      {#if nameEditable && titleEditing}
        <input class="title title-input" bind:this={titleInput} bind:value={titleDraft} aria-label="Name" placeholder={node.kind === "request" ? `${show(get("method")) || "GET"} ${defaultName}` : "Name"} onkeydown={titleKeys} onblur={saveTitle} />
      {:else if nameEditable}
        <button class="title title-button" class:placeholder={!currentName} title={node.kind === "request" ? "The name in the results; click to rename (empty: the path)" : "Click to rename"} onclick={startTitle}>{currentName || (node.kind === "request" ? `${show(get("method")) || "GET"} ${defaultName}` : node.label)}</button>
      {:else}
        <span class="title">{node.label}</span>
      {/if}
      <span class="dim">line {node.line}</span>
    </header>

    {#if node.kind === "request"}
      <div class="line">
        <Dropdown class="method" aria-label="Method" value={show(get("method")) || "GET"} unset={!show(get("method"))} onchange={(v) => set(v === "GET" ? "" : v, "method")} options={METHODS.map((method) => ({ value: method, label: method }))} />
        <Dropdown
          class="target"
          aria-label="Target"
          value={target_kind}
          title="A path is appended to the base URL; a URL stands on its own"
          options={[{ value: "path", label: "Path", hint: "after the base URL" }, { value: "url", label: "URL", hint: "on its own" }]}
          onchange={(kind) => {
            const current = show(get(target_kind));
            edit((next) => setIn(deleteIn(next, [...base, target_kind]), [...base, kind], current));
          }}
        />
        <input class="grow mono" aria-label={target_kind === "path" ? "Path" : "URL"} value={show(get(target_kind))} placeholder={target_kind === "path" ? "/api/…" : "https://…"} onchange={(e) => set(e.currentTarget.value, target_kind)} />
      </div>

      <div class="request-tabs" role="tablist" aria-label="Request settings">
        {#each requestTabs as tab}
          <button role="tab" id={`request-tab-${tabId(tab)}`} aria-controls={`request-panel-${tabId(tab)}`} aria-selected={requestTab === tab} tabindex={requestTab === tab ? 0 : -1} class:active={requestTab === tab} disabled={tabDisabled(tab)} title={RECORDED_TABS.includes(tab) ? (recorded?.error ? `Recording ${rec} not found in the project's recorded/ folder` : recorded?.read ? `As recorded (rec ${rec}); right-click selected response text to add an assertion or extractor` : "Reading the recording…") : undefined} onclick={() => requestTab = tab} onkeydown={tabKeys}>{tab}{#if tabCount(tab)}<span class="badge">{tabCount(tab)}</span>{/if}</button>
        {/each}
      </div>
      <div class="tab-panel" role="tabpanel" id="request-panel-Parameters" aria-labelledby="request-tab-Parameters" hidden={requestTab !== "Parameters"}>
        {@render pairs("Query parameters", ["query"], "name", "name")}
        {#if !entries("query").length}<p class="empty-hint">Add parameters to append to the request URL. Use the Body tab for form fields or JSON.</p>{/if}
      </div>
      <div class="tab-panel" role="tabpanel" id="request-panel-Headers" aria-labelledby="request-tab-Headers" hidden={requestTab !== "Headers"}>
      <HeaderGroups used={headers.groups} {data} requestPath={base} available={headerSets} onEdit={onEdit}/>
      <HeaderTable {data} path={[...base,"headers"]} title="Request headers" inherited={headers.rows} groups={headers.groups} {onEdit}/>

      </div>
      <div class="tab-panel" role="tabpanel" id="request-panel-Body" aria-labelledby="request-tab-Body" hidden={requestTab !== "Body"}>
      {#if computed?.body}
        <section>
          <h4>Body <button class="ghost" onclick={onShowCode}>Edit in code</button></h4>
          <pre>{computed.body}</pre>
        </section>
      {:else}
      <section>
        <h4>
          Body
          <Dropdown aria-label="Body kind" value={bodyKind} unset={bodyKind === "none"} onchange={(v) => setBodyKind(v)} options={[{ value: "none", label: "None" }, { value: "text", label: "Text" }, { value: "json", label: "JSON" }, { value: "form", label: "Form fields" }, { value: "multipart", label: "Multipart (file upload)" }, { value: "file", label: "File" }]} />
        </h4>
        {#if bodyKind === "text"}
          <textarea class="mono" rows="5" value={storedKind === "json" ? (textJson ?? JSON.stringify(get("body","json"),null,2)) : show(get("body"))} onchange={(e) => setBodyText(e.currentTarget.value)}></textarea>
        {:else if bodyKind === "json"}
          <textarea class="mono" rows="7" value={JSON.stringify(get("body", "json"), null, 2)} onchange={(e) => setJson(e.currentTarget.value)}></textarea>
        {:else if bodyKind === "file"}
          <input class="wide mono" value={show(get("body", "file"))} placeholder="path in the project folder" onchange={(e) => set(e.currentTarget.value, "body", "file")} />
        {/if}
      </section>
      {#if jsonError}<small class="bad">{jsonError}</small>{/if}
      {#if bodyKind === "form"}{@render pairs("Form fields", ["body", "form"], "field", "name")}{/if}
      {#if bodyKind === "multipart"}
        {@render pairs("Form fields", ["body", "multipart", "fields"], "field", "name")}
        <section>
          <h4>Files <button class="ghost add" onclick={() => addItem({ name: "file", file: "" }, "body", "multipart", "files")}>+ Add</button></h4>
          {#each { length: count("body", "multipart", "files") } as _, i (i)}
            <div class="pair upload">
              <input value={show(get("body", "multipart", "files", i, "name"))} placeholder="field name" onchange={(e) => set(e.currentTarget.value, "body", "multipart", "files", i, "name")} />
              <input class="mono" value={show(get("body", "multipart", "files", i, "file"))} placeholder="path in the project folder" onchange={(e) => set(e.currentTarget.value, "body", "multipart", "files", i, "file")} />
              <input value={show(get("body", "multipart", "files", i, "contentType"))} placeholder="application/octet-stream" title="MIME type" onchange={(e) => set(e.currentTarget.value, "body", "multipart", "files", i, "contentType")} />
              <input value={show(get("body", "multipart", "files", i, "filename"))} placeholder="name sent (file's own)" onchange={(e) => set(e.currentTarget.value, "body", "multipart", "files", i, "filename")} />
              <button class="ghost" title="Remove" onclick={() => remove("body", "multipart", "files", i)}>✕</button>
            </div>
          {/each}
          <label class="inline">
            <span>Part headers</span>
            <Dropdown unset={!show(get("body", "multipart", "browserCompatible"))} value={show(get("body", "multipart", "browserCompatible"))} onchange={(v) => set(v, "body", "multipart", "browserCompatible")} options={[{ value: "", label: "as a browser sends them" }, { value: "false", label: "with Content-Type and transfer encoding on every part" }]} />
          </label>
        </section>
      {/if}
      {/if}

      </div>
      <div class="tab-panel" role="tabpanel" id="request-panel-Assertions" aria-labelledby="request-tab-Assertions" hidden={requestTab !== "Assertions"}>
      {#if asForm.Assertions}
        <button class="ghost back" onclick={() => (asForm.Assertions = false)}>← Back to the builder</button>
        <SchemaForm {data} path={[...base,"assert"]} {onEdit} label="Assertion"/>
        <small class="dim">Each assertion can combine checks. Status checks replace the default failure rule for HTTP 4xx/5xx.</small>
      {:else if requestTab === "Assertions"}
        <ResponseRules kind="assert" {checks} responses={previewResponses} onAddCheck={(value) => addItem(value, "assert")} onSetCheck={setCheck} onRemoveCheck={(i) => remove("assert", i)} onSetExtractor={setExtractor} onRemoveExtractor={(name) => remove("extract", name)} pending={pendingPick} onPendingDone={() => (pendingPick = null)} onEditAsForm={() => (asForm.Assertions = true)} />
      {/if}
      </div>
      <div class="tab-panel" role="tabpanel" id="request-panel-Extractors" aria-labelledby="request-tab-Extractors" hidden={requestTab !== "Extractors"}>
      {#if asForm.Extractors}
        <button class="ghost back" onclick={() => (asForm.Extractors = false)}>← Back to the builder</button>
        <SchemaForm {data} path={[...base,"extract"]} {onEdit} label="Extractor"/>
        <small class="dim">Extractors run in order. Use Source to read headers, URL, status or a previously extracted variable.</small>
      {:else if requestTab === "Extractors"}
        <ResponseRules kind="extract" {checks} extractors={entries("extract")} responses={previewResponses} onAddCheck={(value) => addItem(value, "assert")} onSetCheck={setCheck} onRemoveCheck={(i) => remove("assert", i)} onSetExtractor={setExtractor} onRemoveExtractor={(name) => remove("extract", name)} {literals} pending={pendingPick} onPendingDone={() => (pendingPick = null)} onEditAsForm={() => (asForm.Extractors = true)} />
      {/if}
      </div>
      <div class="tab-panel" role="tabpanel" id="request-panel-Tags" aria-labelledby="request-tab-Tags" hidden={requestTab !== "Tags"}>
        {@render tagEditor()}
      </div>
      <div class="tab-panel" role="tabpanel" id="request-panel-Advanced" aria-labelledby="request-tab-Advanced" hidden={requestTab !== "Advanced"}>
      <SchemaForm tooltips {data} path={base} {onEdit} inherited={requestDefaults} exclude={["tags"]} only={["report", "timeout", "connectTimeout", "version", "followRedirects", "preflight", ...(get("preflight") ? ["preflightSuffix", "preflightCors"] : [])]}/>

      </div>
      {#if recorded?.read && RECORDED_TABS.includes(requestTab)}
        <div class="tab-panel recorded" role="tabpanel" id={`request-panel-${tabId(requestTab)}`} aria-labelledby={`request-tab-${tabId(requestTab)}`}>
          {#if requestTab === "Recorded request"}
            <p class="dim note">As recorded{recorded.read.source ? ` in ${recorded.read.source}` : ""} · id <code>{rec}</code>. Read-only.</p>
          {/if}
          <RecordedMessage recorded={recorded.read} side={requestTab === "Recorded request" ? "request" : "response"} actions={responseActions} />
        </div>
      {/if}
    {:else if node.kind === "headerProfile"}
      <p class="dim note">A shared header set. Requests add it with <code>headers: {"{"} ...{node.label} {"}"}</code>, before their own headers.</p>
      <HeaderTable {data} path={base} title={node.label} onEdit={onEdit}/>
    {:else if node.kind === "profile"}
      <ProfileEditor {data} path={base} {onEdit} {api} {folder} {files} {onOpenFile} {onFilesChanged} browserProject={!!browserUse?.flows.length} {computed} {onShowCode}/>
    {:else if node.kind === "flow"}
      <FlowEditor {data} path={base} {onEdit} id={node.detail} {profiles} {inheritedTags} {usedTags} browserFlows={browserUse?.flows} check={api.browserPatternCheck} {computed} {onShowCode}/>
    {:else if node.kind === "test"}
      <TestEditor {onRenameTest} {outline} {data} path={base.slice(0, 2)} {onEdit} {flows} {profiles}/>
    {:else if node.kind === "transaction"}
      <!-- A transaction's name is edited in the title; its steps in the explorer. -->
      <h4>Tags</h4>
      {@render tagEditor()}
    {:else if node.kind === "think"}
      <DelayEditor {data} path={base} label="Think time" {onEdit}/>
    {:else if node.kind === "parallel"}
      <!-- `vu.parallel(branches, { concurrency })`: without it every branch starts at once. -->
      <label class="concurrency"><span>Concurrency</span>
        <input class="mono" inputmode="numeric" aria-label="Concurrency" value={show(get("maxConcurrency"))} placeholder="no limit" title="Most branches running at once; empty: every branch starts at once"
          onchange={(e) => { const v = e.currentTarget.value.trim(); if (v && !/^[1-9]\d*$/.test(v)) { e.currentTarget.value = show(get("maxConcurrency")); return; } set(v, "maxConcurrency"); }} />
      </label>
      <p class="hint">Most branches running at once. Empty: every branch starts at once.</p>
    {:else}
      <SchemaForm {data} path={base} {onEdit} label={node.label}/>
    {/if}
  {/if}
</div>

<style>
  .inspector {
    padding: 12px 16px 24px;
    overflow: auto;
    height: 100%;
    user-select: text;
    width: 100%;
    container-type: inline-size;
  }

  header {
    display: flex;
    align-items: baseline;
    gap: 8px;
    margin-bottom: 12px;
  }

  .kind {
    flex: none;
    font-size: 10px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--accent);
    border: 1px solid var(--line);
    border-radius: 4px;
    padding: 0 5px;
  }

  .title {
    font-weight: 600;
    font-size: 14px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    flex: 1;
  }
  .title-button { text-align: left; border: 1px solid transparent; background: transparent; padding: 2px 6px; margin-left: 0; border-radius: 5px; color: inherit; cursor: text; min-width: 0; }
  .title-button:hover, .title-button:focus-visible { border-color: var(--line); background: var(--raised); }
  .title-button.placeholder { color: var(--dim); font-weight: 500; }
  .title-input { font-size: 14px; padding: 2px 6px; margin-left: 0; min-width: 0; }
  .back { font-size: 12px; margin-bottom: 8px; }

  .line {
    display: flex;
    gap: 6px;
    margin-bottom: 8px;
  }

  .line :global(.dropdown.method) {
    font-weight: 600;
    width: 104px;
    flex: none;
  }

  .line :global(.dropdown.target) {
    width: 76px;
    flex: none;
  }

  .grow {
    flex: 1;
  }

  label {
    display: grid;
    grid-template-columns: minmax(110px, 190px) minmax(0, 1fr);
    align-items: center;
    gap: 2px 12px;
    margin-bottom: 8px;
  }

  label > span {
    color: var(--text);
  }


  section {
    margin-top: 14px;
    border-top: 1px solid var(--line);
    padding-top: 10px;
  }

  h4 {
    margin: 0 0 8px;
    font-size: 12px;
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .add {
    color: var(--accent);
    padding: 0 6px;
    font-size: 12px;
  }

  .pair {
    display: grid;
    grid-template-columns: minmax(120px, 0.6fr) 1fr 28px;
    gap: 6px;
    margin-bottom: 6px;
  }



  .pair.upload {
    grid-template-columns: minmax(100px, 0.5fr) 1fr minmax(120px, 0.7fr) minmax(120px, 0.7fr) 28px;
  }

  .inline {
    margin-top: 8px;
  }



  .pair button {
    padding: 0;
    justify-content: center;
    color: var(--dim);
  }

  #request-panel-Body textarea { height: clamp(14rem, 45vh, 48rem); }

  textarea {
    width: 100%;
    font-size: 12px;
    line-height: 1.5;
    color: inherit;
    background: var(--bg);
    border: 1px solid var(--line);
    border-radius: 6px;
    padding: 8px 10px;
    resize: vertical;
  }

  .wide {
    width: 100%;
  }




  .bad {
    color: var(--bad);
  }

  .note { font-size: 12px; margin: 0 0 8px; }
  .concurrency input { max-width: 160px; }
  .hint { color: var(--dim); font-size: 11px; margin: 0 0 8px; }
  .request-tabs { display: flex; gap: 3px; border-bottom: 1px solid var(--line); margin: 18px -4px 0; overflow-x: auto; }
  .request-tabs button { border: 0; border-radius: 5px 5px 0 0; padding: 9px 12px; background: transparent; color: var(--dim); border-bottom: 2px solid transparent; }
  .request-tabs button.active { color: var(--accent); background: var(--raised); border-bottom-color: var(--accent); }
  .badge { background: var(--select); border-radius: 10px; padding: 0 5px; font-size: 10px; }
  .tab-panel { padding: 10px 0; }
  .tab-panel > section:first-child { border: 0; margin-top: 0; }
  .empty-hint { color: var(--dim); font-size: 12px; padding: 16px; border: 1px dashed var(--line); border-radius: 6px; }
  @container (max-width: 650px) {
    .pair.upload { grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); padding: 8px; border: 1px solid var(--line); border-radius: 6px; }
    label { grid-template-columns: 110px minmax(0, 1fr); }
    .pair { grid-template-columns: minmax(0, .7fr) minmax(0, 1fr) 28px; }
  }
</style>
