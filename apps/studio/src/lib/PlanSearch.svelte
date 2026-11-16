<script lang="ts">
  // Search / Replace: finds text in every file of the plan or project, lists the matches by
  // flow (or other top-level item) and element, previews the replacement on the matching line,
  // and replaces one match, the checked ones or all. A side panel, so the plan stays in view
  // while jumping from match to match. Flagging elements is a separate tool (FlagPanel).
  import { untrack } from "svelte";
  import type { OutlineNode } from "./backend";
  import Dropdown from "./Dropdown.svelte";
  import { showRecordingIds } from "./yaml-rec";
  import { searchFiles,groupHits, hitLine, hitFileLine, replaceInFiles, removeInFiles, cleanupEmptyControllers, searchAreas, areaLabels, pathKey, type SearchOptions, type SearchHit, type PlanFile } from "./search-plan";

  let { nodes, selected, activeFile, project, revision, loadFiles, onEditFiles, onGo, onClose }: {
    nodes: OutlineNode[]; selected: OutlineNode | null; activeFile: string; project: boolean; revision: number;
    loadFiles: () => Promise<PlanFile[]>;
    onEditFiles: (changes: Record<string, string>) => Promise<void> | void;
    onGo: (hit: SearchHit, line: number) => void;
    onClose: () => void;
  } = $props();

  let query = $state(""), replacement = $state(""), showReplace = $state(true);
  let regex = $state(false), caseSensitive = $state(false), wholeWord = $state(false);
  let areas = $state<string[]>([]), rowField = $state<"both" | "names" | "values">("both"), scope = $state("all");
  let hits = $state<SearchHit[]>([]), errors = $state<string[]>([]), error = $state(""), status = $state("");
  let searched = $state<PlanFile[]>([]), options = $state<SearchOptions | null>(null);
  let unchecked = $state<string[]>([]), collapsed = $state<string[]>([]);
  // The match last gone to, by id: a search again (the plan changed, or going to the match
  // selected its element) keeps it, so the next match is the one after it.
  let activeId = $state<string | null>(null);
  let undo = $state<{ before: Record<string, string>; after: Record<string, string>; label: string } | null>(null);
  let busy = $state(false);
  let findInput = $state<HTMLInputElement>();

  const hitId = (hit: SearchHit) => `${hit.file}|${pathKey(hit.path)}|${hit.key ? "k" : "v"}`;
  const groups = $derived(groupHits(hits, nodes));
  const ordered = $derived(groups.flatMap((g) => g.elements.flatMap((e) => e.hits)));
  const chosen = $derived(ordered.filter((h) => !unchecked.includes(hitId(h))));
  const fileCount = $derived(new Set(hits.map((h) => h.file)).size);
  const plural = (n: number, word: string, many = `${word}s`) => `${n} ${n === 1 ? word : many}`;
  const summary = $derived(!query ? "Type to search" : error ? "" : !hits.length ? "No matches"
    : `${plural(hits.length, "match", "matches")} in ${plural(groups.reduce((n, g) => n + g.elements.length, 0), "element")}${project ? `, ${plural(fileCount, "file")}` : ""}`);
  // The replacement shows on each line once there is one to show.
  const previewing = $derived(showReplace && replacement !== "");
  const active = $derived(activeId === null ? -1 : ordered.findIndex((h) => hitId(h) === activeId));
  const keyOf = (node: OutlineNode) => `${node.file ?? ""}|${pathKey(node.path)}`;
  // The element "Selected flow" and "Selected element" search in: the selection, but not one
  // this panel made by going to a match (that would narrow the scope to the match's element).
  let navigated: string | null = null;
  let scopeNode = $state.raw<OutlineNode | null>(untrack(() => selected));
  $effect(() => {
    const node = selected, key = node ? keyOf(node) : null;
    untrack(() => {
      if (key !== null && key === navigated) return;
      navigated = null;
      if ((scopeNode ? keyOf(scopeNode) : null) !== key) scopeNode = node;
    });
  });
  const flowOf = (node: OutlineNode | null) => {
    if (!node) return null;
    if (node.file && project) return nodes.some((n) => n.file === node.file && n.path.length === 0 && n.kind === "flow") ? { file: node.file, path: [] as string[] } : null;
    return node.path[0] === "flows" ? { file: node.file ?? "", path: node.path.slice(0, 2) } : null;
  };
  const scopes = $derived([
    { value: "all", label: project ? "Whole project" : "Whole plan" },
    ...(project ? [{ value: "file", label: "File in the editor", hint: activeFile || "breaktest.yaml" }] : []),
    { value: "flow", label: "Selected flow", disabled: !flowOf(scopeNode) },
    { value: "selected", label: "Selected element and inside it", hint: scopeNode?.label, disabled: !scopeNode },
  ]);

  function currentOptions(): { options: SearchOptions; file: string | null } {
    const base: SearchOptions = { query, regex, caseSensitive, wholeWord, scope: [], areas, rowField, types: [], byType: false, hideRecordingIds: !showRecordingIds() };
    if (scope === "file") return { options: base, file: activeFile };
    if (scope === "flow") { const flow = flowOf(scopeNode); if (flow) return { options: { ...base, scope: flow.path }, file: flow.file }; }
    if (scope === "selected" && scopeNode) return { options: { ...base, scope: scopeNode.path }, file: scopeNode.file ?? "" };
    return { options: base, file: null };
  }

  let round = 0;
  async function search() {
    const mine = ++round;
    if (!query) { hits = []; errors = []; error = ""; status = ""; options = null; return; }
    const { options: opts, file } = currentOptions();
    try {
      const files = await loadFiles();
      if (mine !== round) return;
      const result = searchFiles(files, nodes, opts, file);
      searched = files; options = opts; hits = result.hits; errors = result.errors; error = "";
    } catch (e) {
      if (mine !== round) return;
      hits = []; options = null; error = e instanceof Error ? e.message : String(e);
    }
  }
  // What the scope searches in: the selection or the file in the editor only when the scope
  // depends on it.
  const scopeKey = $derived(scope === "flow" ? JSON.stringify(flowOf(scopeNode)) : scope === "selected" ? (scopeNode ? keyOf(scopeNode) : "") : scope === "file" ? activeFile : "");
  // Searches as the criteria change, and again when the plan changes.
  $effect(() => {
    [query, regex, caseSensitive, wholeWord, areas.length, ...areas, rowField, scope, revision, scopeKey];
    const timer = setTimeout(search, 150);
    return () => clearTimeout(timer);
  });

  /** The files as they are now must still be what was searched; otherwise search again. */
  async function fresh(files: string[]): Promise<PlanFile[] | null> {
    const now = await loadFiles();
    const changed = files.some((f) => now.find((n) => n.file === f)?.text !== searched.find((s) => s.file === f)?.text);
    if (changed) { error = "The plan changed since the search; the matches are updated, try again."; await search(); return null; }
    return now;
  }
  async function apply(label: string, edit: (files: PlanFile[]) => Record<string, string>, files: string[]) {
    if (busy) return;
    busy = true;
    try {
      const now = await fresh(files);
      if (!now) return;
      const changes = edit(now);
      if (!Object.keys(changes).length) { status = "Nothing changed"; return; }
      const before = Object.fromEntries(Object.keys(changes).map((f) => [f, now.find((n) => n.file === f)!.text]));
      await onEditFiles(changes);
      undo = { before, after: changes, label };
      const count = Object.keys(changes).length;
      status = `${label} in ${count} file${count === 1 ? "" : "s"}. Undo is available.`;
      error = "";
      await search();
    } catch (e) { error = e instanceof Error ? e.message : String(e); }
    finally { busy = false; }
  }
  const replace = (selection: SearchHit[], label: string) => options && apply(label, (files) => replaceInFiles(files, selection, options!, replacement), [...new Set(selection.map((h) => h.file))]);
  const remove = (rows: boolean) => apply(rows ? "Removed rows" : "Removed elements", (files) => removeInFiles(files, rows ? chosen.filter((h) => h.row) : chosen, rows), [...new Set(chosen.map((h) => h.file))]);
  async function cleanup() {
    const files = await loadFiles();
    searched = files;
    await apply("Removed empty controllers", (now) => Object.fromEntries(now.filter((f) => /\.ya?ml$/i.test(f.file) || f.file === "").map((f) => [f.file, cleanupEmptyControllers(f.text)]).filter(([f, t]) => t !== now.find((n) => n.file === f)!.text)), files.map((f) => f.file));
  }
  async function undoLast() {
    if (!undo) return;
    const now = await loadFiles();
    if (Object.entries(undo.after).some(([f, t]) => now.find((n) => n.file === f)?.text !== t)) { error = "The plan changed after the replacement; use undo in the editor instead."; return; }
    await onEditFiles(undo.before);
    status = `${undo.label}: undone`; undo = null;
  }

  function go(hit: SearchHit) {
    activeId = hitId(hit);
    navigated = `${hit.file}|${pathKey(hit.owner.path)}`;
    const { offset } = hitLine(hit.value, options ?? currentOptions().options);
    onGo(hit, hitFileLine(hit, offset));
  }
  function step(delta: number) {
    if (!ordered.length) return;
    const next = ordered[(active + delta + ordered.length) % ordered.length];
    go(next);
    document.querySelector(`[data-hit="${CSS.escape(hitId(next))}"]`)?.scrollIntoView({ block: "nearest" });
  }
  const toggle = (list: string[], item: string) => list.includes(item) ? list.filter((x) => x !== item) : [...list, item];

  function panel(node: HTMLElement) {
    findInput?.focus();
    findInput?.select();
    const keydown = (event: KeyboardEvent) => { if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); onClose(); } };
    node.addEventListener("keydown", keydown);
    return { destroy() { node.removeEventListener("keydown", keydown); } };
  }
  const icons: Record<string, string> = { request: "→", transaction: "▣", flow: "◉", test: "◎", profile: "●", headerProfile: "≡", fragment: "◈", script: "ƒ", set: "=", think: "…", csv: "▤" };
</script>

<div class="search-panel" use:panel role="dialog" tabindex="-1" aria-label="Search and replace">
  <header>
    <strong>Search / Replace</strong>
    <span class="dim">{project ? "all files of the project" : "the plan"}</span>
    <button class="ghost close" aria-label="Close search" title="Close (Escape)" onclick={onClose}>✕</button>
  </header>

  <div class="fields">
    <button class="ghost expand" aria-label={showReplace ? "Hide replace" : "Show replace"} aria-expanded={showReplace} onclick={() => (showReplace = !showReplace)}>{showReplace ? "▾" : "▸"}</button>
    <div class="inputs">
      <div class="find">
        <input bind:this={findInput} aria-label="Find" placeholder="Find" bind:value={query} spellcheck="false"
          onkeydown={(e) => { if (e.key === "Enter") { e.preventDefault(); step(e.shiftKey ? -1 : 1); } }} />
        <span class="toggles">
          <button class="toggle" aria-pressed={caseSensitive} title="Match case" onclick={() => (caseSensitive = !caseSensitive)}>Aa</button>
          <button class="toggle word" aria-pressed={wholeWord} title="Whole word" onclick={() => (wholeWord = !wholeWord)}>ab</button>
          <button class="toggle" aria-pressed={regex} title="Regular expression ($1 in the replacement is the first group)" onclick={() => (regex = !regex)}>.*</button>
        </span>
      </div>
      {#if showReplace}
        <div class="find">
          <input aria-label="Replace with" placeholder="Replace with" bind:value={replacement} spellcheck="false"
            onkeydown={(e) => { if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) { e.preventDefault(); replace(ordered, "Replaced all"); } }} />
        </div>
      {/if}
    </div>
  </div>

  <div class="filters" role="group" aria-label="Look in">
    {#each searchAreas as area}<button class="chip" aria-pressed={areas.includes(area)} onclick={() => (areas = toggle(areas, area))}>{areaLabels[area]}</button>{/each}
    {#if areas.length}<button class="ghost reset" onclick={() => (areas = [])}>All fields</button>{/if}
  </div>
  <div class="row">
    <label>Scope <Dropdown aria-label="Scope" bind:value={scope} unset={scope === "all"} options={scopes} /></label>
    {#if !areas.length || areas.includes("headers") || areas.includes("parameters")}
      <label>Header / parameter rows <Dropdown aria-label="Header and parameter rows" bind:value={rowField} unset={rowField === "both"} options={[{ value: "both", label: "Names and values" }, { value: "names", label: "Names only" }, { value: "values", label: "Values only" }]} /></label>
    {/if}
  </div>

  <div class="summary">
    <span class="dim" aria-live="polite">{summary}</span>
    <span class="nav">
      <button class="ghost" disabled={!hits.length} aria-label="Previous match" title="Previous match (Shift+Enter)" onclick={() => step(-1)}>↑</button>
      <button class="ghost" disabled={!hits.length} aria-label="Next match" title="Next match (Enter)" onclick={() => step(1)}>↓</button>
    </span>
  </div>
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#each errors as problem}<p class="error">{problem}</p>{/each}

  <div class="results">
    {#each groups as group (group.key)}
      {@const open = !collapsed.includes(group.key)}
      <div class="group">
        <button class="group-head ghost" aria-expanded={open} onclick={() => (collapsed = toggle(collapsed, group.key))}>
          <span class="caret">{open ? "▾" : "▸"}</span><span class="icon">{icons[group.kind] ?? "·"}</span><span class="label">{group.label}</span>
          {#if group.file}<span class="dim file">{group.file}</span>{/if}<span class="count">{group.count}</span>
        </button>
        {#if open}
          {#each group.elements as element (element.key)}
            {#if element.key !== group.key}
              <button class="element ghost" onclick={() => go(element.hits[0])} title="Go to {element.owner.label}"><span class="icon">{icons[element.owner.kind] ?? "·"}</span><span class="label">{element.owner.label}</span><span class="dim">{element.owner.kind}</span></button>
            {/if}
            {#each element.hits as hit (hitId(hit))}
              {@const line = hitLine(hit.value, options!, previewing ? replacement : null)}
              <div class="hit" class:active={hitId(hit) === activeId} data-hit={hitId(hit)}>
                <input type="checkbox" aria-label="Include this match" checked={!unchecked.includes(hitId(hit))} onchange={() => (unchecked = toggle(unchecked, hitId(hit)))} />
                <button class="ghost text" onclick={() => go(hit)} title={`${areaLabels[hit.area]}${hit.key ? " name" : ""} · ${hit.path.join(" / ")} · line ${hitFileLine(hit, line.offset)}`}>
                  <span class="where">{hit.key ? (hit.area === "headers" ? "header name" : "name") : hit.path.at(-1)}</span>
                  <code>{#each line.parts as part}{#if part.kind === "match"}<mark class:old={previewing}>{part.text}</mark>{:else if part.kind === "insert"}<ins>{part.text}</ins>{:else}{part.text}{/if}{/each}</code>
                  {#if line.more}<span class="more">+{line.more}</span>{/if}
                </button>
                {#if showReplace}<button class="ghost one" disabled={busy} title="Replace this match" aria-label="Replace this match" onclick={() => replace([hit], "Replaced one match")}>↵</button>{/if}
              </div>
            {/each}
          {/each}
        {/if}
      </div>
    {/each}
  </div>

  <footer>
    {#if showReplace}
      <div class="actions">
        <button disabled={busy || !chosen.length || chosen.length === hits.length} onclick={() => replace(chosen, "Replaced the checked matches")}>Replace checked ({chosen.length})</button>
        <button class="primary" disabled={busy || !hits.length} onclick={() => replace(ordered, "Replaced all")}>Replace all</button>
        {#if undo}<button class="ghost" onclick={undoLast}>Undo</button>{/if}
      </div>
    {/if}
    {#if status}<p class="dim status">{status}</p>{/if}
    <details>
      <summary>More actions</summary>
      <div class="actions">
        <button disabled={busy || !chosen.some((h) => h.row)} onclick={() => remove(true)} title="Removes the header or parameter rows of the checked matches">Remove checked rows</button>
        <button disabled={busy || !chosen.length} onclick={() => remove(false)} title="Removes the elements that hold the checked matches">Remove checked elements</button>
        <button disabled={busy} onclick={cleanup}>Clean up empty controllers</button>
      </div>
      <p class="dim note">Includes are searched as references. Replace writes into the editor's buffers; save to keep it.</p>
    </details>
  </footer>
</div>

<style>
  .search-panel { position: fixed; top: 86px; right: 12px; bottom: 36px; z-index: 150; width: min(520px, calc(100vw - 24px)); display: flex; flex-direction: column; gap: 8px; padding: 10px 12px; background: var(--panel); border: 1px solid var(--line); border-radius: 10px; box-shadow: 0 12px 40px #0007; }
  header { display: flex; align-items: baseline; gap: 8px; }
  header .dim { font-size: 11px; }
  .close { margin-left: auto; padding: 2px 6px; }
  .fields { display: flex; gap: 4px; align-items: flex-start; }
  .expand { padding: 4px 2px; width: 18px; justify-content: center; }
  .inputs { flex: 1; display: flex; flex-direction: column; gap: 4px; min-width: 0; }
  .find { position: relative; display: flex; }
  .find input { flex: 1; padding-right: 92px; font-family: var(--mono); font-size: 12px; }
  .toggles { position: absolute; right: 3px; top: 50%; transform: translateY(-50%); display: flex; gap: 2px; }
  .toggle { padding: 1px 5px; font: 11px var(--mono); border-color: transparent; background: transparent; color: var(--dim); }
  .toggle.word { text-decoration: underline; }
  .toggle[aria-pressed="true"] { background: var(--select); border-color: var(--accent); color: var(--text); }
  .filters { display: flex; flex-wrap: wrap; gap: 4px; }
  .chip { font-size: 11px; padding: 1px 8px; border-radius: 10px; color: var(--dim); }
  .chip[aria-pressed="true"] { background: var(--select); border-color: var(--accent); color: var(--text); }
  .reset { font-size: 11px; padding: 1px 6px; color: var(--accent); }
  .row { display: flex; flex-wrap: wrap; gap: 6px 14px; font-size: 12px; color: var(--dim); }
  .row label { display: flex; align-items: center; gap: 6px; }
  .row :global(.dropdown) { font-size: 12px; padding-top: 3px; padding-bottom: 3px; color: var(--text); }
  .summary { display: flex; align-items: center; font-size: 12px; border-top: 1px solid var(--line); padding-top: 6px; }
  .nav { margin-left: auto; display: flex; gap: 2px; }
  .nav button { padding: 1px 7px; }
  .results { flex: 1; overflow: auto; min-height: 80px; margin: 0 -6px; font-size: 12px; }
  .group-head, .element { width: 100%; justify-content: flex-start; gap: 6px; padding: 3px 6px; border-radius: 4px; }
  .group-head { font-weight: 600; }
  .group-head .file { font-weight: 400; font-size: 11px; overflow: hidden; text-overflow: ellipsis; }
  .caret { width: 10px; color: var(--dim); }
  .icon { width: 14px; text-align: center; color: var(--dim); flex: none; }
  .label { overflow: hidden; text-overflow: ellipsis; }
  .count { margin-left: auto; font-size: 10px; font-weight: 400; color: var(--dim); background: var(--raised); border-radius: 8px; padding: 0 6px; }
  .element { padding-left: 22px; }
  .element .dim { font-size: 10px; }
  .hit { display: flex; align-items: center; gap: 4px; padding-left: 38px; border-radius: 4px; }
  .hit:hover, .hit.active { background: var(--raised); }
  .hit.active { box-shadow: inset 2px 0 var(--accent); }
  .hit input { flex: none; margin: 0; }
  .hit .text { flex: 1; min-width: 0; justify-content: flex-start; gap: 8px; padding: 2px 4px; overflow: hidden; }
  .where { flex: none; color: var(--dim); font-size: 10px; max-width: 90px; overflow: hidden; text-overflow: ellipsis; }
  code { font: 11.5px var(--mono); white-space: pre; overflow: hidden; text-overflow: ellipsis; min-width: 0; }
  mark { background: color-mix(in srgb, var(--warn) 35%, transparent); color: inherit; border-radius: 2px; }
  mark.old { background: color-mix(in srgb, var(--bad) 25%, transparent); text-decoration: line-through; }
  ins { background: color-mix(in srgb, var(--ok) 28%, transparent); text-decoration: none; border-radius: 2px; }
  .more { flex: none; font-size: 10px; color: var(--dim); }
  .one { flex: none; padding: 0 6px; visibility: hidden; }
  .hit:hover .one, .hit.active .one, .one:focus-visible { visibility: visible; }
  footer { border-top: 1px solid var(--line); padding-top: 8px; display: flex; flex-direction: column; gap: 6px; }
  .actions { display: flex; flex-wrap: wrap; gap: 6px; }
  details summary { cursor: pointer; font-size: 12px; color: var(--dim); }
  details .actions { margin-top: 6px; }
  p { margin: 0; font-size: 12px; }
  .error { color: var(--bad); }
  .note, .status { font-size: 11px; }
</style>
