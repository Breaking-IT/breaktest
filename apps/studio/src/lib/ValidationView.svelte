<script lang="ts">
  // What the validation window shows, as the floating panel in the Studio window and as a
  // window of its own: a toolbar (start and stop, what a failure does, think time, how the
  // results are laid out) over the results. It only reads `state`; what the user does goes out
  // through `send`, so the same view works on the main window's state and on a copy of it.
  import { tick, type Snippet } from "svelte";
  import Dropdown from "./Dropdown.svelte";
  import { browserRewriteSuggestions } from "./sampler-rewrite";
  import Results from "./Results.svelte";
  import ValidationSearch from "./ValidationSearch.svelte";
  import type { SearchProgress, SearchQuery } from "./validation-search";
  import type { Backend, Sample } from "./backend";
  import type { RequestEdit, RequestEditResult } from "./response-actions";
  import { NETWORK_PRESETS, VIEWPORT_PRESETS, networkPresetText, parseViewport, viewportText } from "./browser-settings";
  import { exportBlocked, saveableFlows } from "./validation-export";
  import { pauseControl, readView, STALE_HINT, statusText, storeView, type ViewCommand, type ValidationOptions, type ValidationState } from "./validation-state";

  let {
    state: run,
    api,
    send,
    initialPick = -1,
    onRequestEdit,
    details,
    controls,
    search,
  }: {
    /** Searches the results where they are whole (validation-search.ts). */
    search?: (query: SearchQuery, update: (progress: SearchProgress) => void) => () => void;
    /** A view of a copy with light rows: where the details of a result come from. */
    details?: { get(row: Sample, index: number): Sample | null; want(row: Sample, index: number): void };
    /** Changes a request of the plan from what a response shows (a check, an extractor). */
    onRequestEdit?: (edit: RequestEdit) => Promise<RequestEditResult>;
    state: ValidationState;
    api: Backend | null;
    send: (command: ViewCommand) => void;
    /** The place in the results of the request to show selected at first. */
    initialPick?: number;
    /** The window's own buttons (detach, attach, close), at the end of the toolbar. */
    controls?: Snippet;
  } = $props();

  const mod = navigator.platform.includes("Mac") ? "⌘" : "Ctrl+";
  let prefs = $state(readView(localStorage));
  $effect(() => storeView(localStorage, $state.snapshot(prefs)));

  const suggestions = $derived(run.running ? [] : browserRewriteSuggestions(run.samples));
  let results = $state<Results>();
  /** The place in the results of the selected request, or -1. */
  export function pickedIndex(): number {
    return results?.pickedIndex() ?? -1;
  }
  /** Selects the result at `index` of `samples`. */
  export function pick(index: number) {
    results?.pick(index);
  }

  // Find (⌘F) in the view searches its results; in a body the body's own search takes it.
  let searching = $state(false);
  let searchBar = $state<ValidationSearch>();
  async function openSearch() {
    if (!search) return;
    searching = true;
    await tick();
    searchBar?.focus();
  }
  function findHere(node: HTMLElement) {
    const open = () => void openSearch();
    node.addEventListener("studio-find", open);
    return { destroy() { node.removeEventListener("studio-find", open); } };
  }
  const label = (index: number) => { const item = run.samples[index]; return item && !("flow" in item) ? item.name : ""; };

  const setOptions = (change: Partial<ValidationOptions>) => send({ type: "options", options: { ...run.options, ...change } });
  function navigate(sample: Sample) {
    const index = run.samples.indexOf(sample);
    if (index >= 0) send({ type: "navigate", index });
  }
  // Show browser and the page size, where a flow of the target may drive a browser. A state of
  // a main window without the field shows them.
  const browserOptions = $derived(run.browser !== false);
  // The page size of the browser flows for this validation only (`--viewport`).
  let customSize = $state(false);
  let sizeProblem = $state("");
  const sizeChoice = $derived(!run.options.viewport ? (customSize ? "custom" : "") : VIEWPORT_PRESETS.some((p) => p.id === run.options.viewport) && !customSize ? run.options.viewport : "custom");
  function chooseSize(value: string) {
    sizeProblem = "";
    if (value === "custom") { customSize = true; return; }
    customSize = false;
    setOptions({ viewport: value });
  }
  function typedSize(text: string) {
    if (!text.trim()) { sizeProblem = ""; setOptions({ viewport: "" }); return; }
    const size = parseViewport(text);
    sizeProblem = size ? "" : "Write WIDTHxHEIGHT in pixels, for example 1366x768.";
    if (size) setOptions({ viewport: `${size.width}x${size.height}` });
  }
  const ranAt = $derived(parseViewport(run.viewport ?? ""));
  // The network throttling of the browser flows for this validation only (`--network`).
  const NETWORK_CHOICES = [{ value: "", label: "Network as configured" }, { value: "none", label: "Network: no throttling" }, ...NETWORK_PRESETS.map((p) => ({ value: p.id, label: `Network: ${p.label}` }))];
  const networkName = (id: string) => id === "none" ? "unthrottled" : NETWORK_PRESETS.find((p) => p.id === id)?.label ?? "";
  const networkTitle = (id: string) => {
    const preset = NETWORK_PRESETS.find((p) => p.id === id);
    return preset ? `: ${networkPresetText(preset)}` : id === "none" ? ": no throttling" : "";
  };
  const ranWith = $derived(networkName(run.network ?? ""));
  const blocked = $derived(run.busy ? "A load run is going on" : run.planPath === null ? "No plan is open" : "");
  const status = $derived(statusText(run));
  const pausing = $derived(pauseControl(run));
  // Browser flows of the validation shown can be saved as HTTP flows once it has finished.
  const saveable = $derived(saveableFlows(run.samples));
  const saveBlocked = $derived(exportBlocked(run));
  const saveTitle = $derived(run.running ? "Available when the validation has finished" : saveBlocked || "Turn the requests the browser sent into an HTTP flow of the project: the HAR import asks how");
  // F8 pauses and resumes, as in a browser's developer tools.
  function key(event: KeyboardEvent) {
    if (event.key !== "F8" || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || !pausing || pausing.disabled) return;
    event.preventDefault();
    send(pausing.command);
  }
</script>

<svelte:window onkeydown={key} />

<div class="validation" data-local-find use:findHere>
  <div class="toolbar" data-drag-handle>
    <Dropdown aria-label="Validation target" value={run.target} disabled={run.running} onchange={value=>send({type:"target",value})} options={[...run.flows,{value:"all-sequential",label:"All one-by-one"},{value:"all-parallel",label:"All in parallel"}]} />
    {#if run.profiles.length}
      <span class="profile-label">Profile</span>
      <Dropdown aria-label="Validation profile" title="Override the profile for this validation only. Choose Flow settings to use each flow’s configured profile."
        value={run.profile} disabled={run.running} onchange={value => send({type:"profile",value})}
        options={[{ value: "", label: "Flow settings" }, ...run.profiles]} />
    {/if}
    {#if run.running}
      <button class="run" onclick={() => send({ type: "stop" })} disabled={run.stopping} title="Stop the validation">■ {run.stopping ? "Finishing…" : "Stop"} <kbd>{mod}.</kbd></button>
      {#if pausing}<button class="pause" class:on={run.paused} aria-pressed={run.paused} onclick={() => send(pausing.command)} disabled={pausing.disabled} title={run.paused ? "Go on from where the flow holds" : "Hold the flow at its next step (a transaction, a sleep or a browser call) so you can look or act in the browser window; what is under way completes. Paused time is not counted."}>{run.paused ? "▶ Resume" : "❚❚ Pause"} <kbd>F8</kbd></button>{/if}
    {:else}
      <button class="run primary" onclick={() => send({ type: "start" })} disabled={!!blocked} title={blocked || "Run the selected flows once"}>▶ Validate <kbd>{mod}↵</kbd></button>
    {/if}
    <Dropdown aria-label="When a request fails during validation" title="Choose whether a flow continues after a failed request" value={run.options.onError} onchange={(value) => setOptions({ onError: value === "stop" ? "stop" : "continue" })} disabled={run.running} options={[{ value: "continue", label: "Continue on error" }, { value: "stop", label: "Stop flow on error" }]} />
    <label class="check" class:off={run.running} title="Wait for the pauses of the flows as a load run does: vu.sleep and the waits between vu.retry attempts (bt validate --think-time). Off, the validation runs without waiting."><input type="checkbox" checked={run.options.thinkTime} disabled={run.running} onchange={(event) => setOptions({ thinkTime: event.currentTarget.checked })} /> Think time</label>
    <!-- Only where a flow of the target drives a browser, or that is not known: other flows have no use for them. -->
    {#if browserOptions}
      <label class="check" class:off={run.running} title="Browser flows open the browser's window, so you can follow them (bt validate --headed, needs full Chromium). Off, the browser runs headless. Flows that do not use a browser are not affected."><input type="checkbox" checked={run.options.headed} disabled={run.running} onchange={(event) => setOptions({ headed: event.currentTarget.checked })} /> Show browser</label>
      <label class="check" class:off={run.running} title="Browser flows capture what their pages show as they run (bt validate --filmstrip): a filmstrip along each transaction's waterfall, which shows the page at any time you point at. Small images of the frames that changed, at most 10 a second; it costs the browser some time to capture them."><input type="checkbox" checked={!!run.options.filmstrip} disabled={run.running} onchange={(event) => setOptions({ filmstrip: event.currentTarget.checked })} /> Filmstrip</label>
      <Dropdown aria-label="Page size of browser flows" title="Try the browser flows at another page size, for this validation only (bt validate --viewport). The project is not changed, and load runs keep their settings." value={sizeChoice} disabled={run.running} onchange={chooseSize}
        options={[{ value: "", label: "Page size as configured" }, ...VIEWPORT_PRESETS.map((p) => ({ value: p.id, label: p.label })), { value: "custom", label: run.options.viewport && !VIEWPORT_PRESETS.some((p) => p.id === run.options.viewport) ? `Custom: ${run.options.viewport.replace("x", " × ")}` : "Custom size…" }]} />
      <Dropdown aria-label="Network of browser flows" title={`Throttle the browser flows' network as Chrome DevTools does, for this validation only (bt validate --network)${networkTitle(run.options.network ?? "")}. The project is not changed, load runs keep their settings, and a flow's vu.browserNetwork() still sets its own.`} value={run.options.network ?? ""} disabled={run.running} onchange={(value) => setOptions({ network: value })} options={NETWORK_CHOICES} />
      {#if sizeChoice === "custom"}<input class="size" aria-label="Page size, width x height" aria-invalid={!!sizeProblem} title={sizeProblem || "WIDTHxHEIGHT in pixels; empty for the flows' own size"} placeholder="1366x768" value={run.options.viewport} disabled={run.running} onchange={(e) => typedSize(e.currentTarget.value)} />{/if}
    {/if}
    <span class="status" role="status">{#if run.notice}<span class="notice">{run.notice}</span>{/if}{#if run.notice && status}<span aria-hidden="true"> · </span>{/if}<span class:bad={run.failed > 0 && !run.running}>{status}</span></span>
    {#if ranAt && run.run > 0 && browserOptions}<span class="viewport" role="note" title="This validation ran its browser flows at this page size instead of their settings (bt validate --viewport).">Page size {viewportText(ranAt)}, not as configured</span>{/if}
    {#if ranWith && run.run > 0 && browserOptions}<span class="viewport" role="note" title={`This validation ran its browser flows with this network instead of their settings (bt validate --network)${networkTitle(run.network ?? "")}.`}>Network {ranWith}, not as configured</span>{/if}
    {#if run.stale && run.run > 0}<span class="stale" role="note" title="The plan was edited after this validation started: these are the results of the plan as it was. Validate again to see the plan as it is now.">{STALE_HINT}</span>{/if}
    {#if suggestions.length}
      <Dropdown aria-label="Suggested sampler rewrites" value="" placeholder={`Suggested sampler rewrites (${suggestions.length})`}
        onchange={value => results?.reviewSamplerRewrite(Number(value))}
        options={suggestions.map(s => ({ value: String(s.index), label: `${s.replacement} · ${s.distinct} distinct ${s.distinct === 1 ? "name" : "names"}` }))} />
    {/if}
    {#if saveable.length}
      {#if saveable.length > 1}
        <Dropdown aria-label="Save as HTTP flow" title={saveTitle} value="" placeholder="Save as HTTP flow…" disabled={run.running || !!saveBlocked} onchange={(flow) => send({ type: "saveHttp", flow })}
          options={saveable.map((flow) => ({ value: flow.id, label: `${flow.name} (${flow.requests} ${flow.requests === 1 ? "request" : "requests"})` }))} />
      {:else}
        <button onclick={() => send({ type: "saveHttp", flow: saveable[0].id })} disabled={run.running || !!saveBlocked} title={saveTitle}>Save as HTTP flow…</button>
      {/if}
    {/if}
    <span class="spacer"></span>
    <label class="check" title="Keep the newest result in view while the validation runs. Scrolling up pauses it; scrolling back to the bottom takes it up again."><input type="checkbox" bind:checked={prefs.autoScroll} /> Auto-scroll</label>
    <div class="layout" role="group" aria-label="Layout of the results">
      <button class:on={prefs.layout === "side"} aria-pressed={prefs.layout === "side"} onclick={() => (prefs.layout = "side")} title="Results beside the details" aria-label="Results beside the details"><span class="glyph side" aria-hidden="true"></span></button>
      <button class:on={prefs.layout === "stacked"} aria-pressed={prefs.layout === "stacked"} onclick={() => (prefs.layout = "stacked")} title="Results above the details" aria-label="Results above the details"><span class="glyph stacked" aria-hidden="true"></span></button>
    </div>
    {@render controls?.()}
  </div>
  {#if searching && search}
    <ValidationSearch bind:this={searchBar} source={search} again={run.running ? run.run : `${run.run}:${run.samples.length}`} {label} onOpen={(match, query) => results?.reveal(match.index, match.field, query)} onClose={() => (searching = false)} />
  {/if}
  <div class="body">
    <Results bind:this={results} marks={run.marks} film={run.film?.frames ?? []} filmCut={run.film?.cut ?? false} pageMetrics={run.metrics} consoleEntries={run.console ?? []} stats={run.stats ?? {}} longFrames={run.longFrames ?? []} trails={run.trails ?? {}} paused={run.paused} held={run.held} {details} {api} plan={run.planPath} onNavigate={navigate} onSamplerRewrite={(row, pattern, replacement) => send({ type: "samplerRewrite", run: run.run, index: run.samples.indexOf(row), pattern, replacement })} onAllowBrowserError={(row, match) => send({ type: "allowBrowserError", run: run.run, list: row.type === "sample" ? "samples" : "console", index: row.type === "sample" ? run.samples.indexOf(row) : (run.console ?? []).indexOf(row), match })} onBlockBrowserRequest={(row, scope) => send({ type: "blockBrowserRequest", run: run.run, list: row.type === "sample" ? "samples" : "console", index: row.type === "sample" ? run.samples.indexOf(row) : (run.console ?? []).indexOf(row), scope })} {onRequestEdit} mode="validate" pending={run.pending} phase={run.phase} running={run.running} samples={run.samples} ticks={[]} summary={run.summary} logs={run.logs} exitCode={run.exitCode} seconds={run.seconds} run={run.run} layout={prefs.layout} bind:split={prefs.split[prefs.layout]} autoScroll={prefs.autoScroll} {initialPick} />
  </div>
</div>

<style>
  .validation { display: flex; flex-direction: column; height: 100%; min-height: 0; min-width: 0; background: var(--panel); }
  .toolbar { flex-wrap: wrap; flex: none; display: flex; align-items: center; gap: 8px; min-height: 40px; padding: 5px 10px; background: var(--raised); border-bottom: 1px solid var(--line); font-size: 12px; min-width: 0; }
  .profile-label { color: var(--dim); }
  .toolbar button, .toolbar :global(.dropdown) { font-size: 12px; }
  .run { min-width: 96px; justify-content: center; }
  .pause { justify-content: center; }
  .pause.on { background: color-mix(in srgb, var(--warn) 28%, transparent); }
  .check { display: inline-flex; align-items: center; gap: 5px; white-space: nowrap; color: var(--text); }
  .check.off { color: var(--dim); }
  .check input { accent-color: var(--accent); margin: 0; padding: 0; }
  .status { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--dim); font-variant-numeric: tabular-nums; }
  .status .bad { color: var(--bad); }
  .status .notice { color: var(--warn); }
  .stale { flex: none; white-space: nowrap; padding: 1px 7px; border-radius: 999px; color: var(--text); background: color-mix(in srgb, var(--warn) 28%, transparent); }
  .spacer { flex: 1; }
  .size { width: 96px; font-family: var(--mono); font-size: 12px; }
  .size[aria-invalid=true] { border-color: var(--bad); }
  .viewport { flex: none; white-space: nowrap; padding: 1px 7px; border-radius: 999px; color: var(--text); background: color-mix(in srgb, var(--accent) 22%, transparent); }
  .layout { display: flex; }
  .layout button { padding: 4px 7px; border-radius: 0; }
  .layout button:first-child { border-radius: 6px 0 0 6px; }
  .layout button:last-child { border-radius: 0 6px 6px 0; border-left: 0; }
  .layout button.on { background: var(--select); color: var(--accent); }
  .glyph { display: block; width: 14px; height: 11px; border: 1.5px solid currentColor; border-radius: 2px; position: relative; }
  .glyph::after { content: ""; position: absolute; background: currentColor; }
  .glyph.side::after { left: 50%; top: 0; bottom: 0; width: 1.5px; transform: translateX(-50%); }
  .glyph.stacked::after { top: 50%; left: 0; right: 0; height: 1.5px; transform: translateY(-50%); }
  .body { flex: 1; min-height: 0; }
</style>
