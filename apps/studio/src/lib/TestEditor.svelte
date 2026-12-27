<script lang="ts">
  // The test screen: how long the test runs, with which profile, and the load of each flow
  // entry (closed: users over stages; open: arrivals per second), with a chart of the result.
  import { getIn, moveIn, type Json } from './form-value';
  import type { OutlineNode } from "./backend";
  import ThresholdEditor from "./ThresholdEditor.svelte";
  import SettingHelp from "./SettingHelp.svelte";
  import SchemaForm from './SchemaForm.svelte';
  import LoadChart from './LoadChart.svelte';
  import Dropdown from './Dropdown.svelte';
  import { addEntry, addStage, entryProfileOptions, formatDuration, limitOf, loadSeries, modelOf, modelSwitchLoses, modelSwitchQuestion, pacingOf, parseDuration, parseRate, removeStage, setLimit, setModel, setPacing, setStageField, setValue, showsEntryProfile, stagesOf, testProfileOf, type Limit, type PacingMode, type Path } from './load-model';
  import { editFormValue } from './form-schema';
  import { confirmInApp } from './confirm';

  let { onRenameTest, outline = [], data, path, onEdit, flows, profiles, focus = null }: { onRenameTest?: (from: string,to: string)=>void; outline?: OutlineNode[]; data: Json; path: Path; onEdit: (data: Json) => void; flows: { id: string; name: string }[]; profiles: { id: string; isDefault: boolean }[]; focus?: number | null } = $props();

  const COLORS = ['#4e9af1', '#f0a04b', '#4fc28a', '#b48cf2', '#ef6f8e', '#45c4d6', '#c9b458', '#8f9bb3'];
  const test: any = $derived(getIn(data, path) ?? {});
  const entries: any[] = $derived(Array.isArray(test.flows) ? test.flows : []);
  const flowName = (id: string) => flows.find(f => f.id === id)?.name ?? id;
  const testOutline = $derived.by(() => {
    const ids = [...entries.map(e => e.flow), ...(Array.isArray(test.setup) ? test.setup : []), ...(Array.isArray(test.teardown) ? test.teardown : [])]
      .filter((id): id is string => typeof id === "string").map(id => id.replace(/^\$\{(.*)\}$/, "$1"));
    const labels = new Set(ids.map(flowName));
    return outline.filter(node => node.kind === "flow" && labels.has(node.label));
  });
  const chart = $derived(loadSeries(test, flowName));
  const closed = $derived(chart.series.map((s, i) => ({ s, color: COLORS[i % COLORS.length] })).filter(({ s }) => s.model === 'closed'));
  const open = $derived(chart.series.map((s, i) => ({ s, color: COLORS[i % COLORS.length] })).filter(({ s }) => s.model === 'open'));
  const defaultProfile = $derived(profiles.find(p => p.isDefault)?.id ?? (profiles.length === 1 ? profiles[0].id : null));
  const testProfile = $derived(testProfileOf(test, defaultProfile));
  let collapsed = $state<Record<number, boolean>>({});
  let error = $state('');
  let entryErrors = $state<Record<number, string>>({});

  function act(change: () => Json, index?: number) {
    try {
      const next = change();
      if (next !== data) onEdit(next);
      if (index === undefined) error = ''; else entryErrors[index] = '';
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      if (index === undefined) error = message; else entryErrors[index] = message;
    }
  }
  const entryPath = (i: number): Path => [...path, 'flows', i];
  // Switching the model takes the other model's settings out: ask first when any were set.
  async function switchModel(i: number, model: 'closed' | 'open') {
    const lost = modelSwitchLoses(entries[i], model);
    if (lost.length && !(await confirmInApp(modelSwitchQuestion(model, lost)))) return;
    act(() => setModel(data, entryPath(i), model), i);
  }
  function setCap(value: string, index?: number, field: 'maxUsers' | 'maxIterations' = 'maxUsers') {
    act(() => {
      const text = value.trim();
      if (text && (!/^[1-9]\d*$/.test(text) || Number(text) > 4294967295)) {
        throw new Error('Enter a whole number between 1 and 4,294,967,295.');
      }
      const parent = index === undefined ? path : entryPath(index);
      return setValue(data, [...parent, field], text ? Number(text) : '');
    }, index);
  }
  function moveEntry(i: number, delta: number) {
    act(() => moveIn(data, [...path, 'flows'], i, i + delta));
  }
  function removeEntry(i: number) {
    act(() => editFormValue(data, entryPath(i), undefined, true));
  }
  let warmupError = $state('');
  function validWarmup(value: unknown) {
    const seconds = parseDuration(value), duration = parseDuration(test.duration);
    return seconds !== null && (duration === null || seconds < duration);
  }
  // Scroll the entry picked in the explorer into view.
  let cards: HTMLElement[] = $state([]);
  $effect(() => { if (focus !== null && cards[focus]) cards[focus].scrollIntoView({ block: 'nearest' }); });
  const show = (v: unknown) => v === undefined || v === null ? '' : String(v);
  // Rate fields whose typed text the engine would reject: shown as invalid and not written.
  let badRates = $state<Record<string, boolean>>({});
  const rateKey = (i: number, s: number, key: string) => `${i}.${s}.${key}`;
  const rateInvalid = (i: number, s: number, key: 'rate' | 'rampTo', stage: any) => badRates[rateKey(i, s, key)] || (stage?.[key] != null && parseRate(stage[key]) === null);
  function setRate(i: number, at: Path, s: number, key: 'rate' | 'rampTo', input: HTMLInputElement) {
    const value = input.value.trim();
    if (value && parseRate(value) === null) {
      badRates[rateKey(i, s, key)] = true;
      entryErrors[i] = `\`${value}\` is not a rate: write new users per second (2 or 0.5), or a count per s, sec, m, min or h (6/min).`;
      return;
    }
    badRates[rateKey(i, s, key)] = false;
    act(() => setStageField(data, at, s, key, value), i);
  }
</script>

<div class="test-editor">
  <div class="fields">
    <label><span>Name</span><input value={String(path[1])} onchange={e => { const from = String(path[1]); const to = e.currentTarget.value.trim(); e.currentTarget.value = from; if (from !== to) onRenameTest?.(from,to); }} /></label>
    <label><span>Test duration<i title="Required">*</i></span>
      <input class="short" value={show(test.duration)} placeholder="10m" aria-invalid={parseDuration(test.duration) === null}
        onchange={e => { const v = e.currentTarget.value.trim(); if (!v) { error = 'A test needs a duration, for example 10m.'; return; } if (parseDuration(v) === null) { error = 'Enter a time, for example 10m or 1h30m.'; return; } act(() => setValue(data, [...path, 'duration'], v)); }} />
      <small class="dim">The hard stop of the run; the load is cut here.</small>
    </label>
    <label><span>Max users</span><input class="short" inputmode="numeric" value={show(test.maxUsers)} placeholder="No limit" title="Maximum concurrent users across all flows" onchange={e => setCap(e.currentTarget.value)} /></label>
    <label><span>Profile</span>
      <Dropdown unset={test.profile == null} value={show(test.profile)} onchange={v => act(() => setValue(data, [...path, 'profile'], v))} options={[
        { value: '', label: defaultProfile ? `Default profile (${defaultProfile})` : 'Default profile (none marked)' },
        ...profiles.map(p => ({ value: p.id, label: p.id })),
        ...(test.profile && !profiles.some(p => p.id === test.profile) ? [{ value: String(test.profile), label: `${test.profile} (missing)` }] : []),
      ]} />
      <small class="dim">Flows run with it unless their entry picks another.</small>
    </label>
    <label><span>Flow entries start</span>
      <Dropdown unset={test.order == null} value={show(test.order)} onchange={v => act(() => setValue(data, [...path, 'order'], v))} options={[{ value: '', label: 'Together (default)' }, { value: 'together', label: 'Together' }, { value: 'sequence', label: 'One after the other' }]} />
    </label>
    <label><span>Save failed response bodies</span>
      <input type="checkbox" checked={test.saveFailedResponseBodies !== false} onchange={e => act(() => setValue(data, [...path, 'saveFailedResponseBodies'], e.currentTarget.checked ? undefined : false))} />
      <small class="dim">Stores up to 64 KiB of text per failure in Results. Responses may contain sensitive data.</small>
    </label>
  </div>
  {#if error}<p class="error" role="alert">{error}</p>{/if}

  {#if closed.length}<LoadChart series={closed.map(c => c.s)} colors={closed.map(c => c.color)} duration={chart.duration} unit="Scheduled virtual users" />{/if}
  {#if open.length}<LoadChart series={open.map(c => c.s)} colors={open.map(c => c.color)} duration={chart.duration} unit="New users per second" />{/if}

  <h4>Flows <span class="dim">({entries.length})</span></h4>
  {#each entries as entry, i (i)}
    {@const at = entryPath(i)}
    {@const model = modelOf(entry)}
    {@const staged = stagesOf(entry)}
    {@const limit = limitOf(entry)}
    {@const pacing = pacingOf(entry)}
    <section class="entry" class:collapsed={collapsed[i]} class:focused={focus === i} bind:this={cards[i]}>
      <header>
        <button class="ghost" aria-label={(collapsed[i] ? 'Expand ' : 'Collapse ') + chart.series[i].name} aria-expanded={!collapsed[i]} onclick={() => collapsed[i] = !collapsed[i]}>{collapsed[i] ? '▸' : '▾'}</button>
        {#if collapsed[i]}
          {@const series = chart.series[i]}
          {@const points = [...series.points, ...series.tail]}
          <strong>{series.name}</strong>
          <small class="dim">{series.note ? 'Up to ' : ''}{formatDuration(Math.max(0, (points.at(-1)?.[0] ?? 0) - (points[0]?.[0] ?? 0)))} · {points.reduce((peak, [,v]) => Math.max(peak,v), 0).toLocaleString()} {model === 'closed' ? 'peak scheduled VUs' : 'max VUs/s'}</small>
        {:else}
        <span class="swatch" style:background={COLORS[i % COLORS.length]}></span>
        <Dropdown class="flow" aria-label="Flow" value={show(entry.flow)} onchange={v => act(() => setValue(data, [...at, 'flow'], v), i)} options={[
          ...flows.map(f => ({ value: f.id, label: f.name, hint: f.name !== f.id ? f.id : undefined })),
          ...(!flows.some(f => f.id === entry.flow) ? [{ value: show(entry.flow), label: `${entry.flow ?? 'choose a flow'} (missing)` }] : []),
        ]} />
        <input class="name" aria-label="Name in the results" value={show(entry.name)} placeholder={flowName(String(entry.flow ?? ''))} title="Name in the results; the flow's name when empty" onchange={e => act(() => setValue(data, [...at, 'name'], e.currentTarget.value.trim()), i)} />
        <span class="tools">
          <button class="ghost" aria-label="Move up" disabled={i === 0} onclick={() => moveEntry(i, -1)}>↑</button>
          <button class="ghost" aria-label="Move down" disabled={i === entries.length - 1} onclick={() => moveEntry(i, 1)}>↓</button>
          <button class="ghost" aria-label="Remove flow entry" title="Remove this flow from the test" onclick={() => removeEntry(i)}>✕</button>
        </span>
        {/if}
      </header>
      {#if !collapsed[i]}

      <div class="model" role="radiogroup" aria-label="Load model">
        <button role="radio" aria-checked={model === 'closed'} class:on={model === 'closed'} onclick={() => switchModel(i, 'closed')}>Closed <span class="dim">· a number of users</span></button>
        <button role="radio" aria-checked={model === 'open'} class:on={model === 'open'} onclick={() => switchModel(i, 'open')}>Open <span class="dim">· users arrive at a rate</span></button>
      </div>

      <table class="stages">
        <thead><tr><th>#</th>{#if model === 'closed'}<th>Users</th>{:else}<th>Start rate (users/s)</th><th>Ramp to (users/s)</th>{/if}<th>Ramp time</th><th>Hold <span class="dim">(optional)</span></th><th></th></tr></thead>
        <tbody>
          {#each staged.stages as stage, s (s)}
            {@const last = s === staged.stages.length - 1}
            <tr>
              <td class="dim">{s + 1}</td>
              {#if model === 'closed'}
                <td><input aria-label="Users of stage {s + 1}" inputmode="numeric" value={show(stage.users)} placeholder={staged.written ? '' : '1'} onchange={e => act(() => setStageField(data, at, s, 'users', e.currentTarget.value), i)} /></td>
              {:else}
                {@const before = s === 0 ? '0' : show(staged.stages[s - 1].rampTo ?? staged.stages[s - 1].rate) || 'as before'}
                <td><input aria-label="Start rate of stage {s + 1}" value={show(stage.rate)} placeholder={before} aria-invalid={rateInvalid(i, s, 'rate', stage)} onchange={e => setRate(i, at, s, 'rate', e.currentTarget)} /></td>
                <td><input aria-label="Ramp-to rate of stage {s + 1}" value={show(stage.rampTo)} placeholder={show(stage.rate) || before} aria-invalid={rateInvalid(i, s, 'rampTo', stage)} onchange={e => setRate(i, at, s, 'rampTo', e.currentTarget)} /></td>
              {/if}
              <td><input aria-label="Ramp time of stage {s + 1}" value={show(stage.ramp)} placeholder="0s" onchange={e => act(() => setStageField(data, at, s, 'ramp', e.currentTarget.value), i)} /></td>
              <td><input aria-label="Hold of stage {s + 1}" value={show(stage.hold)} placeholder={last ? 'until the end' : 'none'} title={last ? 'The last stage holds until the test ends' : 'Time to stay before the next stage'} onchange={e => act(() => setStageField(data, at, s, 'hold', e.currentTarget.value), i)} /></td>
              <td><button class="ghost" aria-label="Remove stage {s + 1}" disabled={!staged.written || (model === 'open' && staged.stages.length === 1)} onclick={() => act(() => removeStage(data, at, s), i)}>✕</button></td>
            </tr>
          {/each}
        </tbody>
      </table>
      <button class="ghost add" onclick={() => act(() => addStage(data, at), i)}>+ Add stage</button>

      <div class="settings">
        {#if showsEntryProfile(entries, entry)}
          <label><span>Profile</span>
            <Dropdown unset={entry.profile == null} value={show(entry.profile)} onchange={v => act(() => setValue(data, [...at, 'profile'], v), i)} options={entryProfileOptions(entry, testProfile, profiles.map(p => p.id))}
              title="The profile this flow runs with in this test; the test's profile when not set" />
          </label>
        {/if}
        {#if model === 'closed'}
          <div class="limits">
            <label><span>Each user</span>
              <Dropdown unset={limit === 'none'} value={limit} onchange={v => act(() => setLimit(data, at, v as Limit), i)} options={[{ value: 'none', label: 'No limit (default)' }, { value: 'loops', label: 'Loop count' }, { value: 'duration', label: 'Duration' }, { value: 'both', label: 'Loop count or duration, first reached' }]} />
            </label>
            {#if limit === 'loops' || limit === 'both'}
              <label class="limit-value"><span>Loops per user</span><input inputmode="numeric" value={show(entry.loops)} onchange={e => act(() => { const v = e.currentTarget.value.trim(); if (!/^\d+$/.test(v)) throw new Error('Enter a whole number of loops.'); return setValue(data, [...at, 'loops'], Number(v)); }, i)} /></label>
            {/if}
            {#if limit === 'duration' || limit === 'both'}
              <label class="limit-value"><span>User duration</span><input value={show(entry.duration)} placeholder="5m" title="A user starts no new iteration once it has run this long" onchange={e => act(() => { const v = e.currentTarget.value.trim(); if (parseDuration(v) === null) throw new Error('Enter a time, for example 5m.'); return setValue(data, [...at, 'duration'], v); }, i)} /></label>
            {/if}
          </div>
          <label><span>Pacing</span>
            <Dropdown unset={pacing.mode === 'none'} value={pacing.mode} onchange={v => act(() => setPacing(data, at, v as PacingMode), i)} options={[{ value: 'none', label: 'None (default)' }, { value: 'fixed', label: 'Fixed' }, { value: 'random', label: 'Random' }, { value: 'gaussian', label: 'Gaussian' }]} />
          </label>
          {#if pacing.mode !== 'none'}
            <label><span>{pacing.mode === 'fixed' ? 'Pacing time' : 'Minimum'}</span><input value={pacing.min} placeholder="10s" title="Time from the start of one iteration to the start of the next" onchange={e => act(() => setPacing(data, at, pacing.mode, e.currentTarget.value), i)} /></label>
            {#if pacing.mode !== 'fixed'}<label><span>Maximum</span><input value={pacing.max} placeholder="20s" onchange={e => act(() => setPacing(data, at, pacing.mode, undefined, e.currentTarget.value), i)} /></label>{/if}
          {/if}
        {:else}
          <label><span>Arrivals</span>
            <Dropdown unset={entry.arrivals == null} value={show(entry.arrivals)} onchange={v => act(() => setValue(data, [...at, 'arrivals'], v), i)} options={[{ value: '', label: 'Even (default)' }, { value: 'even', label: 'Even' }, { value: 'random', label: 'Random' }]} />
          </label>
        {/if}
        <label><span>Max iterations</span><input inputmode="numeric" value={show(entry.maxIterations)} placeholder="No limit" title="Total iterations shared by all users of this flow entry" onchange={e => setCap(e.currentTarget.value, i, 'maxIterations')} /></label>
        <div class="user-cap">
          <span>Max users <SettingHelp label="Max users" text={model === 'closed'
            ? "Caps concurrent users for this entry. Scheduled users wait for capacity and skip their start if their scheduled window ends first."
            : "Caps concurrent users for this entry. Arrivals above the cap are dropped and counted."} /></span>
          <input aria-label="Max users for this flow" inputmode="numeric" value={show(entry.maxUsers)} placeholder="No limit" title="Maximum concurrent users for this flow entry" onchange={e => setCap(e.currentTarget.value, i)} />
        </div>
        {#if model === 'closed'}
          <label><span>New user each iteration</span>
            <Dropdown value={show(entry.newUserEachIteration)} unset={entry.newUserEachIteration == null}
              options={[{value: '', label: 'Use flow setting'}, {value: 'true', label: 'Yes'}, {value: 'false', label: 'No'}]}
              onchange={v => act(() => setValue(data, [...at,'newUserEachIteration'], v === '' ? undefined : v === 'true'), i)} />
          </label>
        {/if}
      </div>
      {#if entryErrors[i]}<p class="error" role="alert">{entryErrors[i]}</p>{/if}
      {/if}
    </section>
  {/each}
  {#if !entries.length}<p class="dim">No flows yet: add the flows this test runs.</p>{/if}
  <div class="add-flow"><Dropdown aria-label="Add a flow to this test" value="" placeholder="+ Add flow…" disabled={!flows.length} onchange={id => { if (id) act(() => addEntry(data, path, id, flowName(id)).data); }} options={flows.map(f => ({ value: f.id, label: f.name }))} /></div>

  <details class="hooks">
    <summary>Setup and teardown flows</summary>
    <SchemaForm {data} {path} {onEdit} only={['setup', 'teardown']} />
  </details>
  <label><span>Threshold warm-up</span>
    <input class="short" value={show(test.thresholdWarmup)} placeholder="None" aria-invalid={test.thresholdWarmup != null && !validWarmup(test.thresholdWarmup)}
      onchange={e => { const v = e.currentTarget.value.trim(); if (v && !validWarmup(v)) { warmupError = 'Enter a time shorter than the test duration, for example 30s.'; return; } warmupError = ''; act(() => setValue(data, [...path, 'thresholdWarmup'], v)); }} />
    <small class="dim">Setup and this first part of the load don’t count for the thresholds. Results still show the whole run.</small>
  </label>
  {#if warmupError}<p class="error" role="alert">{warmupError}</p>{/if}
  {#if test.thresholds === undefined || Array.isArray(test.thresholds) && test.thresholds.every((r: unknown) => r && typeof r === "object" && "metric" in r && "scope" in r && ["lt", "lte", "gt", "gte", "eq", "neq", "limit"].some(key => key in r))}
    <ThresholdEditor outline={testOutline} test={String(path[1])} rules={test.thresholds ?? []} change={rules => act(() => editFormValue(data, [...path, "thresholds"], rules, rules.length === 0))} />
  {:else}<p>Thresholds are configured in TypeScript.</p>{/if}

</div>

<style>
  /* Every setting is one row: the key in the first column, the control in the second, so keys
     and controls line up down the screen whatever its width. */
  .test-editor { container-type: inline-size; --key: minmax(96px, 170px); }
  .fields { display: grid; gap: 2px; margin-bottom: 12px; }
  label { display: grid; grid-template-columns: var(--key) minmax(0, 260px) minmax(0, 1fr); align-items: center; gap: 4px 12px; margin: 4px 0; font-size: 12px; }
  label small { font-size: 11px; }
  label i { color: var(--warn); font-style: normal; margin-left: 3px; }
  input.short { max-width: 160px; }
  .fields input[type="checkbox"] { justify-self: start; margin: 0; }
  h4 { margin: 16px 0 8px; font-size: 13px; }
  .entry { border: 1px solid var(--line); border-radius: 8px; padding: 10px 12px; margin: 0 0 12px; }
  .entry.collapsed header { margin-bottom: 0; }
  .entry.focused { border-color: var(--accent); }
  .entry header { display: flex; align-items: center; gap: 8px; margin-bottom: 10px; }
  .swatch { width: 10px; height: 10px; border-radius: 2px; flex: none; }
  .entry header :global(.dropdown.flow) { font-weight: 600; min-width: 0; max-width: 260px; }
  .name { flex: 1; min-width: 0; }
  .tools { display: flex; gap: 2px; }
  .tools button { padding: 2px 6px; }
  .model { display: inline-flex; border: 1px solid var(--line); border-radius: 6px; overflow: hidden; margin-bottom: 10px; }
  .model button { border: 0; border-radius: 0; background: transparent; padding: 4px 12px; font-size: 12px; }
  .model button.on { background: var(--select); font-weight: 600; }
  .stages { width: 100%; max-width: 640px; border-collapse: collapse; table-layout: fixed; font-size: 12px; }
  .stages th { text-align: left; font-weight: 500; font-size: 11px; color: var(--dim); background: var(--raised); padding: 5px 6px; }
  .stages th:first-child { width: 28px; }
  .stages th:last-child { width: 34px; }
  .stages td { border: 1px solid var(--line); padding: 0; }
  .stages td:first-child { text-align: center; }
  .stages td input { width: 100%; min-width: 0; border: 0; border-radius: 0; background: transparent; padding: 6px 7px; font-family: var(--mono); font-size: 12px; }
  .stages td input[aria-invalid="true"], input[aria-invalid="true"] { box-shadow: inset 0 0 0 1px var(--bad); }
  .stages td:focus-within { outline: 1px solid var(--accent); outline-offset: -1px; }
  .stages td button { width: 100%; padding: 2px; justify-content: center; }
  .add { color: var(--accent); font-size: 12px; padding-left: 0; margin: 4px 0 6px; }
  .settings { margin-top: 6px; }
  .limits { display: flex; flex-wrap: wrap; align-items: center; gap: 0 16px; }
  .limits > label:first-child { flex: 0 1 442px; }
  .settings .limits .limit-value { grid-template-columns: auto 90px; justify-content: start; }
  .user-cap { display: grid; align-items: center; column-gap: 12px; font-size: 12px; }
  .user-cap span { display: flex; align-items: center; gap: 5px; color: var(--dim); }
  .user-cap input { min-width: 0; }
  .settings label, .user-cap { grid-template-columns: var(--key) minmax(0, 260px); margin: 0; padding: 3px 0; }
  .settings label > span { color: var(--dim); }
  .settings label > input, .settings label > :global(.dropdown) { width: 100%; box-sizing: border-box; }
  details { margin-top: 8px; font-size: 12px; }
  summary { cursor: pointer; color: var(--dim); }
  .add-flow { max-width: 260px; margin-bottom: 8px; }
  .add-flow :global(.dropdown) { width: 100%; }
  .hooks { border-top: 1px solid var(--line); padding-top: 8px; }
  .error { color: var(--bad); font-size: 12px; margin: 4px 0; }
  .dim { color: var(--dim); }
  @container (max-width: 650px) {
    .limits { display: block; }
    .settings .limits .limit-value { grid-template-columns: var(--key) minmax(0, 90px); }
  }
  @container (max-width: 560px) {
    .test-editor { --key: minmax(90px, 38%); }
    label, .settings label, .user-cap { grid-template-columns: var(--key) minmax(0, 1fr); }
    label small { grid-column: 2; }
  }
  @container (max-width: 400px) { .model .dim { display: none; } }
</style>
