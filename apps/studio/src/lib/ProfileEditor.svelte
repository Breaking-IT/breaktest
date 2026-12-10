<script lang="ts">
  // The profile screen: an environment's HTTP settings, headers, variables and files. Setting the
  // default profile and copying one are in the explorer's menu: they change other profiles too.
  import { deleteIn, getIn, type Json } from './form-value';
  import SchemaForm from './SchemaForm.svelte';
  import HeaderTable from './HeaderTable.svelte';
  import Dropdown from './Dropdown.svelte';
  import { placeKey } from './key-order';
  import BrowserSettings from './BrowserSettings.svelte';
  import { addProfileFile, removeProfileFile, setCsvOption, setFilePath, fileOf, isValueFile, freeName, previewRows, dataFiles, newDataFile, inheritedSettings, type CsvKey } from './profile-edit';
  import type { Backend } from './backend';

  let { data, path, onEdit, api, folder, files = [], onOpenFile, onFilesChanged, browserProject = false, computed, onShowCode, shared, isShared = false }: {
    data: Json; path: (string | number)[]; onEdit: (data: Json) => void; api: Backend;
    /** The settings of the config's `sharedProfile`, which this profile starts from. */
    shared?: Json;
    /** The form is the shared profile's own. */
    isShared?: boolean;
    /** The project has a browser flow (the engine's check): the Browser tab is offered. */
    browserProject?: boolean;
    /** Settings of the profile the form could not read, by key: their source (typescript-forms.ts). */
    computed?: Record<string, string>;
    /** Shows the profile's code in the inspector. */
    onShowCode?: () => void;
    /** The project folder (where breaktest.config.ts is): profile files are relative to it. */
    folder: string;
    /** The project's files, relative to `folder`. */
    files?: string[];
    /** Opens a file of the project in the code view; without it Edit is not offered. */
    onOpenFile?: (file: string) => void;
    onFilesChanged?: () => void;
  } = $props();

  const httpFields = { DNS: 'hosts', Proxy: 'proxy', Auth: 'auth', Certificates: 'clientCertificate' } as const;
  const profile: any = $derived(getIn(data, path) ?? {});
  // What the shared profile gives this one: its settings show where the profile sets none.
  const base: any = $derived(!isShared && shared && typeof shared === 'object' && !Array.isArray(shared) ? shared : null);
  const baseFiles: unknown[] = $derived(Array.isArray(base?.files) ? base.files : []);
  const inheritedHttp = (key: string) => profile.http?.[key] === undefined ? base?.http?.[key] : undefined;
  // Browser settings: for a project with a browser flow, and a profile that has them anyway.
  let tab = $state<string>('Variables');
  const tabs = $derived(['Variables', 'Test Data', 'Files', 'HTTP Settings', ...(browserProject || profile.browser !== undefined || computed?.browser !== undefined || tab === 'Browser' ? ['Browser'] : []), 'DNS', 'Proxy', 'Auth', 'Certificates']);
  const profileFiles: unknown[] = $derived(Array.isArray(profile.files) ? profile.files : []);
  let error = $state('');
  let creating = $state<string | null>(null);
  let previews = $state<Record<string, string[][] | string>>({});
  const abs = (file: string) => folder ? `${folder}/${file}` : file;

  function act(change: () => Json) {
    try { const next = change(); if (next !== data) onEdit(next); error = ''; }
    catch (e) { error = e instanceof Error ? e.message : String(e); }
  }
  // A file is copied into the project's data/ folder, which the save creates.
  async function importFile() {
    try {
      const chosen = await api.chooseDataFile();
      if (!chosen) return;
      const target = freeName(files, 'data', chosen.name.replace(/[\\/]/g, '') || 'data.csv');
      await api.save(abs(target), chosen.text);
      act(() => addProfileFile(data, path, target));
      onFilesChanged?.();
    } catch (e) { error = e instanceof Error ? e.message : String(e); }
  }
  async function createFile() {
    try {
      const { name, body } = newDataFile(creating ?? '', files);
      await api.save(abs(name), body);
      act(() => addProfileFile(data, path, name));
      creating = null;
      onFilesChanged?.();
      onOpenFile?.(name);
    } catch (e) { error = e instanceof Error ? e.message : String(e); }
  }
  const availableAssets = $derived(files.filter(f => !profile.assets?.includes(f) && !f.startsWith('.') && !f.endsWith('.d.ts') && f !== 'breaktest.config.ts'));
  const existing = $derived(dataFiles(files).filter(f => !profileFiles.some(p => fileOf(p) === f)));
  async function preview(file: string, delimiter?: string) {
    if (previews[file]) { delete previews[file]; return; }
    try { previews[file] = previewRows(await api.readFile(abs(file)), delimiter); }
    catch (e) { previews[file] = String(e); }
  }
  const option = (i: number, key: CsvKey, value: unknown) => act(() => setCsvOption(data, path, i, key, value));
  const show = (v: unknown) => v === undefined || v === null ? '' : String(v);
</script>

<div class="profile-editor">
  <div class="actions">
    {#if isShared}<span class="chip" title="Every profile starts from these settings">Shared by every profile</span>{/if}
    {#if profile.default === true}<span class="chip" title="Validation and tests that name no profile use it">Default profile</span>{/if}
  </div>
  {#if isShared}<p class="hint">Every profile starts from these settings. A profile's own variable, header or HTTP setting of the same name wins; its own test data and files replace these.</p>
  {:else if base}<p class="hint">Starts from the shared profile. Shown here: what this profile sets itself, and below it what it takes from the shared profile.</p>{/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}

  <nav aria-label="Profile settings">
    {#each tabs as item}<button class:active={tab === item} aria-pressed={tab === item} onclick={() => tab = item}>{item}</button>{/each}
  </nav>
  {#if tab === 'HTTP Settings'}
  <section>
    <SchemaForm {data} path={[...path, 'http']} {onEdit} inherited={base?.http} inheritedFrom="shared profile" exclude={[...Object.values(httpFields), "dnsPerUser", "dnsServer", "dnsFamily", "verifyCertificates"]} definition={{ $ref: '#/$defs/HttpSettings' }} />
    <div class="row">
      <span>Cookies</span>
      <Dropdown aria-label="Cookies per virtual user" unset={profile.cookies == null} value={show(profile.cookies)} onchange={v => act(() => !v ? deleteIn(data, [...path, 'cookies']) : placeKey(data, path, 'cookies', v === 'true'))} options={[{ value: '', label: base?.cookies != null ? `${base.cookies ? 'Enabled' : 'Disabled'} (shared profile)` : 'Enabled (default)' }, { value: 'true', label: 'Enabled' }, { value: 'false', label: 'Disabled' }]} />
    </div>
    <HeaderTable {data} path={[...path, 'headers']} title="Headers" {onEdit} />
    {@render inherited('headers', 'header')}
    <p class="hint">Sent with every request. A flow's overrides, the request's header sets and its own headers come on top.</p>
  </section>

  {:else if tab === 'Variables'}
  <section>
    <SchemaForm {data} path={[...path, 'variables']} {onEdit} label="variable" definition={{type:"object", additionalProperties:{type:"string"}}} />
    {@render inherited('variables', 'variable')}
  </section>

  {:else if tab === 'Files'}
  <section>
    <p class="hint">Custom files bundled with this profile, relative to the project folder.</p>
    {#if availableAssets.length}
      <Dropdown aria-label="Add project file" value="" placeholder="Add a project file…" options={availableAssets.map(f => ({value:f,label:f}))} onchange={f => { if (f) act(() => placeKey(data, path, 'assets', [...(profile.assets ?? []), f])); }}/>
    {/if}
    <SchemaForm {data} path={[...path, 'assets']} {onEdit} label="File" definition={{type:'array', items:{type:'string'}}}/>
    {#if Array.isArray(base?.assets) && base.assets.length}
      <p class="hint">{profile.assets === undefined ? `From the shared profile: ${base.assets.join(', ')}. Adding a file here replaces them for this profile.` : `Replaces the shared profile's files (${base.assets.join(', ')}).`}</p>
    {/if}
  </section>
  {:else if tab === 'Test Data'}
  <section>
    <p class="hint">CSV, JSON, YAML and XML datasets supply one record per iteration. Access each field through <code>vu.vars.column</code>. Paths are relative to the project folder.</p>
    {#each profileFiles as entry, i (i)}
      {@const file = fileOf(entry)}
      {@const structured = !!(entry && typeof entry === "object" && "records" in entry)}
      {@const csv = !structured && (typeof entry === "object" || !isValueFile(file))}
      {@const options: any = entry && typeof entry === 'object' ? entry : {}}
      <div class="file">
        <div class="file-head">
          <span class="badge">{structured ? file.split('.').pop()?.toUpperCase() : csv ? 'CSV' : 'values'}</span>
          <input class="mono path" aria-label="File {i + 1}" value={file} onchange={e => act(() => setFilePath(data, path, i, e.currentTarget.value.trim()))} />
          <button class="ghost" disabled={!onOpenFile} onclick={() => onOpenFile?.(file)} title={onOpenFile ? 'Open the file in the code view' : 'Open the file from Files in the explorer'}>Edit</button>
          {#if csv}<button class="ghost" onclick={() => preview(file, options.delimiter)}>{previews[file] ? 'Hide rows' : 'Read first 10 rows'}</button>{/if}
          <button class="ghost" aria-label="Remove {file} from the profile" title="Remove from the profile (the file stays)" onclick={() => act(() => removeProfileFile(data, path, i))}>✕</button>
        </div>
        {#if csv || structured}
          <details class="csv-options" open={Object.keys(options).some(k => k !== 'file' && k !== 'records')}>
          <summary>{csv ? "CSV" : "Record"} options{#if Object.keys(options).some(k => k !== 'file' && k !== 'records')}<span class="dim"> · {Object.keys(options).filter(k => k !== 'file' && k !== 'records').join(', ')}</span>{/if}</summary>
          <div class="csv">
            {#if csv}<label><span>Variable names</span><input value={Array.isArray(options.variables) ? options.variables.join(', ') : ''} placeholder="from the first line" title="Comma separated; empty: the first line names the columns" onchange={e => option(i, 'variables', e.currentTarget.value)} /></label>
            <label><span>First line</span>
              <Dropdown unset={options.header == null} value={show(options.header)} onchange={v => option(i, 'header', v === '' ? undefined : v === 'true')} options={[{ value: '', label: `Default (${Array.isArray(options.variables) && options.variables.length ? 'a row of data' : 'column names'})` }, { value: 'true', label: 'Column names (skipped as data)' }, { value: 'false', label: 'A row of data' }]} /></label>
            <label><span>Delimiter</span><input class="short" value={show(options.delimiter)} placeholder="," title="Use \t for a tab" onchange={e => option(i, 'delimiter', e.currentTarget.value)} /></label>
            <label><span>Quoted data</span>
              <Dropdown unset={options.quoted == null} value={show(options.quoted)} onchange={v => option(i, 'quoted', v === '' ? undefined : v === 'true')} options={[{ value: '', label: 'Default (allowed)' }, { value: 'true', label: 'Allowed' }, { value: 'false', label: 'Not parsed' }]} /></label>
            {/if}
            <label><span>Order</span>
              <Dropdown unset={options.order == null} value={show(options.order)} onchange={v => option(i, 'order', v)} options={[{ value: '', label: 'Default (sequential)' }, { value: 'sequential', label: 'Sequential' }, { value: 'random', label: 'Random' }]} /></label>
            {#if options.order === 'random'}<label><span>Seed</span><input class="short" value={show(options.seed)} placeholder="random each run" onchange={e => option(i, 'seed', e.currentTarget.value)} /></label>{/if}
            <label><span>At the end of the file</span>
              <Dropdown unset={options.onEnd == null} value={show(options.onEnd)} onchange={v => option(i, 'onEnd', v)} options={[{ value: '', label: 'Default (start again)' }, { value: 'recycle', label: 'Start again' }, { value: 'stopUser', label: 'Stop the user' }, { value: 'stopTest', label: 'Stop the test' }]} /></label>
            <label><span>Sharing</span>
              <Dropdown unset={options.sharing == null} value={show(options.sharing)} onchange={v => option(i, 'sharing', v)} options={[{ value: '', label: 'Default (all users)' }, { value: 'all', label: 'All users' }, { value: 'workload', label: 'Each flow entry' }, { value: 'user', label: 'Each user' }, ...(options.sharing === 'shared' || options.sharing === 'perUser' ? [{ value: options.sharing, label: options.sharing }] : [])]} /></label>
            <label><span>Next row</span>
              <Dropdown unset={options.advance == null} value={show(options.advance)} onchange={v => option(i, 'advance', v)} options={[{ value: '', label: 'Default (each iteration)' }, { value: 'iteration', label: 'Each iteration' }, { value: 'user', label: 'Once per user (kept across its iterations)' }]} /></label>
          </div>
          </details>
          {#if typeof previews[file] === 'string'}<p class="error">{previews[file]}</p>
          {:else if previews[file]}
            <table class="rows"><tbody>{#each previews[file] as row, r (r)}<tr>{#each row as cell}<td class:head={r === 0 && options.header !== false && !(Array.isArray(options.variables) && options.variables.length)}>{cell}</td>{/each}</tr>{/each}</tbody></table>
          {/if}
        {/if}
      </div>
    {/each}
    {#if baseFiles.length && profile.files === undefined}
      <div class="inherited">
        <p class="hint">From the shared profile. Adding a file here replaces them for this profile; copy them here to add to them.</p>
        {#each baseFiles as entry, i (i)}<div class="row-inherited"><span class="mono">{fileOf(entry)}</span></div>{/each}
        <button class="ghost" onclick={() => act(() => placeKey(data, path, 'files', baseFiles))}>Copy them here</button>
      </div>
    {:else if baseFiles.length}
      <p class="hint">These replace the shared profile's test data ({baseFiles.map(fileOf).join(', ')}).</p>
    {/if}
    {#if !profileFiles.length && !(baseFiles.length && profile.files === undefined)}<p class="dim">No files.</p>{/if}
    <div class="file-actions">
      <button onclick={importFile} title="Copy a file into the project's data folder and add it">Import file…</button>
      {#if creating === null}<button onclick={() => creating = freeName(files, 'data', 'users.csv')} title="An empty CSV file with a header row in the project's data folder">Create file…</button>
      {:else}<input class="mono" aria-label="New file name" bind:value={creating} onkeydown={e => { if (e.key === 'Enter') createFile(); if (e.key === 'Escape') creating = null; }} /><button class="primary" onclick={createFile}>Create</button><button class="ghost" onclick={() => creating = null}>Cancel</button>{/if}
      {#if existing.length}
        <Dropdown aria-label="Add a file of the project" value="" placeholder="Add an existing file…" onchange={f => { if (f) act(() => addProfileFile(data, path, f)); }} options={existing.map(f => ({ value: f, label: f }))} />
      {/if}
    </div>
  </section>
  {:else if tab === 'Browser'}
    <section><BrowserSettings {data} base={[...path, 'browser']} {onEdit} mode="profile" baseUrl={profile.http?.baseUrl} check={api.browserPatternCheck} {onShowCode} computed={computed?.browser} /></section>
  {:else if tab === 'DNS'}
    <section>
      <div class="row">
        <span>Address family</span>
        <Dropdown aria-label="DNS address family" value={profile.http?.dnsFamily ?? inheritedHttp('dnsFamily') ?? 'auto'}
          options={[{value: 'auto', label: 'Auto'}, {value: 'ipv4', label: 'IPv4 only'}, {value: 'ipv6', label: 'IPv6 only'}]}
          onchange={value => act(() => placeKey(data, [...path, 'http'], 'dnsFamily', value))}/>
      </div>
      {#if (profile.http?.dnsFamily ?? inheritedHttp('dnsFamily') ?? 'auto') !== 'auto'}<p class="hint">Browser flows: not applied. Chromium has no switch for the address family; it connects over IPv6 or IPv4 as the system offers and falls back between them by itself.</p>{/if}
      <label class="row" title="Browser flows: not applied, their users share a browser's resolver"><input type="checkbox" checked={(profile.http?.dnsPerUser ?? inheritedHttp('dnsPerUser')) === true} onchange={e => act(() => placeKey(data, [...path, 'http'], 'dnsPerUser', e.currentTarget.checked))}/> Resolve DNS separately for each virtual user</label>
      <label class="row">DNS server <input class="mono" placeholder={inheritedHttp('dnsServer') ? `${inheritedHttp('dnsServer')} (shared profile)` : 'System default'} value={profile.http?.dnsServer ?? ''} onchange={e => {
        const value = e.currentTarget.value.trim();
        act(() => value ? placeKey(data, [...path, 'http'], 'dnsServer', value) : deleteIn(data, [...path, 'http', 'dnsServer']));
      }}/></label>
      {#if profile.http?.dnsServer}<p class="hint">Browser flows: not applied. The browser resolves with the system's DNS servers.</p>{/if}
      <p class="hint">Map a request hostname to an IP address or another hostname. Browser flows use it too, in the browser bt starts (not in one given with <code>--browser-endpoint</code>).</p>
      <SchemaForm {data} path={[...path,'http','hosts']} {onEdit} label="DNS" definition={{type:"object",additionalProperties:{type:"string"}}}/>
      {@render inheritedWhole('hosts')}
    </section>
  {:else if tab === 'Certificates'}
    <section>
      <label class="row" title="Browser flows too, unless a browser context sets its own ignoreHTTPSErrors"><input type="checkbox" checked={(profile.http?.verifyCertificates ?? inheritedHttp('verifyCertificates')) === true} onchange={e => act(() => e.currentTarget.checked ? placeKey(data, [...path, 'http'], 'verifyCertificates', true) : base?.http?.verifyCertificates === true ? placeKey(data, [...path, 'http'], 'verifyCertificates', false) : deleteIn(data, [...path, 'http', 'verifyCertificates']))}/> Verify server certificates</label>
      <p class="hint">Off by default, as in JMeter and NeoLoad: self-signed and private-CA certificates of test environments are accepted. On, a certificate the public authorities do not vouch for fails the request. <code>bt run --verify-tls</code> turns checks on for one run.</p>
      <p class="hint">Client certificate (mutual TLS): presented to servers that ask for one.</p>
      <SchemaForm {data} path={[...path,'http','clientCertificate']} {onEdit} label="Certificates"/>
      {@render inheritedWhole('clientCertificate')}
    </section>
  {:else if tab in httpFields}
    <section>{#if tab === 'Proxy'}<p class="hint">Browser flows send through it too, per browser context.</p>{/if}<SchemaForm {data} path={[...path,'http',httpFields[tab as keyof typeof httpFields]]} {onEdit} label={tab}/>{@render inheritedWhole(httpFields[tab as keyof typeof httpFields])}</section>
  {/if}
</div>

{#snippet inherited(section: string, label: string)}
  {@const rows = base ? inheritedSettings(base, profile, section) : []}
  {#if rows.length}
    <div class="inherited">
      <p class="hint">From the shared profile{rows.some(r => r.overridden) ? '; struck through: set here instead' : ''}.</p>
      {#each rows as row (row.name)}
        <div class="row-inherited" class:overridden={row.overridden}>
          <span class="mono name">{row.name}</span>
          <span class="mono value">{typeof row.value === 'string' ? row.value : JSON.stringify(row.value)}</span>
          {#if !row.overridden}<button class="ghost" title="Give this profile its own value of this {label}" onclick={() => act(() => placeKey(data, [...path, section], row.name, row.value))}>Override</button>{/if}
        </div>
      {/each}
    </div>
  {/if}
{/snippet}
{#snippet inheritedWhole(key: string)}
  {#if base?.http?.[key] !== undefined}
    <p class="hint">{profile.http?.[key] === undefined ? 'From the shared profile' : 'Replaces the shared profile\'s'}: <code>{JSON.stringify(base.http[key])}</code>{profile.http?.[key] === undefined ? '. Setting it here replaces it whole.' : '.'}</p>
  {/if}
{/snippet}

<style>
  nav { display:flex; flex-wrap:wrap; gap:3px; border-bottom:1px solid var(--line); }
  nav button { background:transparent; border:0; border-radius:0; border-bottom:2px solid transparent; padding:7px 9px; color:var(--dim); }
  nav button.active { color:var(--accent); border-bottom-color:var(--accent); }
  .actions { display: flex; gap: 8px; align-items: center; margin-bottom: 6px; }
  .chip { color: var(--accent); border: 1px solid var(--accent); border-radius: 10px; padding: 1px 9px; font-weight: 600; font-size: 12px; }
  section { margin-top: 14px; border-top: 1px solid var(--line); padding-top: 10px; }

  .hint { color: var(--dim); font-size: 11px; margin: 0 0 8px; }
  .row, .csv label { display: grid; grid-template-columns: minmax(110px, 190px) minmax(0, 1fr); align-items: center; gap: 12px; margin: 6px 0; font-size: 12px; }
  .row :global(.dropdown), .csv :global(.dropdown), .csv input { max-width: 440px; width: 100%; }
  .csv input.short { max-width: 120px; }
  .file { border: 1px solid var(--line); border-radius: 6px; padding: 8px 10px; margin-bottom: 8px; }
  .file-head { display: flex; gap: 6px; align-items: center; }
  .file-head .path { flex: 1; min-width: 0; }
  .badge { font-size: 10px; color: var(--dim); border: 1px solid var(--line); border-radius: 4px; padding: 0 5px; }
  .csv-options summary { cursor: pointer; font-size: 12px; color: var(--dim); margin-top: 6px; }
  .csv { margin: 6px 0 0 12px; padding-left: 12px; border-left: 2px solid var(--line); }
  .rows { border-collapse: collapse; font-family: var(--mono); font-size: 11px; margin-top: 8px; display: block; overflow-x: auto; }
  .rows td { border: 1px solid var(--line); padding: 2px 6px; white-space: nowrap; }
  .rows td.head { color: var(--dim); font-weight: 600; }
  .file-actions { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; margin-top: 6px; }
  .file-actions input { min-width: 220px; }
  .error { color: var(--bad); font-size: 12px; }
  .dim { color: var(--dim); font-size: 12px; }
  .hint code { font-size: 11px; }
  .inherited { margin-top: 10px; padding: 6px 10px; border: 1px dashed var(--line); border-radius: 6px; }
  .row-inherited { display: grid; grid-template-columns: minmax(110px, 190px) minmax(0, 1fr) auto; align-items: center; gap: 12px; font-size: 12px; color: var(--dim); min-height: 24px; }
  .row-inherited .value { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .row-inherited.overridden .value { text-decoration: line-through; }
</style>
