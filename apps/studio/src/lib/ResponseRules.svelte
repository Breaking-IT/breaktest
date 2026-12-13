<script lang="ts">
  // The Assertions or the Extractors tab of a request: the request's checks or extractors in
  // plain words, each tested against a response Studio has (the recording, or the request's
  // last validation response), and a guided builder beside that response. Picking a part of
  // the response fills the builder in; every change of the builder is tested at once. Writing
  // goes through the caller (the form's own edit paths), only when the user adds or saves.
  import { getContext, untrack } from "svelte";
  import { SvelteMap } from "svelte/reactivity";
  import { extractionHint, extractionLabel, extractionProblem, extractorReports, slowExtraction, timedExtractor, type ExtractorReports, type TimedPreview, type ExtractionTime } from "./extractor-timing";
  import Dropdown from "./Dropdown.svelte";
  import ResponsePick from "./ResponsePick.svelte";
  import {
    ASSERT_TARGETS, EXTRACT_FROM, EXTRACT_KINDS, assertOps, assertProblem, assertionFromDraft, canJsonPath, draftFromAssertion, draftFromExtractor,
    emptyAssertDraft, emptyExtractDraft, expressionFor, extractProblem, extractorFromDraft, fixDraft, isText, proposeAssertion, proposeExtractor,
    type AssertDraft, type ExtractDraft, type PickedPart,
  } from "./rule-builder";
  import { defaultStatusProblem, describeCheck, describeExtractor, listUse, previewCheck, splitHeader, type Assertion, type Extractor, type Place, type PreviewResponse } from "./rule-preview";
  import { variableReference, type LiteralAccess } from "./literal-use";

  let {
    kind, checks = [], extractors = [], responses, onAddCheck, onSetCheck, onRemoveCheck, onSetExtractor, onRemoveExtractor,
    literals, pending = null, onPendingDone = () => {}, onEditAsForm,
  }: {
    kind: "assert" | "extract";
    checks?: unknown[];
    extractors?: [string, unknown][];
    /** The responses to test against, the recording first. */
    responses: PreviewResponse[];
    onAddCheck: (value: Assertion) => void;
    onSetCheck: (index: number, value: Assertion) => void;
    onRemoveCheck: (index: number) => void;
    /** Adds (`from` null) or replaces the extractor `from`, under `name`. */
    onSetExtractor: (from: string | null, name: string, value: Extractor) => void;
    onRemoveExtractor: (name: string) => void;
    literals?: LiteralAccess;
    /** A pick handed over by the right-click menu; `n` counts the hand-overs. */
    pending?: { tab: "Assertions" | "Extractors"; pick: PickedPart; n: number } | null;
    /** The pending pick was taken: it is not taken again. */
    onPendingDone?: () => void;
    onEditAsForm: () => void;
  } = $props();

  // ---- The response tested against ---------------------------------------------------------
  let chosenSource = $state<"recorded" | "validation" | null>(null);
  const response = $derived(responses.find((r) => r.source === chosenSource) ?? responses[0] ?? null);

  // ---- The builder -------------------------------------------------------------------------
  /** The builder: closed, a new rule, or the rule at `index` (checks) / `name` (extractors). */
  let open = $state<null | { index: number | null; name: string | null }>(null);
  let adraft = $state<AssertDraft>(emptyAssertDraft());
  let xdraft = $state<ExtractDraft>(emptyExtractDraft());
  let lastPick = $state<PickedPart | null>(null);
  let notice = $state<{ ok: boolean; text: string; undo?: boolean } | null>(null);
  let builder = $state<HTMLFormElement>();

  const names = $derived(extractors.map(([name]) => name));
  const taken = $derived(names.filter((name) => name !== open?.name));
  const aProblem = $derived(kind === "assert" && open ? assertProblem(adraft) : null);
  const xProblem = $derived(kind === "extract" && open ? extractProblem(xdraft, taken) : null);
  const aPreview = $derived(kind === "assert" && open && response && !aProblem ? previewCheck(assertionFromDraft(adraft), response) : null);
  const savedName = $derived(open?.name ?? null);
  /** The builder shows the extractor as it is written (both read the same way). */
  const savedUnchanged = $derived.by(() => {
    const stored = savedName ? extractors.find(([n]) => n === savedName) : undefined;
    return !!stored && savedName === xdraft.name && JSON.stringify(extractorFromDraft(draftFromExtractor(stored[0], stored[1]))) === JSON.stringify(extractorFromDraft(xdraft));
  });

  const reports = getContext<ExtractorReports | undefined>(extractorReports);
  const times = new SvelteMap<TimedPreview, ExtractionTime>();
  const timeFor = (p?: TimedPreview | null) => p && times.get(p);
  function schedule(previews: (TimedPreview | null)[], delay: number) {
    // Give the editor a chance to paint between extractors and cancel superseded drafts.
    const queue = previews.filter(p => p?.measure);
    let timer: ReturnType<typeof setTimeout>;
    function next() {
      const p = queue.shift();
      if (p?.measure) times.set(p, { us: p.measure() });
      if (queue.length) timer = setTimeout(next, 0);
    }
    if (queue.length) timer = setTimeout(next, delay);
    return () => {
      clearTimeout(timer);
      for (const p of previews) if (p) times.delete(p);
    };
  }
  const previews = $derived(extractors.map(([name, item]) =>
    response ? timedExtractor(name, item as Extractor, response) : null));
  const draftRule = $derived(kind === "extract" && open && !savedUnchanged ? extractorFromDraft(xdraft) : null);
  const draftPreview = $derived(draftRule && response && !xProblem
    ? timedExtractor(xdraft.name || "value", draftRule, response) : null);
  const xPreview = $derived(savedUnchanged ? previews[names.indexOf(xdraft.name)] : draftPreview);
  $effect(() => schedule(previews, 0));
  $effect(() => draftPreview ? schedule([draftPreview], 80) : undefined);

  // Problems belong to saved rules. Unsaved changes only affect the editor.
  const warnings = $derived.by(() => {
    const request = reports?.request;
    return previews.map((preview, i) => {
      const time = timeFor(preview);
      return request && time && slowExtraction(time)
        ? extractionProblem(request.node, request.file, names[i], time) : null;
    });
  });
  $effect(() => {
    if (kind !== "extract" || !reports?.request || !response) return;
    const { node } = reports.request;
    const problems = warnings.filter(p => p !== null);
    untrack(() => reports.report(node, problems));
  });
  const marks = $derived.by((): { place: Place; cls: "chosen" | "match" | "tested" }[] => {
    if (aPreview) return aPreview.conds.flatMap((c) => (c.place ? [{ place: c.place, cls: "tested" as const }] : []));
    if (xPreview) return xPreview.found.slice(0, 500).flatMap((f, i) => (f.place ? [{ place: f.place, cls: i === xPreview.chosen || (xPreview.which === "all") ? "chosen" as const : "match" as const }] : []));
    return [];
  });
  /** The value an extractor takes, when it is one a later request could send. */
  let searchOverride = $state<string | null>(null);
  let listIndex = $state(0);
  const index = $derived(xdraft.which === "all" ? listIndex : undefined);
  const extracted = $derived(index !== undefined ? xPreview?.list?.[index] : xPreview?.value);
  const literal = $derived(searchOverride ?? extracted ?? "");
  const uses = $derived(literal && literals ? literals.find(literal) : []);
  const useCount = $derived(uses.reduce((n, u) => n + u.count, 0));
  function focusBuilder() { queueMicrotask(() => builder?.querySelector<HTMLElement>("[data-first]")?.focus()); }
  function newRule() {
    notice = null; lastPick = null; searchOverride = null; listIndex = 0;
    if (kind === "assert") { adraft = emptyAssertDraft("status"); if (response) adraft.value = String(response.status); open = { index: null, name: null }; }
    else { xdraft = emptyExtractDraft(uniqueVariable("value")); open = { index: null, name: null }; }
    focusBuilder();
  }
  function uniqueVariable(base: string) { let name = base; for (let n = 2; names.includes(name); n++) name = `${base}${n}`; return name; }
  function editCheck(index: number) {
    const draft = draftFromAssertion(checks[index]);
    notice = null; lastPick = null; searchOverride = null; listIndex = 0;
    if (!draft) { notice = { ok: false, text: "This check has more than one condition; edit it as a form." }; return; }
    adraft = draft; open = { index, name: null }; focusBuilder();
  }
  function editExtractor(name: string) {
    if (open?.name === name) { focusBuilder(); return; }
    const found = extractors.find(([n]) => n === name);
    if (!found) return;
    notice = null; lastPick = null; searchOverride = null; listIndex = 0;
    xdraft = draftFromExtractor(name, found[1]); open = { index: null, name }; focusBuilder();
  }
  function close() { open = null; lastPick = null; }

  function onPick(pick: PickedPart) {
    lastPick = pick; notice = null; searchOverride = null; listIndex = 0;
    if (kind === "assert") {
      const proposal = proposeAssertion(pick);
      if (!proposal) { notice = { ok: false, text: "Nothing to check in that selection." }; return; }
      adraft = proposal;
      open ??= { index: null, name: null };
    } else {
      const proposal = proposeExtractor(pick, taken);
      if (!proposal) { notice = { ok: false, text: "Nothing to extract from that selection." }; return; }
      // An extractor being edited keeps its name and its options; only the source changes.
      xdraft = open?.name ? { ...xdraft, from: proposal.from, kind: proposal.kind, expression: proposal.expression, left: proposal.left, right: proposal.right, group: proposal.group, useTemplate: false } : proposal;
      open ??= { index: null, name: null };
    }
  }
  // A pick from the right-click menu.
  $effect(() => {
    const p = pending;
    if (!p || p.tab !== (kind === "assert" ? "Assertions" : "Extractors")) return;
    untrack(() => { onPick(p.pick); onPendingDone(); });
  });

  function setKind(next: string) {
    const k = next as ExtractDraft["kind"];
    const filled = lastPick ? expressionFor(k, lastPick) : null;
    xdraft = { ...xdraft, kind: k, ...(filled ?? (k === xdraft.kind ? {} : { expression: k === "jsonpath" ? "$." : "" })), ...(k === "css" && xdraft.kind !== "css" ? { group: "" } : k === "regex" && xdraft.kind !== "regex" ? { group: "1" } : {}) };
  }
  function save(event?: Event) {
    event?.preventDefault();
    if (!open) return;
    if (kind === "assert") {
      if (aProblem) return;
      const value = assertionFromDraft(adraft);
      if (open.index === null) onAddCheck(value); else onSetCheck(open.index, value);
      notice = { ok: true, text: open.index === null ? `Added: ${describeCheck(value)}.` : "Saved." };
      open = null;
    } else {
      if (xProblem) return;
      const added = open.name === null;
      onSetExtractor(open.name, xdraft.name, extractorFromDraft(xdraft));
      notice = { ok: true, text: open.name === null ? `Extractor ${xdraft.name} added.` : "Saved." };
      // Stays open on the saved extractor: its value can now be used in later requests.
      open = { index: null, name: xdraft.name };
      if (added) literals?.review?.(xdraft.name, literal, index);
    }
  }
  function remove() {
    if (!open) return;
    if (kind === "assert" && open.index !== null) onRemoveCheck(open.index);
    if (kind === "extract" && open.name !== null) onRemoveExtractor(open.name);
    notice = { ok: true, text: "Removed." };
    open = null;
  }
  function useVariable() {
    if (!literals || !literal || !savedName || !savedUnchanged) return;
    const done = literals.replace(literal, savedName, index);
    notice = { ok: done.ok, text: done.message, undo: done.ok };
  }
  function undoUse() { if (!literals) return; const done = literals.undo(); notice = { ok: done.ok, text: done.message }; }
  function keys(event: KeyboardEvent) { if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); close(); } }

  const headerNames = $derived(response ? [...new Set(response.headers.map((line) => splitHeader(line)[0].toLowerCase()))] : []);
  const badge = (pass: boolean | null | undefined) => (pass === true ? "pass" : pass === false ? "fail" : "unknown");
  const short = (text: string, max = 70) => (text.length > max ? `${text.slice(0, max - 1)}…` : text);
  const matchLabel = (which: ExtractDraft["which"], n: string) => which === "n" ? `match ${n}` : which;
</script>

{#snippet timing(p: TimedPreview, slow: boolean)}
  {@const time = timeFor(p)}
  {#if time}
    <span class="timing mono" class:unknown={slow} title="Estimated time per extraction in this editor preview">{extractionLabel(time)}</span>
  {:else if p.measure}
    <span class="timing mono">Measuring…</span>
  {/if}
{/snippet}

<div class="rules">
  <div class="side">
    <div class="source" role="group" aria-label="Response tested against">
      {#if response}
        <span class="dim">Tested against</span>
        {#if responses.length > 1}
          {#each responses as r}<button class="seg" class:on={r === response} aria-pressed={r === response} onclick={() => (chosenSource = r.source)}>{r.label}</button>{/each}
        {:else}<strong>{response.label}</strong>{/if}
        <span class="mono dim">{response.status}{response.ms !== null ? ` · ${Math.round(response.ms)} ms` : ""}</span>
      {:else}
        <span class="dim">No recorded or validation response for this request: rules are written but not tested. Validate the plan to test them against a live response.</span>
      {/if}
    </div>

    {#if kind === "assert"}
      {#if response && defaultStatusProblem(checks as Assertion[], response)}<p class="warn">Without a status check this response fails: status {response.status}. Add a status check to accept it.</p>{/if}
      <ul class="list" aria-label="Assertions">
        {#each checks as item, i}
          {@const p = response ? previewCheck(item as Assertion, response) : null}
          {@const failed = p?.conds.find((c) => c.pass === false)}
          <li class:active={open?.index === i}>
            <button class="row" onclick={() => editCheck(i)} title="Edit in the builder">
              {#if p}<span class="badge {badge(p.pass)}" aria-label={badge(p.pass)}>{p.pass === true ? "✓" : p.pass === false ? "✕" : "?"}</span>{/if}
              <span class="words">{describeCheck(item as Assertion)}</span>
              {#if failed}<span class="actual bad">{short(failed.message ?? "")}</span>{:else if p?.conds[0]?.actual}<span class="actual dim">saw {short(p.conds[0].actual, 40)}</span>{/if}
            </button>
          </li>
        {:else}<li class="empty dim">No assertions yet. Without one, a 4xx or 5xx status fails the request.</li>{/each}
      </ul>
    {:else}
      <ul class="list" aria-label="Extractors">
        {#each extractors as [name, item], i}
          {@const editing = open?.name === name && draftRule}
          {@const p = editing ? draftPreview : previews[i]}
          {@const time = timeFor(p)}
          {@const problem = !editing && warnings[i]}
          {@const slow = time && slowExtraction(time) && !(problem && reports?.hidden(problem))}
          <li class:active={open?.name === name}>
            <button class="row" onclick={() => editExtractor(name)} title="Edit in the builder">
              {#if p}<span class="badge {p.error || p.problem ? 'fail' : p.unavailable ? 'unknown' : 'pass'}">{p.error || p.problem ? "✕" : p.unavailable ? "?" : "✓"}</span>{/if}
              <span class="words">{editing ? describeExtractor(xdraft.name, editing) : describeExtractor(name, item as Extractor)}</span>
              {#if p?.list}<span class="actual mono">= [{p.list.length} value{p.list.length === 1 ? "" : "s"}]{p.usedDefault ? " (default)" : ""}</span>{:else if p?.value !== null && p?.value !== undefined}<span class="actual mono">= {short(p.value, 50)}{p.usedDefault ? " (default)" : ""}</span>{:else if p?.problem || p?.error}<span class="actual bad">{short(p.error ?? p.problem ?? "")}</span>{/if}
              {#if p}{@render timing(p, !!slow)}{/if}
            </button>
            {#if slow}<p class="warn" role="status">This extractor took over 1 ms. {extractionHint}</p>{/if}
          </li>
        {:else}<li class="empty dim">No extractors yet. Pick a value in the response to make one.</li>{/each}
      </ul>
    {/if}

    <div class="actions">
      {#if !open}<button class="primary" onclick={newRule}>{kind === "assert" ? "+ New assertion" : "+ New extractor"}</button>{/if}
      <button class="ghost" onclick={onEditAsForm} title="The full form, for everything the builder does not cover">Edit as form</button>
    </div>
    {#if notice}<p class="notice" class:bad={!notice.ok} role="status">{notice.text}{#if notice.undo}<button class="ghost" onclick={undoUse}>Undo</button>{/if}</p>{/if}

    {#if open && kind === "assert"}
      <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
      <form class="builder" bind:this={builder} onsubmit={save} onkeydown={keys} aria-label="Assertion builder">
        <h5>{open.index === null ? "New assertion" : `Assertion ${open.index + 1}`}</h5>
        <div class="step"><span class="label">Check</span>
          <Dropdown aria-label="What to check" value={adraft.target} options={ASSERT_TARGETS} onchange={(v) => { adraft = fixDraft({ ...adraft, target: v as AssertDraft["target"] }); }} />
        </div>
        {#if adraft.target === "header"}
          <div class="step"><span class="label">Header</span><input data-first list="rule-header-names" class="mono" bind:value={adraft.header} placeholder="content-type" spellcheck="false" aria-label="Header name" /></div>
          <datalist id="rule-header-names">{#each headerNames as h}<option value={h}></option>{/each}</datalist>
        {:else if adraft.target === "variable"}
          <div class="step"><span class="label">Variable</span><input data-first class="mono" bind:value={adraft.variable} placeholder="token" spellcheck="false" aria-label="Variable name" /></div>
        {/if}
        {#if isText(adraft.target) && canJsonPath(adraft.target)}
          <div class="step"><span class="label">Source</span>
            <Dropdown aria-label="Source" value={adraft.source} options={[{ value: "whole", label: "Whole text" }, { value: "jsonpath", label: "JSONPath" }]} onchange={(v) => { adraft = fixDraft({ ...adraft, source: v as AssertDraft["source"] }); }} />
            {#if adraft.source === "jsonpath"}<input class="mono grow" bind:value={adraft.path} placeholder="$.data.id" spellcheck="false" aria-label="JSONPath" />{/if}
          </div>
        {/if}
        <div class="step"><span class="label">Condition</span>
          <label class="check"><input type="checkbox" bind:checked={adraft.negate} /> not</label>
          <Dropdown aria-label="Condition" value={adraft.op} options={assertOps(adraft)} onchange={(v) => { adraft = { ...adraft, op: v as AssertDraft["op"] }; }} />
        </div>
        {#if adraft.target === "size"}
          <div class="step"><span class="label">Limits</span><input class="mono" bind:value={adraft.min} placeholder="min, e.g. 100" aria-label="Minimum size" /><input class="mono" bind:value={adraft.max} placeholder="max, e.g. 2MB" aria-label="Maximum size" /></div>
        {:else if adraft.op !== "exists"}
          <div class="step"><span class="label">{adraft.target === "status" ? "Codes" : adraft.op === "matches" ? "Regex" : adraft.target === "duration" ? "Time" : "Value"}</span>
            <input data-first={adraft.target === "status" || adraft.target === "body" || adraft.target === "duration" ? true : undefined} class="mono grow" bind:value={adraft.value} spellcheck="false" aria-label="Expected value" placeholder={adraft.target === "status" ? "200, 2xx or 200, 204" : adraft.target === "duration" ? "2s" : adraft.op === "matches" ? "regular expression" : "text"} />
          </div>
        {/if}
        {#if aProblem}<p class="problem">{aProblem}</p>{/if}
        {#if aPreview}
          <div class="result" aria-live="polite">
            <strong class={badge(aPreview.pass)}>{aPreview.pass === true ? "Passes" : aPreview.pass === false ? "Fails" : "Cannot tell here"}</strong> on the {response?.label.toLowerCase()}
            <ul>{#each aPreview.conds as c}<li><span class="badge {badge(c.pass)}">{c.pass === true ? "✓" : c.pass === false ? "✕" : "?"}</span> {c.words} <span class="dim">— saw</span> <span class="mono">{short(c.actual || "—", 120)}</span>{#if c.message}<div class="msg">{c.message}</div>{/if}{#each c.notes as note}<div class="note">{note}</div>{/each}</li>{/each}</ul>
          </div>
        {/if}
        <div class="buttons">
          {#if open.index !== null}<button type="button" class="ghost danger" onclick={remove}>Delete</button>{/if}
          <span class="grow"></span>
          <button type="button" class="ghost" onclick={close}>Cancel</button>
          <button type="submit" class="primary" disabled={!!aProblem}>{open.index === null ? "Add assertion" : "Save"}</button>
        </div>
      </form>
    {:else if open && kind === "extract"}
      <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
      <form class="builder" bind:this={builder} onsubmit={save} onkeydown={keys} aria-label="Extractor builder">
        <h5>{open.name === null ? "New extractor" : `Extractor ${open.name}`}</h5>
        <div class="step"><span class="label">Variable</span><input data-first class="mono grow" bind:value={xdraft.name} spellcheck="false" aria-label="Variable name" /></div>
        {#if literals && open.name !== null}
          <div class="uses" role="group" aria-label="Search and replace in later samplers">
            <h5>Search later samplers</h5>
            {#if xdraft.which === "all"}
              <label class="step">List index <input type="number" min="0" step="1" class="small" bind:value={listIndex} oninput={() => searchOverride = null} /></label>
            {/if}
            <label class="step">Find <input class="mono grow" placeholder="Value sent by later samplers" value={literal} oninput={e => { searchOverride = e.currentTarget.value; notice = null; }} onkeydown={e => { if (e.key === "Enter") e.preventDefault(); }} /></label>
            {#if literal}
              <div role="status">{useCount} {useCount === 1 ? "match" : "matches"} in {uses.length} later {uses.length === 1 ? "sampler" : "samplers"}</div>
              {#if uses.length}
                <details><summary>Matching samplers</summary><ul>{#each uses as u}<li>{u.label} <span class="dim">line {u.line} · {u.count}×</span></li>{/each}</ul></details>
              {/if}
            {/if}
            {#if literals.review}<button type="button" disabled={!savedUnchanged} onclick={() => literals?.review?.(xdraft.name, literal, index)}>Review matches…</button>{/if}
            <button type="button" disabled={!savedUnchanged || !useCount || (xdraft.which === "all" && (!Number.isSafeInteger(index) || listIndex < 0))} title={savedUnchanged ? undefined : "Save the extractor first"} onclick={useVariable}>Replace with {variableReference(open.name, index)}</button>
          </div>
        {/if}
        <div class="step"><span class="label">From</span>
          <Dropdown aria-label="Source" value={xdraft.from} options={EXTRACT_FROM} onchange={(v) => { xdraft = { ...xdraft, from: v as ExtractDraft["from"] }; }} />
          {#if xdraft.from === "variable"}<input class="mono" bind:value={xdraft.variable} placeholder="variable" aria-label="Variable to read" />{/if}
        </div>
        <div class="step"><span class="label">How</span><Dropdown aria-label="Extractor kind" value={xdraft.kind} options={EXTRACT_KINDS} onchange={setKind} /></div>
        {#if xdraft.kind === "regex"}
          <div class="step">
            <span class="label">Regex</span>
            <input class="mono grow" bind:value={xdraft.expression} spellcheck="false" aria-label="Regular expression" />
            {#if xPreview}
              {@const time = timeFor(xPreview)}
              {@render timing(xPreview, !!time && slowExtraction(time))}
            {/if}
          </div>
          <div class="step"><span class="label">Value</span>
            <label class="check"><input type="checkbox" bind:checked={xdraft.useTemplate} /> template</label>
            {#if xdraft.useTemplate}<input class="mono" bind:value={xdraft.template} placeholder="$1$-$2$" aria-label="Template" />{:else}<span class="dim">group</span><input class="mono small" bind:value={xdraft.group} aria-label="Group" />{/if}
          </div>
        {:else if xdraft.kind === "jsonpath" || xdraft.kind === "header" || xdraft.kind === "css" || xdraft.kind === "xpath"}
          <div class="step"><span class="label">{xdraft.kind === "jsonpath" ? "JSONPath" : xdraft.kind === "header" ? "Header" : xdraft.kind === "css" ? "Selector" : "XPath"}</span>
            <input class="mono grow" list={xdraft.kind === "header" ? "rule-header-names-x" : undefined} bind:value={xdraft.expression} spellcheck="false" aria-label="Expression" />
          </div>
          {#if xdraft.kind === "header"}<datalist id="rule-header-names-x">{#each headerNames as h}<option value={h}></option>{/each}</datalist>{/if}
          {#if xdraft.kind === "css"}<div class="step"><span class="label">Attribute</span><input class="mono" bind:value={xdraft.group} placeholder="the text when empty" aria-label="Attribute" /></div>{/if}
          {#if xdraft.kind === "xpath"}<div class="step"><span class="label"></span><label class="check"><input type="checkbox" bind:checked={xdraft.fragment} /> take the node as XML</label></div>{/if}
        {:else if xdraft.kind === "boundary"}
          <div class="step"><span class="label">Between</span><input class="mono grow" bind:value={xdraft.left} placeholder="left" aria-label="Left boundary" /><input class="mono grow" bind:value={xdraft.right} placeholder="right" aria-label="Right boundary" /></div>
        {/if}
        <div class="step"><span class="label">Match</span>
          <Dropdown aria-label="Which match" value={xdraft.which} options={[{ value: "first", label: "First" }, { value: "n", label: "Number…" }, { value: "all", label: "All (a list)" }, { value: "random", label: "Random" }]} onchange={(v) => { xdraft = { ...xdraft, which: v as ExtractDraft["which"] }; }} />
          {#if xdraft.which === "n"}<input class="mono small" bind:value={xdraft.n} aria-label="Match number" />{/if}
        </div>
        <div class="step"><span class="label">If none</span>
          <label class="check"><input type="checkbox" bind:checked={xdraft.hasDefault} /> default</label>
          {#if xdraft.hasDefault}<input class="mono" bind:value={xdraft.default} placeholder="(empty)" aria-label="Default value" />{/if}
          <Dropdown aria-label="Required" value={xdraft.required} options={[{ value: "auto", label: xdraft.hasDefault ? "Use the default" : "Fail the request", hint: "the engine's default" }, { value: "yes", label: "Fail the request" }, { value: "no", label: "Leave the variable as it was" }]} onchange={(v) => { xdraft = { ...xdraft, required: v as ExtractDraft["required"] }; }} />
        </div>
        {#if xProblem}<p class="problem">{xProblem}</p>{/if}
        {#if xPreview}
          <div class="result" aria-live="polite">
            {#if xPreview.error}<strong class="fail">Invalid</strong> {xPreview.error}
            {:else if xPreview.unavailable}<strong class="unknown">Not previewed</strong> {xPreview.unavailable}
            {:else}
              {#if !savedUnchanged}
                {@const time = timeFor(xPreview)}
                {#if xdraft.kind !== "regex"}{@render timing(xPreview, !!time && slowExtraction(time))}{/if}
                {#if !open.name && time && slowExtraction(time)}<p class="warn">This extractor took over 1 ms. {extractionHint}</p>{/if}
              {/if}
              {#if xPreview.list !== null}
                {@const use = listUse(xdraft.name || "value")}
                <div><span class="dim">{xdraft.name || "value"} =</span> <span class="dim">a list of {xPreview.list.length} value{xPreview.list.length === 1 ? "" : "s"}{xPreview.usedDefault ? " (the default)" : ""}</span></div>
                {#if xPreview.problem}<p class="msg">{xPreview.problem}: the request would fail.</p>{/if}
                {#if xPreview.list.length}
                  <ol class="matches list-uses" aria-label="The list in code">{#each xPreview.list.slice(0, 50) as value, i}<li><code class="dim">{use.element(i)}</code> <code>{short(value, 100)}</code></li>{/each}</ol>
                  {#if xPreview.list.length > 50}<p class="dim">… and {xPreview.list.length - 50} more.</p>{/if}
                {/if}
                <p class="dim hint">Use it as {use.hint}</p>
              {:else}
              <div><span class="dim">{xdraft.name || "value"} =</span> {#if xPreview.value !== null}<code class="value">{short(xPreview.value, 300)}</code>{#if xPreview.usedDefault}<span class="dim"> (the default)</span>{/if}{:else}<span class="dim">(unset)</span>{/if}</div>
              {#if xPreview.problem}<p class="msg">{xPreview.problem}: the request would fail.</p>{/if}
              <div class="dim">{xPreview.found.length} match{xPreview.found.length === 1 ? "" : "es"}{xPreview.found.length ? `; taking ${matchLabel(xdraft.which, xdraft.n)}` : ""}</div>
              {#if xPreview.found.length > 1 || (xPreview.found.length && xdraft.which === "n")}
                <ol class="matches">{#each xPreview.found.slice(0, 50) as f, i}<li class:taken={i === xPreview.chosen}><button type="button" class="ghost" title="Take this match" onclick={() => { xdraft = { ...xdraft, which: i === 0 ? "first" : "n", n: String(i + 1) }; }}>{i + 1}</button><code>{short(f.value, 100)}</code></li>{/each}</ol>
                {#if xPreview.found.length > 50}<p class="dim">… and {xPreview.found.length - 50} more.</p>{/if}
              {/if}
              {/if}
            {/if}
            {#each xPreview.notes as note}<div class="note">{note}</div>{/each}
          </div>
        {/if}
        <div class="buttons">
          {#if open.name !== null}<button type="button" class="ghost danger" onclick={remove}>Delete</button>{/if}
          <span class="grow"></span>
          <button type="button" class="ghost" onclick={close}>{open.name !== null && savedUnchanged ? "Close" : "Cancel"}</button>
          <button type="submit" class="primary" disabled={!!xProblem || savedUnchanged}>{open.name === null ? "Add extractor" : "Save"}</button>
        </div>
      </form>
    {/if}
  </div>
  {#if response}
    <div class="view"><ResponsePick {response} {marks} {onPick} /></div>
  {/if}
</div>

<style>
  .rules { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); gap: 14px; align-items: start; }
  @container (max-width: 760px) { .rules { grid-template-columns: minmax(0, 1fr); } }
  .side { display: flex; flex-direction: column; gap: 8px; min-width: 0; }
  .view { position: sticky; top: 0; min-width: 0; }
  .source { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; font-size: 12px; }
  .seg { padding: 2px 8px; font-size: 12px; border-radius: 5px; }
  .seg.on { background: var(--select); color: var(--accent); border-color: var(--accent); }
  .list { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 3px; }
  .list li.active .row { border-color: var(--accent); }
  .row { display: flex; flex-wrap: wrap; align-items: baseline; gap: 6px; width: 100%; text-align: left; padding: 6px 8px; border: 1px solid var(--line); border-radius: 6px; background: var(--bg); font-size: 12px; }
  .row:hover { background: var(--raised); }
  .words { flex: 1 1 200px; overflow-wrap: anywhere; }
  .actual { font-size: 11px; overflow-wrap: anywhere; flex: 0 1 auto; min-width: 0; max-width: 45%; }
  .timing { font-size: 11px; white-space: nowrap; margin: 0 0 0 auto; color: var(--dim); }
  .timing.unknown { color: var(--warn); }
  .empty { padding: 10px; border: 1px dashed var(--line); border-radius: 6px; font-size: 12px; }
  .badge { display: inline-block; min-width: 16px; text-align: center; border-radius: 8px; font-size: 11px; font-weight: 700; }
  .pass { color: var(--ok); }
  .fail, .bad { color: var(--bad); }
  .unknown { color: var(--warn); }
  .actions { display: flex; gap: 8px; align-items: center; }
  .notice { margin: 0; font-size: 12px; color: var(--ok); display: flex; gap: 8px; align-items: center; }
  .notice.bad { color: var(--bad); }
  .warn { margin: 0; padding: 6px 8px; border-radius: 6px; font-size: 12px; background: color-mix(in srgb, var(--warn) 12%, transparent); }
  .builder { display: flex; flex-direction: column; gap: 7px; padding: 10px; border: 1px solid var(--accent); border-radius: 8px; background: var(--raised); }
  .builder h5 { margin: 0 0 2px; font-size: 12px; }
  .step { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
  .label { width: 72px; flex: none; color: var(--dim); font-size: 12px; }
  .step input { font-size: 12px; min-width: 0; }
  .grow { flex: 1 1 140px; }
  .small { width: 56px; }
  .check { display: inline-flex; align-items: center; gap: 4px; font-size: 12px; }
  .problem { margin: 0; color: var(--warn); font-size: 12px; }
  .result { font-size: 12px; padding: 8px; border-radius: 6px; background: var(--bg); border: 1px solid var(--line); overflow-wrap: anywhere; }
  .result ul { list-style: none; margin: 6px 0 0; padding: 0; display: flex; flex-direction: column; gap: 4px; }
  .msg { color: var(--bad); margin: 2px 0 0; font-size: 11px; }
  .note { color: var(--dim); font-size: 11px; margin-top: 2px; }
  .value { font-family: var(--mono); background: color-mix(in srgb, var(--ok) 14%, transparent); padding: 0 3px; border-radius: 3px; }
  .matches { margin: 6px 0 0; padding: 0; list-style: none; max-height: 160px; overflow: auto; }
  .matches li { display: flex; gap: 6px; align-items: baseline; }
  .matches li.taken code { background: color-mix(in srgb, var(--ok) 14%, transparent); }
  .matches button { font-size: 11px; padding: 0 6px; min-width: 28px; }
  .hint { margin: 6px 0 0; }
  .uses { font-size: 12px; padding: 8px; border-radius: 6px; border: 1px dashed var(--line); }
  .uses ul { margin: 4px 0 6px; padding-left: 18px; }
  .buttons { display: flex; gap: 6px; align-items: center; }
  .danger { color: var(--bad); }
  .mono, code { font-family: var(--mono); }
  .dim { color: var(--dim); }
</style>
