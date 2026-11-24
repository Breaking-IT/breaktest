<script lang="ts">
  // The flow screen: its name, what a user does after a failure, the profile its validation
  // runs use, and the profile settings this flow overrides whichever profile runs it.
  import { deleteIn, getIn, isEmpty, setIn, type Json } from './form-value';
  import FlowOverrides from './FlowOverrides.svelte';
  import Dropdown from './Dropdown.svelte';
  import { placeKey } from './key-order';

  let { data, path, onEdit, id, profiles }: { data: Json; path: (string | number)[]; onEdit: (data: Json) => void; id: string; profiles: { id: string; isDefault: boolean; data: any }[] } = $props();

  const flow: any = $derived(getIn(data, path) ?? {});
  const defaultProfile = $derived(profiles.find(p => p.isDefault) ?? (profiles.length === 1 ? profiles[0] : undefined));
  const tabs = ['General', 'Overrides'] as const;
  let tab = $state<(typeof tabs)[number]>('General');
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
  <p class="hint">This profile applies during validation. Load tests use the profile selected for the test.</p>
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
