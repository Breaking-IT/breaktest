<script lang="ts">
  // The flow screen: its name, what a user does after a failure, the profile its validation
  // runs use, and the profile settings this flow overrides whichever profile runs it.
  import { deleteIn, getIn, isEmpty, setIn, type Json } from './form-value';
  import SchemaForm from './SchemaForm.svelte';
  import Dropdown from './Dropdown.svelte';
  import HeaderTable from './HeaderTable.svelte';
  import { placeKey } from './key-order';

  let { data, path, onEdit, id, profiles }: { data: Json; path: (string | number)[]; onEdit: (data: Json) => void; id: string; profiles: { id: string; isDefault: boolean; data: any }[] } = $props();

  const flow: any = $derived(getIn(data, path) ?? {});
  const defaultProfile = $derived(profiles.find(p => p.isDefault) ?? (profiles.length === 1 ? profiles[0] : undefined));
  const chosen = $derived(profiles.find(p => p.id === flow.profile) ?? (flow.profile ? undefined : defaultProfile));
  const tabs = ['General', 'HTTP settings', 'Headers', 'Variables'] as const;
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
  const entries = (value: unknown) => value && typeof value === 'object' ? Object.entries(value as Record<string, unknown>) : [];
  const overridden = (key: string, name: string) => entries(flow.overrides?.[key]).some(([k]) => k.toLowerCase() === name.toLowerCase());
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
  <p class="hint">Validation runs of this flow use it. Load tests ignore it: there the test's profile decides.</p>
  {:else}

  <h3>Overrides <span class="dim">of {chosen ? `profile ${chosen.id}` : 'the profile'}, whichever profile runs</span></h3>
  {#if tab === 'HTTP settings'}
  <section>
    <h4>HTTP settings</h4>
    <p class="hint">Grey values come from {chosen ? chosen.id : 'the built-in settings'}; a value set here replaces it for this flow.</p>
    <SchemaForm {data} path={[...path, 'overrides', 'http']} {onEdit} definition={{ $ref: '#/$defs/HttpSettings' }} exclude={['maxConnectionsPerHost', 'clientCertificate']} inherited={chosen?.data?.http ?? {}} />
  </section>
  {:else if tab === 'Headers'}
  <section>
    <HeaderTable {data} path={[...path, 'overrides', 'headers']} title="Headers" {onEdit} />
    {#if entries(chosen?.data?.headers).length}
      <p class="hint">From the profile{#each entries(chosen?.data?.headers) as [name, value]}<span class="inherited" class:replaced={overridden('headers', name)}>{name}: {String(value)}</span>{/each}</p>
    {/if}
  </section>
  {:else}
  <section>
    <h4>Variables</h4>
    <SchemaForm {data} path={[...path, 'overrides', 'variables']} {onEdit} label="variable" definition={{ type: 'object', additionalProperties: { $ref: '#/$defs/Scalar' } }} />
    {#if entries(chosen?.data?.variables).length}
      <p class="hint">From the profile{#each entries(chosen?.data?.variables) as [name, value]}<span class="inherited" class:replaced={overridden('variables', name)}>{name} = {String(value)}</span>{/each}</p>
    {/if}
  </section>
  {/if}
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
  h3 { font-size: 13px; margin: 18px 0 4px; }
  h3 .dim { font-weight: 400; font-size: 11px; }
  h4 { margin: 0 0 6px; font-size: 12px; }
  section { margin-top: 10px; border-top: 1px solid var(--line); padding-top: 10px; }
  .inherited { display: inline-block; margin-left: 8px; font-family: var(--mono); border: 1px solid var(--line); border-radius: 4px; padding: 0 5px; }
  .inherited.replaced { text-decoration: line-through; }
  .error { color: var(--bad); font-size: 12px; }
  .dim { color: var(--dim); }
</style>
