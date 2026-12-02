<script lang="ts">
  // The result list of a validation: each transaction with its requests on a shared time axis.
  // A transaction that finished without a failure collapses to one row; the list follows the
  // newest result while the run goes on, unless the user scrolled away from it.
  import { tick, untrack } from "svelte";
  import { SvelteMap } from "svelte/reactivity";
  import TimingBar from "./TimingBar.svelte";
  import Filmstrip from "./Filmstrip.svelte";
  import { filmSize, filmSizeOf, nextFilmSize, setFilmSize } from "./filmstrip-size";
  import { filmByFlow, frameAt, groupFilm, nextStart, offsetText, type FilmFrame } from "./filmstrip";
  import Dropdown from "./Dropdown.svelte";
  import { ABORTED_TEXT, groupMarks, isStream, marksByTransaction, phases, sizeText, sizeTitle, splitName, WaterfallBuilder, type Mark, type WaterfallGroup } from "./result-timing";
  import { failed,followAfterScroll, follows, groupStatus, isCollapsed, type Follow } from "./validation-list";
  import { metricsLine, pageMetricText, transactionMetrics, type PageMetric } from "./page-metrics";
  import { filteredLines, filteredSummary } from "./request-filter";
  import { consoleCounts, transactionConsole } from "./browser-console";
  import type { BrowserConsoleEvent, Sample } from "./backend";

  let {
    samples,
    picked,
    onPick,
    onNavigate,
    running,
    pending,
    phase,
    exitCode,
    seconds = 0,
    run = 1,
    autoScroll = true,
    marks = [],
    metrics = [],
    consoleEntries = [],
    paused = false,
    held = "",
    film = [],
    filmCut = false,
  }: {
    samples: (Sample | { flow: string })[];
    picked: Sample | null;
    /** A request, or a transaction (then `transaction` is true). */
    onPick: (sample: Sample, transaction: boolean) => void;
    onNavigate: (sample: Sample) => void;
    running: boolean;
    pending: string[];
    phase: string;
    exitCode: number | null | undefined;
    seconds?: number;
    /** The number of the run shown; 0 before the first. A new number forgets what was expanded by hand. */
    run?: number;
    autoScroll?: boolean;
    /** Page-load marks of browser transactions. */
    marks?: Mark[];
    /** Page metrics of browser transactions: all of them in the heading's tooltip, CLS and
     * INP in the heading (FCP and LCP are lines on the time axis). */
    metrics?: PageMetric[];
    /** The browser console: a transaction heading counts its errors and warnings. */
    consoleEntries?: BrowserConsoleEvent[];
    /** The validation is paused; `held`: where its flow holds. */
    paused?: boolean;
    held?: string;
    /** The filmstrip's frames (`--filmstrip`): a strip on each transaction's time axis. */
    film?: FilmFrame[];
    /** The window kept no more frames. */
    filmCut?: boolean;
  } = $props();

  const ms = (value: number) => (value >= 1000 ? `${(value / 1000).toFixed(2)} s` : value >= 10 ? `${value.toFixed(0)} ms` : `${value.toFixed(1)} ms`);

  // Only the groups that got a result are new objects, so only their rows are drawn again.
  const builder = new WaterfallBuilder();
  const groups = $derived(builder.sync(samples));
  const hasDiff = $derived(samples.some(s => "kind" in s && s.responseDiff !== undefined));
  const completed = $derived(groups.reduce((sum, group) => sum + group.requests.length, 0));
  const marksBy = $derived(marksByTransaction(marks));
  const filmFlows = $derived(filmByFlow(film));
  const stripOf = (group: WaterfallGroup) => {
    if (!group.timed) return null;
    const axis = { flowId: group.flowId ?? null, start: group.start, span: group.span };
    return groupFilm(filmFlows.get(axis.flowId), axis, nextStart(groups, group));
  };

  // Pointing at a group's strip or at its waterfall: the line at that time across the group,
  // and beside the pointer the frame the page showed then. Pointing at one of the frames
  // (medium and large): that frame, and the line at its time. At the frame after the end:
  // that frame, and no line.
  const sized = $derived(filmSizeOf($filmSize));
  let vlist = $state<HTMLDivElement>();
  let hover = $state.raw<{ group: string; ms: number; frame: FilmFrame | null; after: boolean; line: number | null; lineTop: number; left: number; top: number } | null>(null);
  function pointAt(event: PointerEvent, group: WaterfallGroup, film: { frames: FilmFrame[]; after: FilmFrame | null } | null) {
    const target = event.target instanceof Element ? event.target.closest<HTMLElement>(".waterfall-cell, .film-cell, .film-after, .film-frame") : null;
    if (!film?.frames.length || !target || !vlist) { if (hover) hover = null; return; }
    const here = event.currentTarget as HTMLElement, section = here.getBoundingClientRect(), list = vlist.getBoundingClientRect();
    const onAxis = target.matches(".waterfall-cell, .film-cell");
    const box = (onAxis ? target : here.querySelector(".waterfall-cell"))?.getBoundingClientRect();
    let ms: number, frame: FilmFrame | null, after = false;
    if (target.matches(".film-after") || target.dataset.after !== undefined) { frame = film.after; after = true; ms = (frame?.at ?? group.start) - group.start; }
    else if (!onAxis) { frame = film.frames[Number(target.dataset.index)] ?? null; ms = Math.max(0, (frame?.at ?? group.start) - group.start); }
    else { ms = Math.min(1, Math.max(0, (event.clientX - box!.left) / Math.max(1, box!.width))) * group.span; frame = frameAt(film.frames, group.start + ms); }
    const line = after || !box ? null : box.left - section.left + Math.min(1, ms / Math.max(1, group.span)) * box.width;
    const top = (here.querySelector(".film-cell") ?? here.querySelector(".waterfall-cell"))?.getBoundingClientRect().top;
    // Beside the pointer, on the side with room, inside the list.
    const preview = sized.preview;
    const height = frame && frame.width > 0 ? (preview * frame.height) / frame.width + 22 : 120;
    const x = event.clientX - list.left, y = event.clientY - list.top;
    const left = x + 18 + preview <= list.width ? x + 18 : Math.max(0, x - 18 - preview);
    hover = { group: group.id, ms, frame, after, line, lineTop: top !== undefined ? top - section.top : 0, left, top: Math.max(0, Math.min(y + 18, list.height - height - 4)) };
  }
  const stripTitle = (group: WaterfallGroup, strip: { dropped: boolean }) =>
    (sized.layout === "axis"
      ? `What the page showed during ${group.name}, on the time axis of its requests: each thumbnail is the page at the end of its part of the axis, outlined where it changed; a tick marks each frame. Point at the strip or a request's bar to see the page at that time.`
      : `Each frame the page presented during ${group.name}, with its time from the transaction's start (the first: what it showed as it started), and, dashed, what it painted after the end. Point at a frame to see it and its time on the waterfall, or at a request's bar to see the page at that time.`) +
    (strip.dropped ? "\nThe engine shows at most 600 frames of a flow: later ones are not shown." : "") +
    (filmCut ? "\nThis window keeps at most 3000 frames (about 30 MB) of a validation: later ones are not shown." : "");
  const AFTER_TITLE = "what the page painted once the transaction's last step was done, as its screenshot (taken after its end) shows it. A step that ends as an element is in the page ends a frame or two before the browser paints it.";
  // Browser requests can be shown by their resource type.
  let typeFilter = $state("");
  const types = $derived.by(() => {
    const seen = new Set<string>();
    for (const group of groups) for (const request of group.requests) if (request.resourceType) seen.add(request.resourceType);
    return [...seen].sort();
  });
  $effect(() => { run; untrack(() => (typeFilter = "")); });
  const shown = (requests: Sample[]) => (typeFilter ? requests.filter((r) => r.resourceType === typeFilter) : requests);
  const lightShot = (sample: Sample | undefined) => !!sample && (!!sample.screenshot || (sample as { shot?: boolean }).shot === true);

  // What the user expanded or collapsed by hand, by group; the rule decides for the others.
  const manual = new SvelteMap<string, boolean>();
  $effect(() => { run; untrack(() => manual.clear()); });
  function setAll(collapsed: boolean) {
    for (const group of groups) manual.set(group.id, collapsed);
  }

  let scroller = $state<HTMLDivElement>();
  /** Shows `sample` in the list, selected elsewhere (a search): its transaction open, and in view. */
  export async function reveal(sample: Sample) {
    const group = groups.find((g) => g.transaction === sample || g.requests.includes(sample));
    if (!group) return;
    if (group.transaction !== sample) {
      manual.set(group.id, false);
      if (typeFilter && sample.resourceType !== typeFilter) typeFilter = "";
    }
    await tick();
    scroller?.querySelector(".sample.picked, .group-heading.picked")?.scrollIntoView({ block: "nearest" });
  }
  function heading(group: Element) {
    return group.querySelector<HTMLButtonElement>(".group-name:enabled") ?? group.querySelector<HTMLButtonElement>(".twist")!;
  }

  function selectRow(row: HTMLButtonElement) {
    row.focus({ preventScroll: true });
    if (!row.classList.contains("twist")) row.click();
    row.scrollIntoView({ block: "nearest", inline: "nearest" });
  }

  function navigateRows(event: KeyboardEvent) {
    if (!scroller || event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    if (!["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"].includes(event.key)) return;
    const target = event.target;
    if (!(target instanceof HTMLElement)) return;
    const panel = scroller.closest(".validation-panel");
    const view = scroller.closest(".validation");
    if (!(view?.contains(target) || target === panel || (!panel && target === document.body))) return;
    if (target.closest('input, textarea, select, [contenteditable="true"], [role="tablist"], [role="combobox"], [role="listbox"], .split-divider, [role="dialog"]:not(.validation-panel)')) return;

    const focused = target.closest<HTMLButtonElement>(".waterfall-group button");
    const current = focused ?? scroller.querySelector<HTMLButtonElement>(".sample.picked, .group-heading.picked .group-name");
    const group = current?.closest(".waterfall-group") ?? scroller.querySelector(".waterfall-group");
    if (!group) return;
    event.preventDefault();
    const parent = heading(group);
    const leaf = current?.classList.contains("sample") ?? false;
    if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
      const expand = event.key === "ArrowRight";
      const closed = group.classList.contains("collapsed");
      if (expand && leaf) return;
      if (expand && !closed) {
        selectRow(group.querySelector<HTMLButtonElement>(".sample") ?? parent);
      } else {
        selectRow(parent);
        const twist = group.querySelector<HTMLButtonElement>(".twist")!;
        if (expand || !closed) twist.click();
      }
      return;
    }
    if (!current) { selectRow(parent); return; }
    const down = event.key === "ArrowDown";
    const sibling = leaf ? (down ? current.nextElementSibling : current.previousElementSibling) : null;
    let next = sibling?.matches(".sample") ? sibling as HTMLButtonElement : null;
    if (!next && leaf && !down) next = parent;
    if (!next && !leaf && down) next = group.querySelector<HTMLButtonElement>(".sample");
    if (!next) {
      const adjacent = down ? group.nextElementSibling : group.previousElementSibling;
      if (adjacent?.matches(".waterfall-group")) {
        next = down ? heading(adjacent) : adjacent.querySelector<HTMLButtonElement>(".sample:last-child") ?? heading(adjacent);
      }
    }
    selectRow(next ?? (leaf ? current : parent));
  }

  let follow = $state.raw<Follow>({ paused: false, top: 0 });
  function toBottom() {
    if (!scroller) return;
    scroller.scrollTop = scroller.scrollHeight;
    follow = { paused: false, top: scroller.scrollTop };
  }
  function scrolled() {
    if (!scroller) return;
    follow = followAfterScroll(follow, { top: scroller.scrollTop, height: scroller.scrollHeight, viewport: scroller.clientHeight });
  }
  // New results (and the end of the run) bring the bottom into view; expanding a row does not.
  // Results that were already there when the list opened are shown from their top.
  let wasRunning = false;
  let heightBefore = 0;
  $effect(() => {
    groups; pending.length;
    const live = running || wasRunning;
    wasRunning = running;
    if (!live || !scroller) return;
    const list = scroller;
    untrack(() => {
      // The user may have scrolled since the last result, and that scroll not been reported
      // yet: where the list is now decides, so a result never pulls them back down. The
      // bottom is that of before these results: someone who scrolled back to it follows again.
      follow = followAfterScroll(follow, { top: list.scrollTop, height: Math.min(heightBefore || list.scrollHeight, list.scrollHeight), viewport: list.clientHeight });
      if (follows(autoScroll, follow)) toBottom();
      heightBefore = list.scrollHeight;
    });
  });
  // The wheel turned upward is the user leaving the bottom, whatever arrives meanwhile.
  function wheel(event: WheelEvent) {
    if (event.deltaY < 0 && scroller && scroller.scrollHeight > scroller.clientHeight) follow = { paused: true, top: scroller.scrollTop };
  }
  // Switched on again: back to the newest row.
  let wasAuto = untrack(() => autoScroll);
  $effect(() => {
    const on = autoScroll;
    if (on && !wasAuto) untrack(() => { if (running) toBottom(); else follow = { ...follow, paused: false }; });
    wasAuto = on;
  });
  // A new run starts at its top, following.
  $effect(() => { run; untrack(() => { follow = { paused: false, top: 0 }; }); });
  const away = $derived(autoScroll && follow.paused && running);
</script>

<svelte:window onkeydown={navigateRows} />

<div class="vlist" bind:this={vlist}>
  {#if groups.length}
    <div class="tools">
      <span class="dim">{groups.length} {groups.length === 1 ? "group" : "groups"} · {completed} {completed === 1 ? "sample" : "samples"}</span>
      <span class="spacer"></span>
      {#if types.length}<Dropdown aria-label="Show requests of a resource type" title="Show only the browser requests of one resource type" value={typeFilter} onchange={(value) => (typeFilter = value)} options={[{ value: "", label: "All types" }, ...types.map((type) => ({ value: type, label: type }))]} />{/if}
      <button class="ghost" onclick={() => setAll(false)} title="Show the requests of every transaction">Expand all</button>
      <button class="ghost" onclick={() => setAll(true)} title="Show every transaction as one row">Collapse all</button>
    </div>
  {/if}
  <div class="rows" bind:this={scroller} onscroll={scrolled} onwheel={wheel}>
    {#if hasDiff}<div class="diff-heading" title="Changed lines in the recorded and validated responses, including status, headers and body">Diff %</div>{/if}
    {#each groups as group (group.id)}
      {@const collapsed = isCollapsed(group, manual)}
      {@const status = groupStatus(group, running)}
      {@const lines = groupMarks(group, marksBy, metrics)}
      {@const values = transactionMetrics(metrics, group.transactionId)}
      {@const logged = consoleCounts(transactionConsole(consoleEntries, group.transactionId))}
      {@const strip = collapsed ? null : stripOf(group)}
      <section class="waterfall-group" class:collapsed aria-label={`${group.name} waterfall`} onpointermove={(event) => pointAt(event, group, strip)} onpointerleave={() => { if (hover?.group === group.id) hover = null; }}>
        {#if group.flowStart !== false && group.flow}<div class="flow">{group.flow}</div>{/if}
        <div class="group-heading" class:picked={picked !== null && picked === group.transaction}>
          <button class="ghost twist" aria-expanded={!collapsed} aria-label={`${collapsed ? "Expand" : "Collapse"} ${group.name}`} title={collapsed ? "Show the requests" : "Hide the requests"} onclick={() => manual.set(group.id, !collapsed)}>{collapsed ? "▸" : "▾"}</button>
          <button class="ghost group-name" disabled={!group.transaction} title={group.transaction ? `Show the transaction's timing${values.length ? `\nPage metrics: ${metricsLine(values)}` : ""}${group.transaction.filtered?.length ? `\nNot recorded (browser block and ignore):\n${filteredLines(group.transaction.filtered).join("\n")}` : ""}` : undefined} onclick={() => { if (group.transaction) onPick(group.transaction, true); }} ondblclick={() => manual.set(group.id, !collapsed)}>
            <span class="mark" class:bad={status === "failed"} class:live={status === "running"} aria-label={status === "failed" ? "Failed" : status === "running" ? "Running" : "Passed"}>{status === "failed" ? "✕" : status === "running" ? "◌" : "✓"}</span>
            <strong class:bad={status === "failed"}>{group.name}</strong>
            {#if lightShot(group.transaction)}<span class="shot" role="img" aria-label="Has a screenshot" title="A screenshot of the page: select the transaction to see it">▣</span>{/if}
            {#if logged.errors || logged.warnings}<span class="logged" class:errors={logged.errors > 0} role="img" aria-label={`${logged.errors} console errors, ${logged.warnings} warnings`} title={`The browser console: ${logged.errors} ${logged.errors === 1 ? "error" : "errors"}, ${logged.warnings} ${logged.warnings === 1 ? "warning" : "warnings"}. Select the transaction and open its Console tab`}>{logged.errors ? `✕ ${logged.errors}` : `⚠ ${logged.warnings}`}</span>{/if}
            <span class="dim summary">{group.requests.length} {group.requests.length === 1 ? "sample" : "samples"}{#if group.requests.some((r) => !r.ok)} · <span class:bad={failed(group)} title={failed(group) ? undefined : "Failed requests of the browser: they fail only themselves, not the transaction"}>{group.requests.filter((r) => !r.ok).length} failed</span>{/if} · {ms(group.transaction?.ms ?? group.span)}{group.timed ? "" : " · not on a shared time axis"}{#each lines as line}<span class="legend" title={`${line.title}: the line on the time axis`}><i style:background={line.color}></i>{line.short} {ms(line.value ?? line.ms)}</span>{/each}{#if filteredSummary(group.transaction?.filtered)}<span class="filtered" title={`Requests the flow's browser block and ignore patterns kept out of the results, not listed:\n${filteredLines(group.transaction?.filtered).join("\n")}`}> · {filteredSummary(group.transaction?.filtered)}</span>{/if}{#each values.filter((m) => m.name === "CLS" || m.name === "INP") as value (value.name)}<span class="legend value" title={value.name === "CLS" ? "Cumulative layout shift of the page load: a score" : "Interaction to next paint of the interactions in this transaction"}>{value.name} {pageMetricText(value)}</span>{/each}</span>
          </button>
        </div>
        {#if !collapsed && strip?.frames.length}
          {@const label = `Filmstrip${strip.dropped || filmCut ? " · cut" : ""}`}
          {#snippet sizeButton()}<button class="ghost film-size" aria-label={`Filmstrip size: ${sized.label}`} title={`Filmstrip size: ${sized.label}. Click for ${filmSizeOf(nextFilmSize($filmSize)).label.toLowerCase()} (also in Studio settings)`} onclick={() => setFilmSize(nextFilmSize($filmSize))}>{sized.label[0]}</button>{/snippet}
          {#if sized.layout === "axis"}
            <div class="film-row" class:with-diff={hasDiff}>
              <span></span>
              <span class="film-label dim" title={stripTitle(group, strip)}>{label} {@render sizeButton()}</span>
              <span class="film-cell"><Filmstrip frames={strip.frames} axis={{ flowId: group.flowId ?? null, start: group.start, span: group.span }} hover={hover?.group === group.id && !hover.after ? hover.ms : null} height={sized.strip} /></span>
              {#if strip.after}<span class="film-after" style:height={`${sized.strip}px`} title={`After the end, ${offsetText(strip.after.at - group.start)}: ${AFTER_TITLE}`}><img src={strip.after.src} alt="The page after the end" draggable="false" /></span>{/if}
            </div>
          {:else}
            {@const current = hover?.group === group.id && !hover.after ? frameAt(strip.frames, group.start + hover.ms) : null}
            <div class="film-frames-row">
              <span class="film-label dim" title={stripTitle(group, strip)}>{label} {@render sizeButton()}</span>
              <div class="film-frames">
                {#each strip.frames as frame, i (frame)}
                  <figure class="film-frame" class:current={frame === current} data-index={i}><img src={frame.src} alt="" draggable="false" style:height={`${sized.strip}px`} /><figcaption>{frame.at < group.start ? "start" : offsetText(frame.at - group.start)}{#if frame.page && frame.page !== "p1"} · page {frame.page.slice(1)}{/if}</figcaption></figure>
                {/each}
                {#if strip.after}<figure class="film-frame after" class:current={hover?.group === group.id && hover.after} data-after="" title={`After the end, ${offsetText(strip.after.at - group.start)}: ${AFTER_TITLE}`}><img src={strip.after.src} alt="The page after the end" draggable="false" style:height={`${sized.strip}px`} /><figcaption>{offsetText(strip.after.at - group.start)} · after the end</figcaption></figure>{/if}
              </div>
            </div>
          {/if}
        {/if}
        {#if hover?.group === group.id && hover.line !== null}<i class="film-line" style:left={`${hover.line}px`} style:top={`${hover.lineTop}px`}></i>{/if}
        {#if !collapsed}
          {#each shown(group.requests) as item (item)}
            {@const [method, head, tail] = splitName(item.name)}
            {@const browser = item.resourceType != null}
            {@const stream = browser && isStream(item)}
            <button class="sample ghost" class:with-diff={hasDiff} class:picked={picked === item} onclick={() => onPick(item, false)} ondblclick={() => { if (!browser) onNavigate(item); }} title={`${item.name}${browser ? ` · ${item.resourceType}` : ""} · ${item.status ? `HTTP ${item.status} · ` : ""}${item.aborted ? "Aborted after its response · " : ""}${ms(item.ms)}${stream ? " · A stream: its time ends at its response, and what it carried came after" : ""}${group.timed ? ` · Starts +${ms((item.startMs ?? group.start) - group.start)}` : ""}${browser ? " · Sent by the browser: no source location" : " · Double-click to open in the editor"}`}>
              <span class="mark" class:bad={!item.ok} class:aborted={item.ok && item.aborted} title={item.ok && item.aborted ? ABORTED_TEXT : undefined}>{!item.ok ? "✕" : item.aborted ? "⊘" : "✓"}</span>
              <span class="name" class:bad={!item.ok}>{#if stream}<span class="stream" role="img" aria-label="A stream">⇢</span>{/if}{#if method}<span class="method">{method}</span>{/if}<span class="head">{head}</span>{#if tail}<span class="tail">{tail}</span>{/if}</span>
              <span class="waterfall-cell"><TimingBar segments={phases(item)} total={item.ms} offset={group.timed ? (item.startMs ?? group.start) - group.start : 0} scale={group.span} compact label={ms(item.ms)} marks={lines} /></span>
              <span class="size dim" title={sizeTitle(item.received, item.responseStats?.decodedBytes)}>{sizeText(item.received)}</span>
              {#if hasDiff}<span class="diff" title={item.responseDiff == null ? "No comparable recorded response" : "Changed response lines"}>{item.responseDiff == null ? "—" : item.responseDiff > 0 && item.responseDiff < 0.1 ? "<0.1%" : item.responseDiff.toLocaleString(undefined, { maximumFractionDigits: 1 }) + "%"}</span>{/if}
            </button>
          {/each}
        {/if}
      </section>
    {/each}
    {#if running && paused}<div class="pad paused" role="status"><strong>Paused</strong> · {held || "the flow holds at its next step"} · {completed} completed</div>
    {:else if running}<div class="dim pad" role="status">{pending.length ? `Waiting for ${pending.length} request(s): ${pending.slice(0, 4).join(", ")}` : samples.length ? "Executing flow…" : phase} · {seconds.toFixed(0)} s · {completed} completed</div>{/if}
    {#if run === 0 && !running && samples.length === 0}<div class="dim pad">Validate runs the selected flows once and shows each request here.</div>
    {:else if !running}<div class="pad">{exitCode === 0 ? "Validation finished" : `Validation ended (exit ${exitCode ?? "unknown"})`}</div>
      {#if samples.length === 0}<div class="dim pad">Nothing ran. See the engine log for details.</div>{/if}
    {/if}
  </div>
  {#if hover}
    <div class="film-preview" style:left={`${hover.left}px`} style:top={`${hover.top}px`} style:width={`${sized.preview}px`} aria-hidden="true">
      {#if hover.frame}<img src={hover.frame.src} alt="" />{:else}<div class="film-none dim">No frame yet</div>{/if}
      <div class="film-caption">{offsetText(hover.ms)}{#if hover.after} · after the end{/if}{#if hover.frame && hover.frame.page && hover.frame.page !== "p1"} · page {hover.frame.page.slice(1)}{/if}</div>
    </div>
  {/if}
  {#if away}<button class="latest" onclick={toBottom} title="Follow the newest result again">↓ Newest</button>{/if}
</div>

<style>
  .vlist { position: relative; display: flex; flex-direction: column; height: 100%; min-height: 0; min-width: 0; }
  .tools { flex: none; display: flex; align-items: center; gap: 4px; padding: 2px 6px 2px 12px; border-bottom: 1px solid var(--line); font-size: 11px; }
  .tools button { font-size: 11px; padding: 1px 6px; }
  .spacer { flex: 1; }
  .rows { flex: 1; min-height: 0; overflow: auto; }
  .pad { padding: 14px; }
  .sample, .group-name { -webkit-user-select: text; user-select: text; }
  .waterfall-group { position: relative; padding-bottom: 4px; border-bottom: 1px solid var(--line); }
  .film-row { display: grid; grid-template-columns: 12px minmax(80px, 1fr) minmax(150px, 52%) 52px; gap: 8px; align-items: center; padding: 2px 12px 2px 30px; font-size: 11px; }
  .film-row.with-diff { grid-template-columns: 12px minmax(65px, 1fr) minmax(60px, 45%) 52px 48px; }
  .film-cell { min-width: 0; }
  .film-frames-row { padding: 4px 12px 6px 30px; font-size: 11px; }
  .film-frames { display: flex; gap: 6px; overflow-x: auto; padding: 4px 0 2px; }
  .film-frame { margin: 0; flex: none; display: flex; flex-direction: column; align-items: center; gap: 2px; cursor: crosshair; }
  .film-frame img { display: block; width: auto; border: 1px solid var(--line); border-radius: 3px; background: #fff; -webkit-user-drag: none; }
  .film-frame.after img { border-style: dashed; border-color: var(--accent); }
  .film-frame.current img { outline: 2px solid var(--accent); outline-offset: 1px; }
  .film-frame figcaption { font: 500 10px/1.3 var(--mono); color: var(--dim); font-variant-numeric: tabular-nums; white-space: nowrap; }
  .film-size { padding: 0 4px; font: 500 10px/16px var(--mono); border: 1px solid var(--line); border-radius: 3px; margin-left: 4px; }
  .film-after { grid-column: 4 / -1; display: flex; align-items: center; justify-content: center; cursor: crosshair; }
  .film-after img { max-height: 100%; max-width: 100%; object-fit: contain; border: 1px dashed var(--accent); border-radius: 2px; box-sizing: border-box; background: #fff; -webkit-user-drag: none; }
  .film-line { position: absolute; bottom: 0; width: 1px; margin-left: -0.5px; background: var(--text); opacity: 0.6; pointer-events: none; z-index: 1; }
  .film-preview { position: absolute; z-index: 3; pointer-events: none; background: var(--panel); border: 1px solid var(--line); border-radius: 6px; padding: 4px; box-shadow: 0 6px 20px #0006; box-sizing: content-box; }
  .film-preview img { display: block; width: 100%; height: auto; border-radius: 3px; background: #fff; }
  .film-none { height: 90px; display: flex; align-items: center; justify-content: center; }
  .film-caption { padding: 3px 2px 0; font: 500 11px/1.3 var(--mono); color: var(--dim); font-variant-numeric: tabular-nums; }
  .waterfall-group.collapsed { padding-bottom: 0; }
  .flow { padding: 8px 12px; background: var(--raised); border-left: 3px solid var(--accent); font-weight: 600; color: var(--dim); font-size: 11px; text-transform: uppercase; letter-spacing: 0.05em; }
  .group-heading { display: flex; align-items: stretch; }
  .group-heading.picked { background: var(--select); }
  .twist { flex: none; width: 24px; justify-content: center; padding: 3px 0 3px 6px; border-radius: 0; color: var(--dim); font-size: 11px; }
  .group-name { flex: 1; min-width: 0; display: flex; align-items: baseline; gap: 6px; padding: 3px 12px 3px 2px; text-align: left; border-radius: 0; }
  .group-name:disabled { opacity: 1; color: var(--text); }
  .group-name strong { flex: 0 1 auto; min-width: 8ch; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .summary { flex: 0 1 auto; min-width: 0; margin-left: auto; padding-left: 12px; font-size: 11px; font-variant-numeric: tabular-nums; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .waterfall-cell { min-width: 0; }
  .sample { width: 100%; border-radius: 0; display: grid; grid-template-columns: 12px minmax(80px, 1fr) minmax(150px, 52%) 52px; gap: 8px; align-items: center; padding: 2px 12px 2px 30px; font-size: 12px; content-visibility: auto; contain-intrinsic-size: auto 22px; }
  .sample.with-diff { grid-template-columns: 12px minmax(65px, 1fr) minmax(60px, 45%) 52px 48px; }
  .diff, .diff-heading, .size { text-align: right; font-variant-numeric: tabular-nums; }
  .size { font-size: 11px; white-space: nowrap; }
  .diff-heading { position: sticky; top: 0; z-index: 1; background: var(--panel); padding: 0 12px 2px; color: var(--dim); font-size: 11px; }
  .sample:hover { background: var(--raised); border-color: transparent; }
  .sample.picked { background: var(--select); }
  .mark { color: var(--ok); width: 12px; flex: none; }
  .mark.live { color: var(--dim); }
  .mark.aborted { color: var(--warn); }
  .bad { color: var(--bad); }
  .name { flex: 1; min-width: 0; display: flex; align-items: baseline; text-align: left; overflow: hidden; white-space: nowrap; }
  .method { flex: none; white-space: pre; }
  .head { flex: 0 1 auto; min-width: 1.5ch; overflow: hidden; text-overflow: ellipsis; }
  .tail { flex: 0 0 auto; max-width: 75%; overflow: hidden; text-overflow: ellipsis; }
  .shot { flex: none; color: var(--dim); font-size: 11px; }
  .stream { flex: none; margin-right: 4px; color: var(--dim); font-size: 11px; }
  .logged { flex: none; padding: 0 5px; border-radius: 999px; font-size: 10px; color: var(--warn); background: color-mix(in srgb, var(--warn) 18%, transparent); }
  .logged.errors { color: var(--bad); background: color-mix(in srgb, var(--bad) 18%, transparent); }
  .legend { display: inline-flex; align-items: center; gap: 3px; margin-left: 8px; }
  .legend i { width: 2px; height: 10px; }
  .paused { color: var(--warn); }
  .paused strong { color: var(--text); }
  .latest { position: absolute; left: 50%; bottom: 10px; transform: translateX(-50%); font-size: 11px; padding: 3px 10px; border-radius: 999px; background: var(--accent); border-color: var(--accent); color: var(--accent-text); box-shadow: 0 4px 14px #0005; }
</style>
