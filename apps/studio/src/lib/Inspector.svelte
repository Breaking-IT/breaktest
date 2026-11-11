<script lang="ts">
  // UI-mode: edit the selected item with a form. Every change is written into the YAML text
  // through the document model, so comments and layout elsewhere stay as they are.
  import { parseDocument, isMap, isScalar, isSeq, type Document } from "yaml";
  import { inputCompletions } from "./input-complete";
  import ScriptEditor from "./ScriptEditor.svelte";
  import type { Backend } from "./backend";
  import DelayEditor from "./DelayEditor.svelte";
  import HeaderTable from "./HeaderTable.svelte";
  import HeaderGroups from "./HeaderGroups.svelte";
  import type { OutlineNode } from "./backend";

  let { node, text, onEdit, api, planPath }: {api:Backend;planPath:string; node: OutlineNode | null; text: string; onEdit: (text: string) => void } = $props();

  type Field = { key: string; label: string; placeholder?: string; options?: string[]; hint?: string };
  type Key = string | number;

  const forms: Record<string, Field[]> = {
    transaction: [{ key: "name", label: "Name" }],
    parallel: [{ key: "maxConcurrency", label: "At once", placeholder: "6" }],
    repeat: [{ key: "count", label: "Times" }],
    while: [
      { key: "condition", label: "Condition", hint: "JavaScript" },
      { key: "maxIterations", label: "At most", placeholder: "1000" },
    ],
    if: [{ key: "condition", label: "Condition", hint: "JavaScript" }],
    forEach: [{ key: "as", label: "Variable" }],
    csv: [
      { key: "file", label: "File" },
      { key: "delimiter", label: "Delimiter", placeholder: "," },
      { key: "sharing", label: "Sharing", options: ["shared", "perUser"] },
      { key: "onEnd", label: "At the end", options: ["recycle", "stopUser"] },
    ],
    flow: [{ key: "name", label: "Name" }],
    workload: [
      { key: "name", label: "Name" },
      { key: "flow", label: "Flow" },
      { key: "users", label: "Users" },
      { key: "rampUp", label: "Ramp-up", placeholder: "1m" },
      { key: "duration", label: "Duration", placeholder: "10m" },
      { key: "iterations", label: "Iterations" },
      { key: "rate", label: "Arrival rate", placeholder: "6/min", hint: "open model" },
      { key: "arrivals", label: "Arrivals", options: ["even", "random"] },
      { key: "maxUsers", label: "Most users", hint: "open model" },
      { key: "profile", label: "Profile" },
      { key: "onError", label: "On error", options: ["continue", "nextIteration", "stopUser", "stopTest"] },
      { key: "newUserEachIteration", label: "New user each iteration", options: ["true", "false"] },
    ],
    scenario: [{ key: "enabled", label: "Enabled", options: ["true", "false"] }],
  };

  const METHODS = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];
  const CHECKS = ["status", "contains", "notContains", "regex", "jsonpath", "equals", "maxDuration", "maxSize"];
  const SOURCES = ["regex", "jsonpath", "header", "css"];

  const segments = (path: string[]): Key[] => path.map((s) => (/^\d+$/.test(s) ? Number(s) : s));

  const doc = $derived(parseDocument(text));
  const base = $derived(node ? segments(node.path) : []);
  const fields = $derived(node ? (forms[node.kind] ?? []) : []);
  const target = $derived(node ? doc.getIn(base, true) : undefined);
  // A step written as plain text (`- think: 2s`, `- include: file`) has a single value.
  const scalar = $derived(isScalar(target));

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
        'request:method': 'GET', 'parallel:maxConcurrency': 6, 'while:maxIterations': 1000,
        'csv:delimiter': ',', 'csv:sharing': 'shared',
        'defaults:http.connectTimeout': '10s', 'defaults:http.responseTimeout': '60s',
        'defaults:http.followRedirects': true, 'defaults:http.keepAlive': true,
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
      <section>
        <h4>Checks <button class="ghost add" onclick={() => addItem({ status: 200 }, "assert")}>+ Add</button></h4>
        {#each { length: count("assert") } as _, i (i)}
          {#each entries("assert", i) as [key, value] (key)}
            <div class="pair check">
              <select value={key} onchange={(e) => rename(key, e.currentTarget.value, "assert", i)}>
                {#each CHECKS as check}<option value={check}>{check}</option>{/each}
              </select>
              <input class="mono" value={Array.isArray(value) ? value.join(", ") : show(value)} onchange={(e) => edit((next) => next.setIn([...base, "assert", i, key], typed(e.currentTarget.value)))} />
              <button class="ghost" title="Remove" onclick={() => remove("assert", i)}>✕</button>
            </div>
          {/each}
        {/each}
        {#if count("assert") === 0}<small class="dim">Without checks, a status of 400 or higher fails the request.</small>{/if}
      </section>

      </div>
      <div class="tab-panel" role="tabpanel" id="request-panel-Extractors" aria-labelledby="request-tab-Extractors" hidden={requestTab !== "Extractors"}>
      <section>
        <h4>Extract into variables <button class="ghost add" onclick={() => addEntry("variable", { regex: "" }, "extract")}>+ Add</button></h4>
        {#each entries("extract") as [name, spec] (name)}
          {@const source = SOURCES.find((s) => spec && typeof spec === "object" && s in spec) ?? "regex"}
          <div class="pair extract">
            <input value={name} placeholder="variable" onchange={(e) => rename(name, e.currentTarget.value, "extract")} />
            <select value={source} onchange={(e) => rename(source, e.currentTarget.value, "extract", name)}>
              {#each SOURCES as s}<option value={s}>{s}</option>{/each}
            </select>
            <input class="mono" value={show((spec as Record<string, unknown>)?.[source])} placeholder="expression" onchange={(e) => edit((next) => next.setIn([...base, "extract", name, source], e.currentTarget.value))} />
            <select value={show((spec as Record<string, unknown>)?.match) || "first"} title="Which match" onchange={(e) => set(e.currentTarget.value === "first" ? "" : e.currentTarget.value, "extract", name, "match")}>
              <option value="first">first</option><option value="random">random</option><option value="all">all</option>
            </select>
            <button class="ghost" title="Remove" onclick={() => remove("extract", name)}>✕</button>
          </div>
          <div class="extract-options">
            {#if source === "regex"}<label>Input<select aria-label={`${name} extraction input`} value={show((spec as any)?.source)||"body"} onchange={e=>set(e.currentTarget.value,"extract",name,"source")}><option value="body">Response body</option><option value="responseHeaders">Response headers</option></select></label>{/if}
            {#if source === "regex" || source === "css"}<label>{source==="css"?"Attribute (empty = text)":"Capture group"}<input aria-label={`${name} extraction group`} value={show((spec as any)?.group)} onchange={e=>set(e.currentTarget.value,"extract",name,"group")}/></label>{/if}
            <label>Default (empty = fail if missing)<input aria-label={`${name} extraction default`} value={show((spec as any)?.default)} onchange={e=>edit(next=>{if(e.currentTarget.value)next.setIn([...base,"extract",name,"default"],e.currentTarget.value);else next.deleteIn([...base,"extract",name,"default"]);})}/></label>
          </div>
        {/each}
      </section>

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
      <section>
        <h4>Connection and response settings</h4>
        <label><span>Character set</span><input value={show(get("encoding"))} placeholder="UTF-8" onchange={(e) => set(e.currentTarget.value, "encoding")} /><small class="dim">for the body and form fields, for example ISO-8859-1</small></label>
        <label><span>Timeout</span><input value={show(get("timeout"))} placeholder="plan default" onchange={(e) => set(e.currentTarget.value, "timeout")} /></label>
        <label><span>Connect timeout</span><input value={show(get("connectTimeout"))} placeholder="plan default" onchange={(e) => set(e.currentTarget.value, "connectTimeout")} /></label>
        <label>
          <span>Keep-alive</span>
          <select value={show(get("keepAlive"))} onchange={(e) => set(e.currentTarget.value, "keepAlive")}>
            <option value="">plan default</option><option value="true">keep the connection</option><option value="false">close after this request</option>
          </select>
        </label>
        <label>
          <span>HTTP version</span>
          <select value={show(get("version"))} onchange={(e) => edit((next) => (e.currentTarget.value ? next.setIn([...base, "version"], e.currentTarget.value) : next.deleteIn([...base, "version"])))}>
            <option value="">plan default</option><option value="auto">auto</option><option value="1.1">HTTP/1.1</option><option value="2">HTTP/2</option><option value="3">HTTP/3</option>
          </select>
        </label>
        <label>
          <span>Redirects</span>
          <select value={show(get("followRedirects"))} onchange={(e) => set(e.currentTarget.value, "followRedirects")}>
            <option value="">plan default (follow)</option><option value="true">follow</option><option value="false">do not follow</option>
          </select>
        </label>
      </section>
      </div>
    {:else if node.kind === "headerProfile"}
      <HeaderTable {text} path={base} title={node.label} onEdit={onEdit}/>
    {:else if node.kind === "defaults"}
      <section class="first">
        <h4>Connections</h4>
        <label><span>Base URL</span><input class="mono" value={show(get("http", "baseUrl"))} placeholder={"${baseUrl} from the profile, or https://…"} onchange={(e) => set(e.currentTarget.value, "http", "baseUrl")} /></label>
        <label>
          <span>HTTP version</span>
          <select value={show(get("http", "version"))} onchange={(e) => edit((next) => (e.currentTarget.value ? next.setIn([...base, "http", "version"], e.currentTarget.value) : next.deleteIn([...base, "http", "version"])))}>
            <option value="">auto</option><option value="1.1">HTTP/1.1</option><option value="2">HTTP/2</option><option value="3">HTTP/3</option>
          </select>
        </label>
        <label><span>Connect timeout</span><input value={show(get("http", "connectTimeout"))} placeholder="10s" onchange={(e) => set(e.currentTarget.value, "http", "connectTimeout")} /></label>
        <label><span>Response timeout</span><input value={show(get("http", "responseTimeout"))} placeholder="60s" onchange={(e) => set(e.currentTarget.value, "http", "responseTimeout")} /></label>
        {#each [["keepAlive", "Keep-alive", "on"], ["followRedirects", "Follow redirects", "on"], ["cache", "Cache per user", "off"]] as [key, label, usual] (key)}
          <label>
            <span>{label}</span>
            <select value={show(get("http", key))} onchange={(e) => set(e.currentTarget.value, "http", key)}>
              <option value="">default ({usual})</option><option value="true">on</option><option value="false">off</option>
            </select>
          </label>
        {/each}
        <label><span>Source address</span><input class="mono" value={show(get("http", "sourceAddress"))} placeholder="local IP to send from" onchange={(e) => set(e.currentTarget.value, "http", "sourceAddress")} /></label>
      </section>
      <section>
        <h4>Proxy</h4>
        <label><span>Address</span><input class="mono" value={show(get("http", "proxy", "url"))} placeholder="http://proxy.example.com:3128" onchange={(e) => set(e.currentTarget.value, "http", "proxy", "url")} /></label>
        <label><span>User name</span><input value={show(get("http", "proxy", "username"))} onchange={(e) => set(e.currentTarget.value, "http", "proxy", "username")} /></label>
        <label><span>Password</span><input type="password" value={show(get("http", "proxy", "password"))} onchange={(e) => set(e.currentTarget.value, "http", "proxy", "password")} /></label>
        <label>
          <span>Not for hosts</span>
          <input class="mono" value={((get("http", "proxy", "exclude") as string[] | undefined) ?? []).join(", ")} placeholder="localhost, .internal" onchange={(e) => edit((next) => { const list = e.currentTarget.value.split(",").map((h) => h.trim()).filter(Boolean); if (list.length) next.setIn([...base, "http", "proxy", "exclude"], next.createNode(list)); else next.deleteIn([...base, "http", "proxy", "exclude"]); })} />
        </label>
      </section>
      {@render pairs("Fixed host addresses", ["http", "hosts"], "host.example.com", "host name")}
      <section>
        <h4>Authorization <button class="ghost add" onclick={() => addItem({ url: "https://", username: "", password: "" }, "http", "auth")}>+ Add</button></h4>
        {#each { length: count("http", "auth") } as _, i (i)}
          <div class="pair auth">
            <input class="mono" value={show(get("http", "auth", i, "url"))} placeholder="URL starts with" onchange={(e) => set(e.currentTarget.value, "http", "auth", i, "url")} />
            <input value={show(get("http", "auth", i, "username"))} placeholder="user name" onchange={(e) => edit((next) => next.setIn([...base, "http", "auth", i, "username"], e.currentTarget.value))} />
            <input type="password" value={show(get("http", "auth", i, "password"))} placeholder="password" onchange={(e) => edit((next) => next.setIn([...base, "http", "auth", i, "password"], e.currentTarget.value))} />
            <select value={show(get("http", "auth", i, "mechanism")) || "basic"} onchange={(e) => set(e.currentTarget.value === "basic" ? "" : e.currentTarget.value, "http", "auth", i, "mechanism")}>
              <option value="basic">Basic</option><option value="digest">Digest</option>
            </select>
            <button class="ghost" title="Remove" onclick={() => remove("http", "auth", i)}>✕</button>
          </div>
        {/each}
      </section>
      <section>
        <h4>Client certificate</h4>
        <label><span>Certificate (PEM)</span><input class="mono" value={show(get("http", "clientCertificate", "cert"))} placeholder="certs/client.pem" onchange={(e) => set(e.currentTarget.value, "http", "clientCertificate", "cert")} /></label>
        <label><span>Private key (PEM)</span><input class="mono" value={show(get("http", "clientCertificate", "key"))} placeholder="certs/client.key" onchange={(e) => set(e.currentTarget.value, "http", "clientCertificate", "key")} /></label>
      </section>
      <HeaderTable {text} path={[...base,"headers"]} title="Default headers" onEdit={onEdit}/>
      <HeaderGroups {text} onEdit={onEdit}/>
      <section>
        <h4>Cookies</h4>
        <label>
          <span>Cookies</span>
          <select value={show(get("cookies", "enabled"))} onchange={(e) => set(e.currentTarget.value, "cookies", "enabled")}>
            <option value="">kept per user (default)</option><option value="true">kept per user</option><option value="false">ignored</option>
          </select>
        </label>
      </section>
    {:else if node.kind === "script"}
      <ScriptEditor {text} path={base} {api} {planPath} {onEdit}/>
    {:else if node.kind === "transaction"}
      <label><span>Name</span><input value={show(get("name"))} onchange={e=>set(e.currentTarget.value,"name")}/></label>
      <DelayEditor {text} path={[...base,"delay"]} label="Transaction delay" optional {onEdit}/>
      <DelayEditor {text} path={[...base,"pacing"]} label="Transaction pacing" optional {onEdit}/>
      <small class="dim">Delay precedes timing. Pacing sets the minimum full cycle duration, including delay and execution.</small>
    {:else if node.kind === "think"}
      <DelayEditor {text} path={base} label="Think time" {onEdit}/>
    {:else if scalar}
      <label><span>Value</span><input value={show((target as { value: unknown }).value)} onchange={(e) => set(e.currentTarget.value)} /></label>
    {:else if fields.length}
      {#each fields as field (field.key)}
        <label>
          <span>{field.label}</span>
          {#if field.options}
            <select value={show(get(field.key))} onchange={(e) => set(e.currentTarget.value, field.key)}>
              <option value="">–</option>
              {#each field.options as option}<option value={option}>{option}</option>{/each}
            </select>
          {:else}
            <input value={show(get(field.key))} placeholder={field.placeholder ?? ""} onchange={(e) => set(e.currentTarget.value, field.key)} />
          {/if}
          {#if field.hint}<small class="dim">{field.hint}</small>{/if}
        </label>
      {/each}
    {:else}
      <p class="dim">This item has no form yet; edit it in YAML.</p>
    {/if}
  {/if}
</div>

<style>
  .extract-options{display:flex;flex-wrap:wrap;gap:10px;margin-bottom:18px}.extract-options label{display:flex;flex-direction:column;gap:4px;font-size:11px}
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
    grid-template-columns: 140px 1fr;
    align-items: center;
    gap: 2px 10px;
    margin-bottom: 8px;
  }

  label > span {
    color: var(--dim);
  }

  label small {
    grid-column: 2;
    font-size: 11px;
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

  .pair.check {
    grid-template-columns: 150px 1fr 28px;
  }

  .pair.extract {
    grid-template-columns: minmax(110px, 0.5fr) 100px 1fr 90px 28px;
  }

  .pair.upload {
    grid-template-columns: minmax(100px, 0.5fr) 1fr minmax(120px, 0.7fr) minmax(120px, 0.7fr) 28px;
  }

  .inline {
    margin-top: 8px;
  }

  .pair.auth {
    grid-template-columns: 1.3fr 0.7fr 0.7fr 90px 28px;
  }

  section.first {
    margin-top: 0;
    border-top: none;
    padding-top: 0;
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

  .request-tabs { display: flex; gap: 3px; border-bottom: 1px solid var(--line); margin: 18px -4px 0; overflow-x: auto; }
  .request-tabs button { border: 0; border-radius: 5px 5px 0 0; padding: 9px 12px; background: transparent; color: var(--dim); border-bottom: 2px solid transparent; }
  .request-tabs button.active { color: var(--accent); background: var(--raised); border-bottom-color: var(--accent); }
  .badge { background: var(--select); border-radius: 10px; padding: 0 5px; font-size: 10px; }
  .tab-panel { padding: 10px 0; }
  .tab-panel > section:first-child { border: 0; margin-top: 0; }
  .empty-hint { color: var(--dim); font-size: 12px; padding: 16px; border: 1px dashed var(--line); border-radius: 6px; }
  .script-heading { display: flex; justify-content: space-between; margin: 8px 0; }
  @container (max-width: 650px) {
    .pair.extract, .pair.upload, .pair.auth { grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); padding: 8px; border: 1px solid var(--line); border-radius: 6px; }
    label { grid-template-columns: 110px minmax(0, 1fr); }
    .pair { grid-template-columns: minmax(0, .7fr) minmax(0, 1fr) 28px; }
  }
</style>
