<script lang="ts">
  // UI-mode: edit the selected item with a form. Every change is written into the YAML text
  // through the document model, so comments and layout elsewhere stay as they are.
  import { parseDocument, isMap, isSeq, type Document } from "yaml";
  import { inputCompletions } from "./input-complete";
  import WorkloadStages from "./WorkloadStages.svelte";
  import SchemaForm from "./SchemaForm.svelte";
  import ScriptEditor from "./ScriptEditor.svelte";
  import type { Backend } from "./backend";
  import DelayEditor from "./DelayEditor.svelte";
  import HeaderTable from "./HeaderTable.svelte";
  import HeaderGroups from "./HeaderGroups.svelte";
  import type { OutlineNode } from "./backend";
  import { setDefaultProfile } from "./plan-edit";
  import { schemaAt } from "./form-schema";

  let { node, text, onEdit, api, planPath }: {api:Backend;planPath:string; node: OutlineNode | null; text: string; onEdit: (text: string) => void } = $props();

  type Key = string | number;
  const METHODS = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

  const segments = (path: string[]): Key[] => path.map((s) => (/^\d+$/.test(s) ? Number(s) : s));

  const doc = $derived(parseDocument(text));
  const base = $derived(node ? segments(node.path) : []);
  let jsonError = $state("");
  const requestTabs = ["Parameters", "Body", "Headers", "Assertions", "Extractors", "Scripts", "Advanced"];
  let requestTab = $state("Parameters");
  function tabKeys(event: KeyboardEvent) {
    if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    const index = requestTabs.indexOf(requestTab);
    requestTab = requestTabs[event.key === "Home" ? 0 : event.key === "End" ? requestTabs.length - 1 : (index + (event.key === "ArrowRight" ? 1 : -1) + requestTabs.length) % requestTabs.length];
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
    onEdit(next.toString({ lineWidth: 0 }));
  }

  function set(raw: string, ...more: Key[]) {
    edit((next) => {
      const defaults: Record<string, unknown> = {
        'request:method': 'GET', 'parallel:maxConcurrency': 100, 'while:maxIterations': 1000,
        'csv:delimiter': ',', 'csv:sharing': 'shared',
        'defaults:http.connectTimeout': '10s', 'defaults:http.responseTimeout': '60s',
        'defaults:http.followRedirects': false, 'defaults:http.keepAlive': true,
        'defaults:cookies.enabled': true,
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

  // A profile's CSV file takes the options of the `csv` step.
  const csvOptions = schemaAt(["flows", "_", "steps", 0, "csv"]);
  const fileName = (entry: unknown) => show(entry && typeof entry === "object" ? (entry as { file?: unknown }).file : entry);
  function act(change: () => string) { try { onEdit(change()); } catch (error) { jsonError = String(error); } }

  const target_kind = $derived(get("url") !== undefined ? "url" : "path");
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

<div class="inspector" use:inputCompletions={{text,path:node?.path}}>
  {#if !node}
    <p class="dim">Select an item in the outline to edit it.</p>
  {:else}
    <header>
      <span class="kind">{node.kind}</span>
      <span class="title">{node.label}</span>
      <span class="dim">line {node.line}</span>
    </header>

    {#if node.kind === "request"}
      <div class="line">
        <select class="method" value={show(get("method")) || "GET"} onchange={(e) => set(e.currentTarget.value === "GET" ? "" : e.currentTarget.value, "method")}>
          {#each METHODS as method}<option value={method}>{method}</option>{/each}
        </select>
        <select
          class="target"
          value={target_kind}
          title="A path is appended to the base URL; a URL stands on its own"
          onchange={(e) => {
            const kind = e.currentTarget.value;
            const current = show(get(target_kind));
            edit((next) => {
              next.deleteIn([...base, target_kind]);
              next.setIn([...base, kind], current);
            });
          }}
        >
          <option value="path">Path</option>
          <option value="url">URL</option>
        </select>
        <input class="grow mono" value={show(get(target_kind))} placeholder={target_kind === "path" ? "/api/…" : "https://…"} onchange={(e) => set(e.currentTarget.value, target_kind)} />
      </div>
      <label><span>Name</span><input value={show(get("name"))} placeholder="shown in the results" onchange={(e) => set(e.currentTarget.value, "name")} /></label>

      <div class="request-tabs" role="tablist" aria-label="Request settings">
        {#each requestTabs as tab}
          <button role="tab" id={`request-tab-${tab}`} aria-controls={`request-panel-${tab}`} aria-selected={requestTab === tab} tabindex={requestTab === tab ? 0 : -1} class:active={requestTab === tab} onclick={() => requestTab = tab} onkeydown={tabKeys}>{tab}{#if tabCount(tab)}<span class="badge">{tabCount(tab)}</span>{/if}</button>
        {/each}
      </div>
      <div class="tab-panel" role="tabpanel" id="request-panel-Parameters" aria-labelledby="request-tab-Parameters" hidden={requestTab !== "Parameters"}>
        {@render pairs("Query parameters", ["query"], "name", "name")}
        {#if !entries("query").length}<p class="empty-hint">Add parameters to append to the request URL. Use the Body tab for form fields or JSON.</p>{/if}
      </div>
      <div class="tab-panel" role="tabpanel" id="request-panel-Headers" aria-labelledby="request-tab-Headers" hidden={requestTab !== "Headers"}>
      <HeaderGroups {text} requestPath={base} onEdit={onEdit}/>
      <HeaderTable {text} path={[...base,"headers"]} title="Request headers" onEdit={onEdit}/>

      </div>
      <div class="tab-panel" role="tabpanel" id="request-panel-Body" aria-labelledby="request-tab-Body" hidden={requestTab !== "Body"}>
      <section>
        <h4>
          Body
          <select value={bodyKind} onchange={(e) => setBodyKind(e.currentTarget.value)}>
            <option value="none">None</option>
            <option value="text">Text</option>
            <option value="json">JSON</option>
            <option value="form">Form fields</option>
            <option value="multipart">Multipart (file upload)</option>
            <option value="file">File</option>
          </select>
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
            <select value={show(get("body", "multipart", "browserCompatible"))} onchange={(e) => set(e.currentTarget.value, "body", "multipart", "browserCompatible")}>
              <option value="">as a browser sends them</option><option value="false">with Content-Type and transfer encoding on every part</option>
            </select>
          </label>
        </section>
      {/if}

      </div>
      <div class="tab-panel" role="tabpanel" id="request-panel-Assertions" aria-labelledby="request-tab-Assertions" hidden={requestTab !== "Assertions"}>
      <SchemaForm {text} path={[...base,"assert"]} {onEdit} label="Assertion"/>
      <small class="dim">Each assertion can combine checks. Status checks replace the default failure rule for HTTP 4xx/5xx.</small>
      </div>
      <div class="tab-panel" role="tabpanel" id="request-panel-Extractors" aria-labelledby="request-tab-Extractors" hidden={requestTab !== "Extractors"}>
      <SchemaForm {text} path={[...base,"extract"]} {onEdit} label="Extractor"/>
      <small class="dim">Extractors run in order. Use Source to read headers, URL, status or a previously extracted variable.</small>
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
      <SchemaForm {text} path={base} {onEdit} only={["response", "report", "encoding", "timeout", "connectTimeout", "keepAlive", "version", "followRedirects", "cache", "cacheExpires", "sourceAddress", "proxy", "hosts", "auth"]}/>

      </div>
    {:else if node.kind === "headerProfile"}
      <HeaderTable {text} path={base} title={node.label} onEdit={onEdit}/>
    {:else if node.kind === "defaults"}
      <SchemaForm {text} path={[...base,"http"]} {onEdit}/>
      <HeaderTable {text} path={[...base,"headers"]} title="Default headers" onEdit={onEdit}/>
      <HeaderGroups {text} onEdit={onEdit}/>
      <SchemaForm {text} path={[...base,"cookies"]} {onEdit} label="Cookies"/>
    {:else if node.kind === "profile"}
      <div class="default-profile">
        {#if get("default") === true}<span class="chip">Default profile</span><span class="dim">Validation uses it, and so does every workload that names no profile.</span>
        {:else}<button onclick={() => act(() => setDefaultProfile(text, node.path[1]))}>Set as default profile</button><span class="dim">The default profile is used by validation and by workloads that name none.</span>{/if}
      </div>
      <section>
        <h4>Variables</h4>
        <SchemaForm {text} path={[...base,"variables"]} {onEdit} label="variable"/>
      </section>
      <section>
        <h4>Value files <button class="ghost add" onclick={() => addItem("", "files")}>+ Add file</button></h4>
        <p class="empty-note dim">Paths next to the plan. A .yaml, .json or .xml file sets a variable per value. A .csv file gives every user its next row at each iteration, a variable per column; with CSV options any text file can be read that way.</p>
        {#each { length: count("files") } as _, i (i)}
          {@const entry = get("files", i)}
          {@const detailed = !!entry && typeof entry === "object"}
          <div class="pair file">
            <input class="mono" aria-label={`Value file ${i + 1}`} value={fileName(entry)} placeholder="data/users.csv" onchange={(e) => edit((next) => next.setIn(detailed ? [...base, "files", i, "file"] : [...base, "files", i], e.currentTarget.value))} />
            {#if detailed}<button class="ghost" title="Keep only the file name" onclick={() => edit((next) => next.setIn([...base, "files", i], fileName(entry)))}>No options</button>
            {:else if !/\.(ya?ml|json|xml)$/i.test(fileName(entry))}<button class="ghost" title="Delimiter, sharing between users, what happens at the last row" onclick={() => edit((next) => next.setIn([...base, "files", i], next.createNode({ file: fileName(entry) })))}>CSV options…</button>
            {:else}<span></span>{/if}
            <button class="ghost" title="Remove" onclick={() => remove("files", i)}>✕</button>
          </div>
          {#if detailed}<div class="file-options"><SchemaForm {text} path={[...base,"files",i]} {onEdit} definition={csvOptions} exclude={["file"]}/></div>{/if}
        {/each}
      </section>
      {#if jsonError}<small class="bad">{jsonError}</small>{/if}
    {:else if node.kind === "script"}
      <ScriptEditor {text} path={base} {api} {planPath} {onEdit}/>
    {:else if node.kind === "transaction"}
      <label><span>Name</span><input value={show(get("name"))} onchange={e=>set(e.currentTarget.value,"name")}/></label>
      <DelayEditor {text} path={[...base,"delay"]} label="Transaction delay" optional {onEdit}/>
      <DelayEditor {text} path={[...base,"pacing"]} label="Transaction pacing" optional {onEdit}/>
      <small class="dim">Delay precedes timing. Pacing sets the minimum full cycle duration, including delay and execution.</small>
    {:else if node.kind === "think"}
      <DelayEditor {text} path={base} label="Think time" {onEdit}/>
    {:else if node.kind === "workload"}
      <SchemaForm {text} path={base} {onEdit} exclude={get("stages") !== undefined ? ["stages","users","rampUp","duration","rate"] : ["stages"]}/>
      <WorkloadStages {text} path={base} {onEdit}/>
    {:else if node.kind === "sample"}
      <SchemaForm {text} path={base} {onEdit} only={["name"]}/>
      <ScriptEditor {text} path={[...base,"script"]} {api} {planPath} {onEdit}/>
    {:else}
      <SchemaForm {text} path={base} {onEdit} label={node.label} exclude={node.kind === "parallel" ? ["steps"] : []}/>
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

  .line {
    display: flex;
    gap: 6px;
    margin-bottom: 8px;
  }

  .method {
    font-weight: 600;
    width: 104px;
  }

  .target {
    width: 76px;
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

  .default-profile { display: flex; align-items: center; gap: 10px; margin-bottom: 4px; font-size: 12px; }
  .chip { color: var(--accent); border: 1px solid var(--accent); border-radius: 10px; padding: 1px 9px; font-weight: 600; }
  .pair.file { grid-template-columns: minmax(0, 1fr) auto 28px; }
  .file-options { margin: 0 0 10px 12px; padding-left: 12px; border-left: 2px solid var(--line); }
  .empty-note { font-size: 11px; margin: 0 0 8px; }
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
