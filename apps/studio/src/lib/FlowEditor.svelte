<script lang="ts">
  // The flow screen: its name, what a user does after a failure, the profile its validation
  // runs use, and the profile settings this flow overrides whichever profile runs it.
  import { deleteIn, getIn, isEmpty, setIn, type Json } from './form-value';
  import FlowOverrides from './FlowOverrides.svelte';
  import Dropdown from './Dropdown.svelte';
  import { placeKey } from './key-order';
  import BrowserSettings from './BrowserSettings.svelte';

  let { data, path, onEdit, id, profiles, browserFlows, check, computed, onShowCode }: {
    data: Json; path: (string | number)[]; onEdit: (data: Json) => void; id: string; profiles: { id: string; isDefault: boolean; data: any }[];
    /** The flows the engine's check found to drive a browser; undefined without the engine. */
    browserFlows?: string[];
    /** Checks browser `block` and `ignore` patterns as `bt check` does. */
    check?: (patterns: string[]) => Promise<(string | null)[]>;
    /** Settings of the flow the form could not read, by key: their source (typescript-forms.ts). */
    computed?: Record<string, string>;
    onShowCode?: () => void;
  } = $props();

  const flow: any = $derived(getIn(data, path) ?? {});
  const defaultProfile = $derived(profiles.find(p => p.isDefault) ?? (profiles.length === 1 ? profiles[0] : undefined));
  // A browser flow by its option, else as the check found it.
  const detected = $derived(browserFlows === undefined ? undefined : browserFlows.includes(id));
  const browser = $derived(flow.browser === true || (flow.browser !== false && detected === true));
  const browserSet = $derived(flow.overrides?.browser !== undefined);
  let tab = $state<string>('General');
  // The tab stays while it is open, also when its last setting goes.
  const tabs = $derived(['General', 'Overrides', ...(browser || browserSet || tab === 'Browser' ? ['Browser'] : [])]);
  // The profile the flow's browser settings are shown over: its validation profile.
  const runsWith = $derived(profiles.find(p => p.id === flow.profile) ?? defaultProfile);
  const detectedText = $derived(detected === undefined ? 'As the check finds it' : detected ? 'Yes, found in its code' : 'No, none found in its code');
  let error = $state('');
  function set(key: string[], value: unknown) {
    try {
      let next = value === undefined || value === '' ? deleteIn(data, [...path, ...key]) : key.length === 1 ? placeKey(data, path, key[0], value) : setIn(data, [...path, ...key], value);
      // Overrides left empty are taken out.
      if (isEmpty(getIn(next, [...path, 'overrides']))) next = deleteIn(next, [...path, 'overrides']);
      onEdit(next);
      error = '';
    } catch (e) { error = String(e); }
  }
</script>

<div class="flow-editor">
  <nav aria-label="Flow settings">
    {#each tabs as item}<button class:active={tab === item} aria-pressed={tab === item} onclick={() => tab = item}>{item}</button>{/each}
  </nav>
  {#if tab === 'General'}
  <label class="row"><span>Name</span><input value={flow.name ?? ''} placeholder={id} title="Shown in the explorer and the results; the id when empty" onchange={e => set(['name'], e.currentTarget.value.trim())} /></label>
  <label class="row"><span>New user on new iteration</span><input type="checkbox" checked={flow.newUserEachIteration !== false} onchange={e => set(['newUserEachIteration'], e.currentTarget.checked ? undefined : false)} /></label>
  <div class="row"><span>On error</span>
    <div class="choice" role="radiogroup" aria-label="On error">
      <button role="radio" aria-checked={flow.onError !== 'continue'} class:on={flow.onError !== 'continue'} onclick={() => set(['onError'], flow.onError === 'stop' ? 'stop' : undefined)}>Stop on error{#if flow.onError == null}<span class="dim"> (default)</span>{/if}</button>
      <button role="radio" aria-checked={flow.onError === 'continue'} class:on={flow.onError === 'continue'} onclick={() => set(['onError'], 'continue')}>Continue on error</button>
    </div>
  </div>
  <p class="hint">{flow.onError === 'continue' ? 'After a failed request, sample or script step the user goes on with the next step.' : 'A failed request, sample or script step ends the iteration; the user starts its next one.'}</p>
  <label class="row"><span>Profile for validation</span>
    <Dropdown unset={flow.profile == null} value={flow.profile ?? ''} onchange={v => set(['profile'], v)} options={[
      { value: '', label: defaultProfile ? `Default profile (${defaultProfile.id})` : 'Default profile (none marked)' },
      ...profiles.map(p => ({ value: p.id, label: p.id })),
      ...(flow.profile && !profiles.some(p => p.id === flow.profile) ? [{ value: flow.profile, label: `${flow.profile} (missing)` }] : []),
    ]} />
  </label>
  <p class="hint">This profile applies during validation. Load tests use the test's profile, or the one the flow's entry in the test picks.</p>
  <label class="row"><span>Browser flow</span>
    <Dropdown aria-label="Browser flow" unset={flow.browser == null} value={flow.browser == null ? '' : String(flow.browser)} onchange={v => set(['browser'], v === '' ? undefined : v === 'true')} options={[
      { value: '', label: `${detectedText} (default)` },
      { value: 'true', label: 'Yes: it drives a browser' },
      { value: 'false', label: 'No browser' },
    ]} />
  </label>
  <p class="hint">A flow drives a browser when its code calls <code>vu.page()</code>, <code>vu.browserContext()</code> or <code>vu.browser()</code>. Set it only for code the check cannot see through.</p>
  {:else if tab === 'Browser'}
    <p class="hint">Shown over the settings of profile {runsWith ? `“${runsWith.id}”, which validation uses` : '(none marked default)'}. A load test can run the flow with another profile.</p>
    {#key id}<BrowserSettings {data} base={[...path, 'overrides', 'browser']} root={[...path, 'overrides']} {onEdit} mode="flow" inherited={runsWith?.data?.browser} baseUrl={flow.overrides?.http?.baseUrl ?? runsWith?.data?.http?.baseUrl} {check} {onShowCode} computed={computed?.overrides} />{/key}
  {:else}
    {#key id}<FlowOverrides {data} {path} {onEdit} />{/key}
  {/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
</div>

<style>
  input[type=checkbox] { justify-self: start; }
  nav { display:flex; flex-wrap:wrap; gap:3px; border-bottom:1px solid var(--line); }
  nav button { background:transparent; border:0; border-radius:0; border-bottom:2px solid transparent; padding:7px 9px; color:var(--dim); }
  nav button.active { color:var(--accent); border-bottom-color:var(--accent); }
  .row { display: grid; grid-template-columns: minmax(110px, 190px) minmax(0, 440px); align-items: center; gap: 12px; margin: 6px 0; font-size: 12px; }
  .choice { display: inline-flex; border: 1px solid var(--line); border-radius: 6px; overflow: hidden; justify-self: start; }
  .choice button { border: 0; border-radius: 0; background: transparent; padding: 4px 12px; font-size: 12px; }
  .choice button.on { background: var(--select); font-weight: 600; }
  .hint { color: var(--dim); font-size: 11px; margin: 0 0 8px; line-height: 1.6; }
  .error { color: var(--bad); font-size: 12px; }
</style>
