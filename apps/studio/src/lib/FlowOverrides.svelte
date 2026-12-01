<script lang="ts">
  import Dropdown from './Dropdown.svelte';
  import HeaderTable from './HeaderTable.svelte';
  import SchemaForm from './SchemaForm.svelte';
  import { propertyLabel, resolveSchema, schemaVariants, type FormSchema } from './form-schema';
  import { deleteIn, getIn, isEmpty, isObject, setIn, type Json, type Key } from './form-value';
  import { editHeader } from './header-edit';

  let { data, path, onEdit }: { data: Json; path: Key[]; onEdit: (next: Json) => void } = $props();
  const root = $derived([...path, 'overrides']);
  const http = $derived(getIn(data, [...root, 'http']));
  const headers = $derived(getIn(data, [...root, 'headers']));
  const variables = $derived(getIn(data, [...root, 'variables']));
  const properties: Record<string, FormSchema> = resolveSchema({ $ref: '#/$defs/HttpSettings' }).properties;
  const supported = Object.keys(properties).filter(key => !['maxConnectionsPerHost', 'clientCertificate', 'verifyCertificates'].includes(key));
  let pending = $state('');
  let error = $state('');
  const shown = $derived(supported.filter(key => key === pending || (isObject(http) && http[key] != null)));
  const options = $derived([
    ...supported.filter(key => !shown.includes(key)).map(key => ({value: key, label: propertyLabel(key, properties[key])})),
    {value: 'headers', label: 'Header'}, {value: 'variables', label: 'Variable'},
  ]);

  function apply(next: Json, section: string) {
    if (isEmpty(getIn(next, [...root, section]))) next = deleteIn(next, [...root, section]);
    if (isEmpty(getIn(next, root))) next = deleteIn(next, root);
    onEdit(next);
    error = '';
  }
  function add(key: string) {
    try {
      if (key === 'headers') apply(editHeader(data, [...root, key], {type: 'add'}), key);
      else if (key === 'variables') {
        let name = 'variable', suffix = 2;
        while (isObject(variables) && Object.hasOwn(variables, name)) name = 'variable' + suffix++;
        apply(setIn(data, [...root, key, name], ''), key);
      } else pending = key;
      error = '';
    } catch (e) { error = String(e); }
  }
  function editHttp(next: Json, key: string) {
    apply(next, 'http');
    if (pending === key) pending = '';
  }
</script>

<p class="hint">These settings apply to this flow with any profile. Other settings come from the profile selected for the run.</p>
<Dropdown aria-label="Add override" placeholder="Add override…" value="" {options} onchange={add} />
{#if error}<p class="error" role="alert">{error}</p>{/if}
{#each shown as key (key)}
  {@const label = propertyLabel(key, properties[key])}
  {@const nested = schemaVariants(properties[key]).some(s => s.properties || ['object', 'array'].includes(s.type))}
  <section>
    <div class="override-row">
      <div>
        {#if nested}<strong>{label}</strong>{/if}
        <SchemaForm {data} path={[...root, 'http', key]} definition={properties[key]} {label} onEdit={next => editHttp(next, key)} />
      </div>
      <button class="ghost" aria-label={'Remove ' + label + ' override'} onclick={() => {
        if (getIn(data, [...root, 'http', key]) !== undefined) editHttp(deleteIn(data, [...root, 'http', key]), key);
        else pending = '';
      }}>{key === pending ? 'Cancel' : 'Remove'}</button>
    </div>
  </section>
{/each}
{#if isObject(headers) && !isEmpty(headers)}
  <HeaderTable {data} path={[...root, 'headers']} title="Header overrides" onEdit={next => apply(next, 'headers')} />
{/if}
{#if isObject(variables) && !isEmpty(variables)}
  <section>
    <strong>Variable overrides</strong>
    <SchemaForm {data} path={[...root, 'variables']} label="variable" definition={{ type: 'object', additionalProperties: { $ref: '#/$defs/Scalar' } }} onEdit={next => apply(next, 'variables')} />
  </section>
{/if}

<style>
  .hint { color: var(--dim); font-size: 12px; margin: 12px 0; }
  .error { color: var(--bad); }
  section { margin-top: 12px; padding-top: 8px; border-top: 1px solid var(--line); }
  .override-row { display: grid; grid-template-columns: minmax(0, 1fr) auto; align-items: start; gap: 8px; }
  strong { font-size: 12px; }
</style>
