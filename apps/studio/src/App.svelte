<script lang="ts">
  import { onMount } from "svelte";
  import { backend, isPreview, type Backend, type Checked, type OutlineNode, type Sample, type Summary, type Tick } from "./lib/backend";
  import Editor from "./lib/Editor.svelte";
  import Outline from "./lib/Outline.svelte";
  import Inspector from "./lib/Inspector.svelte";
  import Results from "./lib/Results.svelte";
  import Palette, { type Command } from "./lib/Palette.svelte";

  let api: Backend | undefined;
  let editor = $state<Editor>();

  // The plan: the YAML text is the single source of truth for both views.
  let path = $state<string | null>(null);
  let text = $state("");
  let savedText = $state("");
  let checked = $state<Checked>({ name: null, diagnostics: [], outline: [], scenarios: [] });
  let view = $state<"yaml" | "ui">("yaml");
  let selected = $state<OutlineNode | null>(null);
  let message = $state("");

  // The run in the dock.
  let runMode = $state<"validate" | "run" | null>(null);
  let running = $state(false);
  let samples = $state<(Sample | { flow: string })[]>([]);
  let ticks = $state<Tick[]>([]);
  let summary = $state<Summary | null>(null);
  let logs = $state<string[]>([]);
  let exitCode = $state<number | null | undefined>(undefined);
  let scenario = $state<string | null>(null);

  let palette = $state(false);
  let help = $state(false);

  const dirty = $derived(text !== savedText);
  const errors = $derived(checked.diagnostics.filter((d) => d.severity === "error"));
  const warnings = $derived(checked.diagnostics.filter((d) => d.severity === "warning"));
  const fileName = $derived(path?.split(/[\\/]/).pop() ?? "");
  const mod = navigator.platform.includes("Mac") ? "⌘" : "Ctrl+";

  function findNode(nodes: OutlineNode[], key: string): OutlineNode | null {
    for (const node of nodes) {
      if (node.path.join("/") === key) return node;
      const inside = findNode(node.children, key);
      if (inside) return inside;
    }
    return null;
  }

  function flatten(nodes: OutlineNode[], trail = ""): { node: OutlineNode; trail: string }[] {
    return nodes.flatMap((node) => [{ node, trail }, ...flatten(node.children, trail ? `${trail} › ${node.label}` : node.label)]);
  }

  let checkTimer: ReturnType<typeof setTimeout> | undefined;
  let checkRound = 0;
  function changed(next: string) {
    text = next;
    clearTimeout(checkTimer);
    checkTimer = setTimeout(recheck, 120);
  }

  async function recheck() {
    if (!api || path === null) return;
    const round = ++checkRound;
    const result = await api.check(path, text);
    if (round !== checkRound) return; // a newer check is on its way
    checked = result;
    // Keep the selection on the same item when the text around it changed.
    if (selected) selected = findNode(result.outline, selected.path.join("/"));
    if (scenario && !result.scenarios.some(([id]) => id === scenario)) scenario = null;
  }

  async function openPath(target: string) {
    if (!api) return;
    try {
      const opened = await api.open(target);
      path = opened.path;
      text = savedText = opened.text;
      checked = opened.checked;
      selected = null;
      scenario = null;
      message = "";
    } catch (error) {
      message = String(error);
    }
  }

  async function open() {
    const picked = await api?.pickPlan();
    if (picked) await openPath(picked);
  }

  async function save() {
    if (!api || path === null) return;
    try {
      await api.save(path, text);
      savedText = text;
      message = "Saved";
    } catch (error) {
      message = String(error);
    }
  }

  async function start(validate: boolean) {
    if (!api || path === null || running) return;
    if (errors.length) {
      message = `Fix ${errors.length} error${errors.length > 1 ? "s" : ""} first`;
      return;
    }
    if (dirty) await save(); // the engine reads the file
    runMode = validate ? "validate" : "run";
    samples = [];
    ticks = [];
    summary = null;
    logs = [];
    exitCode = undefined;
    running = true;
    try {
      await api.start(path, scenario, validate);
    } catch (error) {
      running = false;
      logs = [String(error)];
      exitCode = 1;
    }
  }

  function select(node: OutlineNode) {
    selected = node;
    if (view === "yaml") editor?.goToLine(node.line);
  }

  function nextProblem() {
    const all = checked.diagnostics;
    if (!all.length) return;
    view = "yaml";
    queueMicrotask(() => editor?.goToLine(all[0].line));
  }

  const commands = $derived<Command[]>([
    { id: "validate", title: "Validate", hint: "run every flow once and show each request", keys: `${mod}↵`, run: () => start(true) },
    { id: "run", title: "Run", hint: "start the load", keys: `${mod}R`, run: () => start(false) },
    { id: "stop", title: "Stop", keys: `${mod}.`, run: () => api?.stop() },
    { id: "save", title: "Save", keys: `${mod}S`, run: save },
    { id: "open", title: "Open plan…", keys: `${mod}O`, run: open },
    { id: "toggle", title: view === "yaml" ? "Switch to UI-mode" : "Switch to YAML-mode", keys: `${mod}E`, run: () => (view = view === "yaml" ? "ui" : "yaml") },
    { id: "help", title: "Keyboard shortcuts", keys: "?", run: () => (help = true) },
    ...checked.scenarios.map(([id]) => ({ id: `scenario-${id}`, title: `Use scenario: ${id}`, run: () => (scenario = id) })),
    ...flatten(checked.outline).map(({ node, trail }) => ({ id: `go-${node.path.join("/")}`, title: node.label, hint: `${node.kind}${trail ? ` · ${trail}` : ""} · line ${node.line}`, run: () => select(node) })),
  ]);

  function keydown(event: KeyboardEvent) {
    const command = event.metaKey || event.ctrlKey;
    const typing = (event.target as HTMLElement)?.closest("input, select, textarea, .cm-editor") !== null;
    if (command) {
      const actions: Record<string, () => void> = {
        s: save,
        o: open,
        k: () => (palette = true),
        p: () => (palette = true),
        e: () => (view = view === "yaml" ? "ui" : "yaml"),
        r: () => start(false),
        ".": () => api?.stop(),
        Enter: () => start(true),
      };
      const action = actions[event.key];
      if (action) {
        event.preventDefault();
        action();
      }
    } else if (event.key === "?" && !typing) {
      help = true;
    } else if (event.key === "Escape") {
      help = false;
    }
  }

  onMount(async () => {
    api = await backend;
    api.onEvent((event) => {
      if (event.type === "sample") samples.push(event);
      else if (event.type === "flow") samples.push({ flow: event.name });
      else if (event.type === "tick") ticks.push(event);
      else if (event.type === "summary") summary = event;
    });
    api.onLog((line) => logs.push(line));
    api.onExit((code) => {
      running = false;
      exitCode = code;
    });
    const initial = await api.initialPath();
    if (initial) await openPath(initial);
  });
</script>

<svelte:window onkeydown={keydown} />

<div class="app">
  <header class="bar">
    <strong class="product">BreakTest Studio</strong>
    {#if path}
      <span class="plan">{checked.name ?? fileName}</span>
      <span class="dim file">{fileName}{dirty ? " •" : ""}</span>
    {/if}
    <span class="spacer"></span>
    {#if path}
      <div class="modes" role="tablist">
        <button class:on={view === "ui"} onclick={() => (view = "ui")} role="tab" aria-selected={view === "ui"}>UI</button>
        <button class:on={view === "yaml"} onclick={() => (view = "yaml")} role="tab" aria-selected={view === "yaml"}>YAML</button>
      </div>
      <select bind:value={scenario} title="Scenario to run">
        <option value={null}>Enabled scenario</option>
        {#each checked.scenarios as [id] (id)}<option value={id}>{id}</option>{/each}
      </select>
      <button onclick={() => start(true)} disabled={running} title="Run every flow once">Validate <kbd>{mod}↵</kbd></button>
      {#if running}
        <button onclick={() => api?.stop()}>Stop <kbd>{mod}.</kbd></button>
      {:else}
        <button class="primary" onclick={() => start(false)}>Run <kbd>{mod}R</kbd></button>
      {/if}
    {/if}
    <button class="ghost" onclick={() => (palette = true)} title="Command palette"><kbd>{mod}K</kbd></button>
  </header>

  {#if path === null}
    <main class="welcome">
      <h1>BreakTest Studio</h1>
      <p class="dim">Open a plan to edit, validate and run it.</p>
      <button class="primary" onclick={open}>Open plan… <kbd>{mod}O</kbd></button>
      {#if message}<p class="bad">{message}</p>{/if}
    </main>
  {:else}
    <aside class="sidebar">
      <Outline nodes={checked.outline} selected={selected?.path.join("/") ?? ""} onSelect={select} />
      {#if checked.outline.length === 0}<p class="dim pad">The outline appears when the plan can be read.</p>{/if}
    </aside>
    <main class="center">
      <div class="pane" class:hidden={view !== "yaml"}>
        <Editor bind:this={editor} {text} diagnostics={checked.diagnostics} onChange={changed} />
      </div>
      {#if view === "ui"}
        <div class="pane"><Inspector node={selected} {text} onEdit={changed} /></div>
      {/if}
    </main>
    <section class="dock">
      <Results mode={runMode} {running} {samples} {ticks} {summary} {logs} {exitCode} />
    </section>
    <footer class="status">
      <button class="ghost" onclick={nextProblem} disabled={checked.diagnostics.length === 0}>
        {#if errors.length}<span class="bad">✕ {errors.length}</span>{/if}
        {#if warnings.length}<span class="warn">▲ {warnings.length}</span>{/if}
        {#if checked.diagnostics.length === 0}<span class="ok">✓ No problems</span>{:else}<span class="first">{checked.diagnostics[0].message}</span>{/if}
      </button>
      <span class="spacer"></span>
      {#if message}<span class="dim">{message}</span>{/if}
      {#if isPreview}<span class="warn">Browser preview: stand-in data</span>{/if}
      <button class="ghost" onclick={() => (help = true)}>Shortcuts <kbd>?</kbd></button>
    </footer>
  {/if}
</div>

{#if palette}<Palette {commands} onClose={() => (palette = false)} />{/if}

{#if help}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="backdrop" onclick={() => (help = false)}>
    <div class="sheet">
      <h3>Keyboard shortcuts</h3>
      <dl>
        {#each [["Command palette, go to any step", `${mod}K`], ["Validate", `${mod}↵`], ["Run", `${mod}R`], ["Stop", `${mod}.`], ["Switch UI / YAML", `${mod}E`], ["Save", `${mod}S`], ["Open plan", `${mod}O`], ["Find in YAML", `${mod}F`], ["This list", "?"]] as [what, keys]}
          <dt>{what}</dt>
          <dd><kbd>{keys}</kbd></dd>
        {/each}
      </dl>
    </div>
  </div>
{/if}

<style>
  .app {
    height: 100%;
    display: grid;
    grid-template-columns: 270px minmax(0, 1fr);
    grid-template-rows: 44px minmax(0, 1fr) minmax(180px, 38%) 26px;
  }

  .bar {
    grid-column: 1 / -1;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 12px;
    border-bottom: 1px solid var(--line);
    background: var(--panel);
  }

  .product {
    letter-spacing: 0.01em;
  }

  .plan {
    margin-left: 10px;
    font-weight: 600;
  }

  .file {
    font-size: 12px;
  }

  .spacer {
    flex: 1;
  }

  .modes {
    display: flex;
    border: 1px solid var(--line);
    border-radius: 6px;
    overflow: hidden;
  }

  .modes button {
    border: none;
    border-radius: 0;
    background: transparent;
    padding: 4px 12px;
  }

  .modes button.on {
    background: var(--select);
    font-weight: 600;
  }

  .welcome {
    grid-column: 1 / -1;
    grid-row: 2 / -1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
  }

  .welcome h1 {
    margin: 0;
    font-size: 26px;
  }

  .sidebar {
    grid-row: 2 / 4;
    border-right: 1px solid var(--line);
    background: var(--panel);
    overflow: auto;
    padding: 4px 0 12px;
  }

  .center {
    position: relative;
    overflow: hidden;
    background: var(--panel);
  }

  .pane {
    position: absolute;
    inset: 0;
    background: var(--panel);
  }

  .pane.hidden {
    visibility: hidden;
  }

  .dock {
    border-top: 1px solid var(--line);
    overflow: hidden;
  }

  .status {
    grid-column: 1 / -1;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 8px;
    border-top: 1px solid var(--line);
    background: var(--panel);
    font-size: 12px;
  }

  .status button {
    padding: 0 6px;
    font-size: 12px;
  }

  .first {
    max-width: 60vw;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .pad {
    padding: 10px 12px;
  }

  .ok {
    color: var(--ok);
  }

  .warn {
    color: var(--warn);
  }

  .bad {
    color: var(--bad);
  }

  .backdrop {
    position: fixed;
    inset: 0;
    background: rgb(0 0 0 / 0.35);
    display: grid;
    place-items: center;
    z-index: 10;
  }

  .sheet {
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 10px;
    padding: 16px 20px;
    min-width: 340px;
  }

  .sheet h3 {
    margin: 0 0 10px;
  }

  dl {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 6px 24px;
    margin: 0;
  }

  dd {
    margin: 0;
    text-align: right;
  }
</style>
