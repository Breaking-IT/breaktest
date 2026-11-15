<script lang="ts">
  // The flow screen: its name, what a user does after a failure, the profile its validation
  // runs use, and the profile settings this flow overrides whichever profile runs it.
  import { parseDocument } from 'yaml';
  import { parsed } from './yaml-cache.ts';
  import { writeYaml } from "./yaml-write.ts";
  import SchemaForm from './SchemaForm.svelte';
  import Dropdown from './Dropdown.svelte';
  import HeaderTable from './HeaderTable.svelte';
  import { placeKey } from './key-order';

  let { text, path, onEdit, id, profiles }: { text: string; path: (string | number)[]; onEdit: (text: string) => void; id: string; profiles: { id: string; isDefault: boolean; data: any }[] } = $props();

  const doc = $derived(parsed(text));
  const flow: any = $derived((path.length ? (doc.getIn(path, true) as any)?.toJSON?.() : doc.toJS()) ?? {});
  const defaultProfile = $derived(profiles.find(p => p.isDefault) ?? (profiles.length === 1 ? profiles[0] : undefined));
  const chosen = $derived(profiles.find(p => p.id === flow.profile) ?? (flow.profile ? undefined : defaultProfile));
  let error = $state('');
  function set(key: string[], value: unknown) {
    try {
      const next = parseDocument(text);
      if (value === undefined || value === '') next.deleteIn([...path, ...key]);
      else if (key.length === 1) placeKey(next, path, key[0], value);
      else next.setIn([...path, ...key], value);
      // Overrides left empty are taken out.
      const overrides = next.getIn([...path, 'overrides']) as any;
      if (overrides && typeof overrides === 'object' && 'items' in overrides && !overrides.items.length) next.deleteIn([...path, 'overrides']);
      onEdit(writeYaml(next));
      error = '';
    } catch (e) { error = String(e); }
  }
  const entries = (value: unknown) => value && typeof value === 'object' ? Object.entries(value as Record<string, unknown>) : [];
  const overridden = (key: string, name: string) => entries(flow.overrides?.[key]).some(([k]) => k.toLowerCase() === name.toLowerCase());
</script>

<div class="flow-editor">
  <label class="row"><span>Name</span><input value={flow.name ?? ''} placeholder={id} title="Shown in the explorer and the results; the id when empty" onchange={e => set(['name'], e.currentTarget.value.trim())} /></label>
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
  {#if error}<p class="error" role="alert">{error}</p>{/if}

  <h3>Overrides <span class="dim">of {chosen ? `profile ${chosen.id}` : 'the profile'}, whichever profile runs</span></h3>
  <section>
    <h4>HTTP settings</h4>
    <p class="hint">Grey values come from {chosen ? chosen.id : 'the built-in settings'}; a value set here replaces it for this flow.</p>
    <SchemaForm {text} document={doc} path={[...path, 'overrides', 'http']} {onEdit} definition={{ $ref: '#/$defs/HttpSettings' }} exclude={['maxConnectionsPerHost', 'clientCertificate']} inherited={chosen?.data?.http ?? {}} />
  </section>
  <section>
    <HeaderTable {text} path={[...path, 'overrides', 'headers']} title="Headers" {onEdit} />
    {#if entries(chosen?.data?.headers).length}
      <p class="hint">From the profile{#each entries(chosen?.data?.headers) as [name, value]}<span class="inherited" class:replaced={overridden('headers', name)}>{name}: {String(value)}</span>{/each}</p>
    {/if}
  </section>
  <section>
    <h4>Variables</h4>
    <SchemaForm {text} document={doc} path={[...path, 'overrides', 'variables']} {onEdit} label="variable" definition={{ type: 'object', additionalProperties: { $ref: '#/$defs/Scalar' } }} />
    {#if entries(chosen?.data?.variables).length}
      <p class="hint">From the profile{#each entries(chosen?.data?.variables) as [name, value]}<span class="inherited" class:replaced={overridden('variables', name)}>{name} = {String(value)}</span>{/each}</p>
    {/if}
  </section>
</div>

<style>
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
