<script lang="ts">
  // UI-mode: edit the selected item with a form. Every change is written into the YAML text
  // through the document model, so comments and layout elsewhere stay as they are.
  import { parseDocument, isMap, isSeq, type Document } from "yaml";
  import { parsed } from './yaml-cache.ts';
  import { writeYaml } from "./yaml-write.ts";
  import { inputCompletions } from "./input-complete";
  import TestEditor from "./TestEditor.svelte";
  import FlowEditor from "./FlowEditor.svelte";
  import ProfileEditor from "./ProfileEditor.svelte";
  import SchemaForm from "./SchemaForm.svelte";
  import Dropdown from "./Dropdown.svelte";
  import ScriptEditor from "./ScriptEditor.svelte";
  import type { Backend } from "./backend";
  import DelayEditor from "./DelayEditor.svelte";
  import HeaderTable from "./HeaderTable.svelte";
  import HeaderGroups from "./HeaderGroups.svelte";
  import type { OutlineNode } from "./backend";
  import RecordedMessage from "./RecordedMessage.svelte";
  import type { Recorded } from "./recorded";
  import { applyAddition, type ResponseActions } from "./response-actions";
  import { onRequestTab } from "./inspector-tab";
  import { untrack } from "svelte";
  import ResponseRules from "./ResponseRules.svelte";
  import { lastSampleFor, responseFromRecorded, responseFromSample, type PreviewResponse } from "./rule-preview";
  import { literalAccess, yamlLiteralUses, yamlUseVariable, type LiteralAccess } from "./literal-use";
  import type { PickedPart } from "./rule-builder";

  let { node, text, onEdit, api, planPath, outline = [], planText = text, folder = "", files = [], onOpenFile = () => {}, onSelectPath = () => {}, onFilesChanged, typescript = false, validationSamples = [], validationSample, validationStale = false, literals }: {
    /** The step is TypeScript shown in plan form: only what TypeScript steps have is offered. */
    typescript?: boolean;
    /** The results of the last validation run: a request's last response is tested against too. */
    validationSamples?: readonly unknown[];
    /** The request's last validation response, when the caller found it (TypeScript). */
    validationSample?: Parameters<typeof responseFromSample>[0] | null;
    /** The plan changed since the validation run. */
    validationStale?: boolean;
    /** Later requests that send an extracted value (TypeScript gives its own; YAML is read here). */
    literals?: LiteralAccess;
    api: Backend; planPath: string; node: OutlineNode | null; text: string; onEdit: (text: string) => void;
    /** The explorer's nodes: flows, header sets and profiles of the whole project. */
    outline?: OutlineNode[];
    /** The plan file's text (with the profiles), also while another file of a project is open. */
    planText?: string;
    /** The folder the plan's file paths are relative to, and the files in it. */
    folder?: string; files?: string[];
    onOpenFile?: (file: string) => void;
    /** Selects the item at a path of the open file. */
    onSelectPath?: (path: string[]) => void;
    onFilesChanged?: () => void;
  } = $props();
  // A newly picked item starts at the top of its screen.
  let pane = $state<HTMLDivElement>();
  let shownKey = "";
  $effect(() => { const key = node ? `${node.file ?? ""}:${node.path.join("/")}` : ""; if (key !== shownKey) { shownKey = key; if (pane) pane.scrollTop = 0; } });
  const flows = $derived(outline.filter((n) => n.kind === "flow").map((n) => ({ id: n.detail, name: n.label })));
  const headerSets = $derived(outline.filter((n) => n.kind === "headerProfile").map((n) => n.label));
  const profiles = $derived.by(() => {
    const map = parsed(planText).get("profiles", true);
    return isMap(map) ? map.items.map((pair) => { const data = (pair.value as { toJSON?: () => any } | null)?.toJSON?.() ?? {}; return { id: String(pair.key), isDefault: data?.default === true, data }; }) : [];
  });

  type Key = string | number;
  const METHODS = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

  const segments = (path: string[]): Key[] => path.map((s) => (/^\d+$/.test(s) ? Number(s) : s));

  const doc = $derived(parsed(text));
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
  const requestTabs = $derived(["Parameters", "Body", "Headers", "Assertions", "Extractors", ...(typescript ? [] : ["Scripts"]), "Advanced", ...(rec ? RECORDED_TABS : [])]);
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
    get typescript() { return typescript; },
    pick: (pick, tab) => { asForm[tab] = false; requestTab = tab; pendingPick = { tab, pick, n: (pendingPick?.n ?? 0) + 1 }; },
    add: async (addition) => {
      try {
        const done = applyAddition(text, base, addition);
        if (done.text !== text) onEdit(done.text);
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
  const yamlLiterals = literalAccess(() => text, (next) => onEdit(next), (current, literal) => yamlLiteralUses(current, base, literal), (current, literal, name) => yamlUseVariable(current, base, literal, name));
  const checks = $derived.by(() => { const list = get("assert"); return Array.isArray(list) ? list : []; });
  function setCheck(index: number, value: unknown) { edit((next) => next.setIn([...base, "assert", index], next.createNode(value))); }
  function setExtractor(from: string | null, name: string, value: unknown) {
    edit((next) => {
      const map = next.getIn([...base, "extract"], true);
      const pair = from === null || !isMap(map) ? undefined : map.items.find((p) => String((p.key as { value?: unknown })?.value ?? p.key) === from);
      if (pair) { (pair.key as { value: unknown }).value = name; pair.value = next.createNode(value); }
      else if (isMap(map)) map.set(name, next.createNode(value));
      else next.setIn([...base, "extract"], next.createNode({ [name]: value }));
    });
  }

  // ---- The name, edited in the title -------------------------------------------------------
  let titleEditing = $state(false), titleDraft = $state("");
  let titleInput = $state<HTMLInputElement>();
  const nameEditable = $derived(!!node && ["request", "transaction", "sample"].includes(node.kind));
  const currentName = $derived(nameEditable ? show(get("name")) : "");
  function startTitle() { titleDraft = currentName; titleEditing = true; queueMicrotask(() => { titleInput?.focus(); titleInput?.select(); }); }
  function saveTitle() {
    if (!titleEditing) return;
    titleEditing = false;
    const next = titleDraft.trim();
    if (next === currentName) return;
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
  function tabCount(tab: string): number {
    if (tab === "Parameters") return entries("query").length;
    if (tab === "Headers") return entries("headers").length;
    if (tab === "Assertions") return count("assert");
    if (tab === "Extractors") return entries("extract").length;
    if (tab === "Scripts") return count("before") + count("after");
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
    const found = doc.getIn([...base, ...more]);
    return found && typeof found === "object" && "toJSON" in found ? (found as { toJSON(): unknown }).toJSON() : found;
  }

  /// The entries of a mapping at a path, in file order.
  function entries(...more: Key[]): [string, unknown][] {
    const found = doc.getIn([...base, ...more], true);
    if (!isMap(found)) return [];
    return found.items.map((p) => [String((p.key as { value: unknown }).value), (p.value as { toJSON?: () => unknown } | null)?.toJSON?.() ?? null]);
  }

  function count(...more: Key[]): number {
    const found = doc.getIn([...base, ...more], true);
    return isSeq(found) ? found.items.length : 0;
  }

  /// Applies a change to a fresh copy of the document and hands the new text back.
  function edit(change: (next: Document) => void) {
    const next = parseDocument(text);
    change(next);
    // No re-wrapping of long lines: only the edited value should change in the file.
    onEdit(writeYaml(next));
  }

  function set(raw: string, ...more: Key[]) {
    edit((next) => {
      const defaults: Record<string, unknown> = {
        'request:method': 'GET', 'parallel:maxConcurrency': 100, 'while:maxIterations': 1000,
        'csv:delimiter': ',', 'csv:sharing': 'shared',
      };
      const key = `${node?.kind}:${more.join('.')}`;
      if ((raw.trim() === "" && more.length) || (key in defaults && typed(raw) === defaults[key])) next.deleteIn([...base, ...more]);
      else next.setIn([...base, ...more], typed(raw));
    });
  }

  function remove(...more: Key[]) {
    edit((next) => {
      next.deleteIn([...base, ...more]);
      // An emptied list or mapping is taken out too, rather than left as `{}` or `[]`.
      const parent = next.getIn([...base, ...more.slice(0, -1)], true);
      if (more.length > 1 && ((isMap(parent) && parent.items.length === 0) || (isSeq(parent) && parent.items.length === 0))) next.deleteIn([...base, ...more.slice(0, -1)]);
    });
  }

  function rename(from: string, to: string, ...more: Key[]) {
    if (!to.trim() || to === from) return;
    edit((next) => {
      const map = next.getIn([...base, ...more], true);
      if (!isMap(map)) return;
      const pair = map.items.find((p) => String((p.key as { value: unknown }).value) === from);
      if (pair) (pair.key as { value: unknown }).value = to;
    });
  }

  function addEntry(name: string, value: unknown, ...more: Key[]) {
    let unique = name;
    for (let n = 2; entries(...more).some(([key]) => key === unique); n++) unique = `${name}${n}`;
    edit((next) => next.setIn([...base, ...more, unique], value));
  }

  function addItem(value: unknown, ...more: Key[]) {
    edit((next) => {
      const list = next.getIn([...base, ...more], true);
      if (isSeq(list)) list.add(next.createNode(value));
      else next.setIn([...base, ...more], next.createNode([value]));
    });
  }

  // --- request body -----------------------------------------------------------------------

  const bodyKind = $derived.by(() => {
    const body = get("body");
    if (body === undefined || body === null) return "none";
    if (typeof body !== "object") return "text";
    return ["json", "form", "file", "multipart"].find((kind) => kind in (body as object)) ?? "text";
  });

  function setBodyKind(kind: string) {
    jsonError = "";
    edit((next) => {
      const path = [...base, "body"];
      if (kind === "none") next.deleteIn(path);
      else if (kind === "text") next.setIn(path, "");
      else if (kind === "json") next.setIn(path, next.createNode({ json: {} }));
      else if (kind === "form") next.setIn(path, next.createNode({ form: { field: "" } }));
      else if (kind === "multipart") next.setIn(path, next.createNode({ multipart: { fields: { field: "" } } }));
      else next.setIn(path, next.createNode({ file: "" }));
    });
  }

  function setJson(raw: string) {
    try {
      const parsed = JSON.parse(raw);
      jsonError = "";
      edit((next) => next.setIn([...base, "body", "json"], next.createNode(parsed)));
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
        <input aria-label={`${title} ${key} value`} value={show(value)} placeholder="value" onchange={(e) => edit((next) => next.setIn([...base, ...at, key], at.includes("headers") || at.includes("hosts") ? e.currentTarget.value : typed(e.currentTarget.value)))} />
        <button class="ghost" title="Remove" onclick={() => remove(...at, key)}>✕</button>
      </div>
    {/each}
  </section>
{/snippet}

<div class="inspector" bind:this={pane} use:inputCompletions={{text,path:node?.path}}>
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
            edit((next) => {
              next.deleteIn([...base, target_kind]);
              next.setIn([...base, kind], current);
            });
          }}
        />
        <input class="grow mono" value={show(get(target_kind))} placeholder={target_kind === "path" ? "/api/…" : "https://…"} onchange={(e) => set(e.currentTarget.value, target_kind)} />
      </div>

      <div class="request-tabs" role="tablist" aria-label="Request settings">
        {#each requestTabs as tab}
          <button role="tab" id={`request-tab-${tabId(tab)}`} aria-controls={`request-panel-${tabId(tab)}`} aria-selected={requestTab === tab} tabindex={requestTab === tab ? 0 : -1} class:active={requestTab === tab} disabled={tabDisabled(tab)} title={RECORDED_TABS.includes(tab) ? (recorded?.error ? `Recording ${rec} not found in the store beside the plan` : recorded?.read ? `As recorded (rec ${rec}); right-click selected response text to add an assertion or extractor` : "Reading the recording…") : undefined} onclick={() => requestTab = tab} onkeydown={tabKeys}>{tab}{#if tabCount(tab)}<span class="badge">{tabCount(tab)}</span>{/if}</button>
        {/each}
      </div>
      <div class="tab-panel" role="tabpanel" id="request-panel-Parameters" aria-labelledby="request-tab-Parameters" hidden={requestTab !== "Parameters"}>
        {@render pairs("Query parameters", ["query"], "name", "name")}
        {#if !entries("query").length}<p class="empty-hint">Add parameters to append to the request URL. Use the Body tab for form fields or JSON.</p>{/if}
      </div>
      <div class="tab-panel" role="tabpanel" id="request-panel-Headers" aria-labelledby="request-tab-Headers" hidden={requestTab !== "Headers"}>
      <HeaderGroups {text} requestPath={base} available={headerSets} onEdit={onEdit}/>
      <HeaderTable {text} path={[...base,"headers"]} title="Request headers" onEdit={onEdit}/>

      </div>
      <div class="tab-panel" role="tabpanel" id="request-panel-Body" aria-labelledby="request-tab-Body" hidden={requestTab !== "Body"}>
      <section>
        <h4>
          Body
          <Dropdown aria-label="Body kind" value={bodyKind} unset={bodyKind === "none"} onchange={(v) => setBodyKind(v)} options={[{ value: "none", label: "None" }, { value: "text", label: "Text" }, { value: "json", label: "JSON" }, { value: "form", label: "Form fields" }, { value: "multipart", label: "Multipart (file upload)" }, { value: "file", label: "File" }]} />
        </h4>
        {#if bodyKind === "text"}
          <textarea class="mono" rows="5" value={show(get("body"))} onchange={(e) => edit((next) => next.setIn([...base, "body"], e.currentTarget.value))}></textarea>
        {:else if bodyKind === "json"}
          <textarea class="mono" rows="7" value={JSON.stringify(get("body", "json"), null, 2)} onchange={(e) => setJson(e.currentTarget.value)}></textarea>
          {#if jsonError}<small class="bad">{jsonError}</small>{/if}
        {:else if bodyKind === "file"}
          <input class="wide mono" value={show(get("body", "file"))} placeholder="path next to the plan" onchange={(e) => set(e.currentTarget.value, "body", "file")} />
        {/if}
      </section>
      {#if bodyKind === "form"}{@render pairs("Form fields", ["body", "form"], "field", "name")}{/if}
      {#if bodyKind === "multipart"}
        {@render pairs("Form fields", ["body", "multipart", "fields"], "field", "name")}
        <section>
          <h4>Files <button class="ghost add" onclick={() => addItem({ name: "file", file: "" }, "body", "multipart", "files")}>+ Add</button></h4>
          {#each { length: count("body", "multipart", "files") } as _, i (i)}
            <div class="pair upload">
              <input value={show(get("body", "multipart", "files", i, "name"))} placeholder="field name" onchange={(e) => set(e.currentTarget.value, "body", "multipart", "files", i, "name")} />
              <input class="mono" value={show(get("body", "multipart", "files", i, "file"))} placeholder="file next to the plan" onchange={(e) => set(e.currentTarget.value, "body", "multipart", "files", i, "file")} />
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

      </div>
      <div class="tab-panel" role="tabpanel" id="request-panel-Assertions" aria-labelledby="request-tab-Assertions" hidden={requestTab !== "Assertions"}>
      {#if asForm.Assertions}
        <button class="ghost back" onclick={() => (asForm.Assertions = false)}>← Back to the builder</button>
        <SchemaForm {text} path={[...base,"assert"]} {onEdit} label="Assertion"/>
        <small class="dim">Each assertion can combine checks. Status checks replace the default failure rule for HTTP 4xx/5xx.</small>
      {:else if requestTab === "Assertions"}
        <ResponseRules kind="assert" {checks} responses={previewResponses} dialect={typescript ? "typescript" : "yaml"} onAddCheck={(value) => addItem(value, "assert")} onSetCheck={setCheck} onRemoveCheck={(i) => remove("assert", i)} onSetExtractor={setExtractor} onRemoveExtractor={(name) => remove("extract", name)} confirm={(message) => api.confirm(message)} pending={pendingPick} onPendingDone={() => (pendingPick = null)} onEditAsForm={() => (asForm.Assertions = true)} />
      {/if}
      </div>
      <div class="tab-panel" role="tabpanel" id="request-panel-Extractors" aria-labelledby="request-tab-Extractors" hidden={requestTab !== "Extractors"}>
      {#if asForm.Extractors}
        <button class="ghost back" onclick={() => (asForm.Extractors = false)}>← Back to the builder</button>
        <SchemaForm {text} path={[...base,"extract"]} {onEdit} label="Extractor"/>
        <small class="dim">Extractors run in order. Use Source to read headers, URL, status or a previously extracted variable.</small>
      {:else if requestTab === "Extractors"}
        <ResponseRules kind="extract" {checks} extractors={entries("extract")} responses={previewResponses} dialect={typescript ? "typescript" : "yaml"} onAddCheck={(value) => addItem(value, "assert")} onSetCheck={setCheck} onRemoveCheck={(i) => remove("assert", i)} onSetExtractor={setExtractor} onRemoveExtractor={(name) => remove("extract", name)} literals={literals ?? yamlLiterals} confirm={(message) => api.confirm(message)} pending={pendingPick} onPendingDone={() => (pendingPick = null)} onEditAsForm={() => (asForm.Extractors = true)} />
      {/if}
      </div>
      <div class="tab-panel" role="tabpanel" id="request-panel-Scripts" aria-labelledby="request-tab-Scripts" hidden={requestTab !== "Scripts"}>
        {#each ["before", "after"] as phase}
          <section>
            <h4>{phase === "before" ? "Before sending" : "After receiving"}<button class="ghost add" onclick={() => addItem({ script: { inline: "" } }, phase)}>+ Add script</button></h4>
            {#each { length: count(phase) } as _, i (i)}
              <div class="script-heading"><button class="ghost" onclick={() => remove(phase, i)}>Remove script</button></div>
              <ScriptEditor {text} path={[...base,phase,i,"script"]} {api} {planPath} {onEdit}/>
            {/each}
          </section>
        {/each}
      </div>
      <div class="tab-panel" role="tabpanel" id="request-panel-Advanced" aria-labelledby="request-tab-Advanced" hidden={requestTab !== "Advanced"}>
      <SchemaForm {text} path={base} {onEdit} only={typescript ? ["response", "report", "timeout", "connectTimeout", "keepAlive", "version", "followRedirects"] : ["response", "report", "encoding", "timeout", "connectTimeout", "keepAlive", "version", "followRedirects", "sourceAddress", "proxy", "hosts", "auth"]}/>

      </div>
      {#if recorded?.read && RECORDED_TABS.includes(requestTab)}
        <div class="tab-panel recorded" role="tabpanel" id={`request-panel-${tabId(requestTab)}`} aria-labelledby={`request-tab-${tabId(requestTab)}`}>
          <p class="dim note">As recorded{recorded.read.source ? ` in ${recorded.read.source}` : ""} · id <code>{rec}</code>. Read-only.</p>
          <RecordedMessage recorded={recorded.read} side={requestTab === "Recorded request" ? "request" : "response"} actions={responseActions} />
        </div>
      {/if}
    {:else if node.kind === "headerProfile"}
      <p class="dim note">A shared header set. Requests add it with {#if typescript}<code>headers: {"{"} ...{node.label} {"}"}</code>, before their own headers.{:else}<code>useHeaders: [{node.label}]</code>, after the profile's headers and before their own.{/if}</p>
      <HeaderTable {text} path={base} title={node.label} onEdit={onEdit}/>
    {:else if node.kind === "fragment"}
      <p class="dim note">A shared transaction. A flow runs its steps with <code>call: {node.label}</code>. Add steps to it in the explorer.</p>
    {:else if node.kind === "profile"}
      <ProfileEditor {text} path={base} {onEdit} {api} {folder} {files} {onOpenFile} onSelect={onSelectPath} {onFilesChanged} actions={!typescript}/>
    {:else if node.kind === "flow"}
      <FlowEditor {text} path={base} {onEdit} id={node.detail} {profiles}/>
    {:else if node.kind === "test" || node.kind === "workload"}
      <TestEditor {text} path={base.slice(0, 2)} {onEdit} {flows} {profiles} confirm={(message) => api.confirm(message)} focus={node.kind === "workload" ? Number(node.path[3]) : null}/>
    {:else if node.kind === "script"}
      <ScriptEditor {text} path={base} {api} {planPath} {onEdit}/>
    {:else if node.kind === "transaction"}
      {#if !typescript}
      <DelayEditor {text} path={[...base,"delay"]} label="Transaction delay" optional {onEdit}/>
      <DelayEditor {text} path={[...base,"pacing"]} label="Transaction pacing" optional {onEdit}/>
      <small class="dim">Delay precedes timing. Pacing sets the minimum full cycle duration, including delay and execution.</small>
      {/if}
    {:else if node.kind === "think"}
      <DelayEditor {text} path={base} label="Think time" {onEdit}/>
    {:else if node.kind === "sample"}
      <ScriptEditor {text} path={[...base,"script"]} {api} {planPath} {onEdit}/>
    {:else}
      <SchemaForm {text} path={base} {onEdit} label={node.label} only={typescript && node.kind === "parallel" ? ["maxConcurrency"] : undefined} exclude={node.kind === "parallel" ? ["steps"] : []}/>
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
  .title-button { text-align: left; border: 1px solid transparent; background: transparent; padding: 2px 6px; margin-left: -6px; border-radius: 5px; color: inherit; cursor: text; min-width: 0; }
  .title-button:hover, .title-button:focus-visible { border-color: var(--line); background: var(--raised); }
  .title-button.placeholder { color: var(--dim); font-weight: 500; }
  .title-input { font-size: 14px; padding: 2px 6px; margin-left: -6px; min-width: 0; }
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
  .request-tabs { display: flex; gap: 3px; border-bottom: 1px solid var(--line); margin: 18px -4px 0; overflow-x: auto; }
  .request-tabs button { border: 0; border-radius: 5px 5px 0 0; padding: 9px 12px; background: transparent; color: var(--dim); border-bottom: 2px solid transparent; }
  .request-tabs button.active { color: var(--accent); background: var(--raised); border-bottom-color: var(--accent); }
  .badge { background: var(--select); border-radius: 10px; padding: 0 5px; font-size: 10px; }
  .tab-panel { padding: 10px 0; }
  .tab-panel > section:first-child { border: 0; margin-top: 0; }
  .empty-hint { color: var(--dim); font-size: 12px; padding: 16px; border: 1px dashed var(--line); border-radius: 6px; }
  .script-heading { display: flex; justify-content: space-between; margin: 8px 0; }
  @container (max-width: 650px) {
    .pair.upload { grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); padding: 8px; border: 1px solid var(--line); border-radius: 6px; }
    label { grid-template-columns: 110px minmax(0, 1fr); }
    .pair { grid-template-columns: minmax(0, .7fr) minmax(0, 1fr) 28px; }
  }
</style>
