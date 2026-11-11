<script lang="ts">
  // UI-mode: edit the selected item with a form. Every change is written into the YAML text
  // through the document model, so comments and layout elsewhere stay as they are.
  import { parseDocument, isMap, isScalar, isSeq, type Document } from "yaml";
  import type { OutlineNode } from "./backend";

  let { node, text, onEdit }: { node: OutlineNode | null; text: string; onEdit: (text: string) => void } = $props();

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
  const SOURCES = ["regex", "jsonpath", "header", "css", "xpath"];

  const segments = (path: string[]): Key[] => path.map((s) => (/^\d+$/.test(s) ? Number(s) : s));

  const doc = $derived(parseDocument(text));
  const base = $derived(node ? segments(node.path) : []);
  const fields = $derived(node ? (forms[node.kind] ?? []) : []);
  const target = $derived(node ? doc.getIn(base, true) : undefined);
  // A step written as plain text (`- think: 2s`, `- include: file`) has a single value.
  const scalar = $derived(isScalar(target));
  const headerProfiles = $derived.by(() => {
    const found = doc.get("headerProfiles", true);
    return isMap(found) ? found.items.map((p) => String((p.key as { value: unknown }).value)) : [];
  });

  let jsonError = $state("");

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
      if (raw.trim() === "" && more.length) next.deleteIn([...base, ...more]);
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

  function toggleProfile(name: string, on: boolean) {
    const current = (get("useHeaders") as string[] | undefined) ?? [];
    const next = on ? [...current, name] : current.filter((p) => p !== name);
    edit((d) => (next.length ? d.setIn([...base, "useHeaders"], d.createNode(next)) : d.deleteIn([...base, "useHeaders"])));
  }

  const target_kind = $derived(get("url") !== undefined ? "url" : "path");
</script>

{#snippet pairs(title: string, at: Key[], newKey: string, keyHint: string)}
  <section>
    <h4>{title} <button class="ghost add" onclick={() => addEntry(newKey, "", ...at)}>+ Add</button></h4>
    {#each entries(...at) as [key, value] (key)}
      <div class="pair">
        <input value={key} placeholder={keyHint} onchange={(e) => rename(key, e.currentTarget.value, ...at)} />
        <input value={show(value)} placeholder="value" onchange={(e) => edit((next) => next.setIn([...base, ...at, key], typed(e.currentTarget.value)))} />
        <button class="ghost" title="Remove" onclick={() => remove(...at, key)}>✕</button>
      </div>
    {/each}
  </section>
{/snippet}

<div class="inspector">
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

      {@render pairs("Query parameters", ["query"], "name", "name")}
      {@render pairs("Headers", ["headers"], "X-Header", "name")}
      {#if headerProfiles.length}
        <div class="chips">
          <span class="dim">Header profiles</span>
          {#each headerProfiles as profile (profile)}
            {@const on = ((get("useHeaders") as string[] | undefined) ?? []).includes(profile)}
            <label class="chip" class:on><input type="checkbox" checked={on} onchange={(e) => toggleProfile(profile, e.currentTarget.checked)} />{profile}</label>
          {/each}
        </div>
      {/if}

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
        {/each}
      </section>

      <section>
        <h4>Options</h4>
        <label><span>Character set</span><input value={show(get("encoding"))} placeholder="UTF-8" onchange={(e) => set(e.currentTarget.value, "encoding")} /><small class="dim">for the body and form fields, for example ISO-8859-1</small></label>
        <label><span>Timeout</span><input value={show(get("timeout"))} placeholder="plan default" onchange={(e) => set(e.currentTarget.value, "timeout")} /></label>
        <label>
          <span>Redirects</span>
          <select value={show(get("followRedirects"))} onchange={(e) => set(e.currentTarget.value, "followRedirects")}>
            <option value="">plan default (follow)</option><option value="true">follow</option><option value="false">do not follow</option>
          </select>
        </label>
      </section>
      {#if count("before") + count("after") > 0}<p class="dim note">This request has {count("before")} script(s) before and {count("after")} after; edit them in YAML.</p>{/if}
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
  .inspector {
    padding: 12px 16px 24px;
    overflow: auto;
    height: 100%;
    user-select: text;
    max-width: 980px;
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

  .chips {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 2px;
    flex-wrap: wrap;
  }

  .chip {
    display: inline-flex;
    grid-template-columns: none;
    gap: 5px;
    margin: 0;
    border: 1px solid var(--line);
    border-radius: 999px;
    padding: 1px 10px 1px 6px;
  }

  .chip.on {
    background: var(--select);
  }

  .bad {
    color: var(--bad);
  }

  .note {
    margin-top: 14px;
    font-size: 12px;
  }
</style>
