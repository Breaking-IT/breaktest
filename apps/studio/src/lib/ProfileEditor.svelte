<script lang="ts">
  import SettingHelp from './SettingHelp.svelte';
  // The profile screen: an environment's HTTP settings, headers, variables and files. Setting the
  // default profile and copying one are in the explorer's menu: they change other profiles too.
  import { deleteIn, getIn, type Json } from './form-value';
  import SchemaForm from './SchemaForm.svelte';
  import HeaderTable from './HeaderTable.svelte';
  import Dropdown from './Dropdown.svelte';
  import { placeKey } from './key-order';
  import BrowserSettings from './BrowserSettings.svelte';
  import { addProfileFile, removeProfileFile, setCsvOption, setFilePath, fileOf, isValueFile, freeName, previewRows, dataFiles, newDataFile, type CsvKey } from './profile-edit';
  import { readHead, type Backend } from './backend';

  let { data, path, onEdit, api, folder, files = [], onOpenFile, onFilesChanged, browserProject = false, computed, onShowCode }: {
    data: Json; path: (string | number)[]; onEdit: (data: Json) => void; api: Backend;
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
    // Ten rows need only the start of the file, however large it is.
    try { previews[file] = previewRows((await readHead(api, abs(file), 256 * 1024)).text, delimiter); }
    catch (e) { previews[file] = String(e); }
  }
  const option = (i: number, key: CsvKey, value: unknown) => act(() => setCsvOption(data, path, i, key, value));
  const show = (v: unknown) => v === undefined || v === null ? '' : String(v);
</script>

{#snippet caption(label: string, text: string)}
  <span class="caption">{label}<SettingHelp {label} {text} /></span>
{/snippet}

<div class="profile-editor">
  <div class="actions">
    {#if profile.default === true}<span class="chip" title="Validation and tests that name no profile use it">Default profile</span>{/if}
  </div>
  {#if error}<p class="error" role="alert">{error}</p>{/if}

  <nav aria-label="Profile settings">
    {#each tabs as item}<button class:active={tab === item} aria-pressed={tab === item} onclick={() => tab = item}>{item}</button>{/each}
  </nav>
  {#if tab === 'HTTP Settings'}
  <section>
    <SchemaForm tooltips {data} path={[...path, 'http']} {onEdit} exclude={[...Object.values(httpFields), "dnsPerUser", "dnsServer", "dnsFamily", "verifyCertificates"]} definition={{ $ref: '#/$defs/HttpSettings' }} />
    <div class="row">
      {@render caption("Cookies", "Keep a separate cookie jar for each virtual user.")}
      <Dropdown aria-label="Cookies per virtual user" unset={profile.cookies == null} value={show(profile.cookies)} onchange={v => act(() => !v ? deleteIn(data, [...path, 'cookies']) : placeKey(data, path, 'cookies', v === 'true'))} options={[{ value: '', label: 'Enabled (default)' }, { value: 'true', label: 'Enabled' }, { value: 'false', label: 'Disabled' }]} />
    </div>
    <HeaderTable {data} path={[...path, 'headers']} title="Headers" help="These headers apply to every request. Flow overrides, header sets and individual request headers can override them." {onEdit} />
  </section>

  {:else if tab === 'Variables'}
  <section>
    <SchemaForm tooltips {data} path={[...path, 'variables']} {onEdit} label="variable" definition={{type:"object", additionalProperties:{type:"string"}}} />
  </section>

  {:else if tab === 'Files'}
  <section>
    <h4>{@render caption("Bundled files", "Add custom files to this profile using paths relative to the project folder.")}</h4>
    {#if availableAssets.length}
      <Dropdown aria-label="Add project file" value="" placeholder="Add a project file…" options={availableAssets.map(f => ({value:f,label:f}))} onchange={f => { if (f) act(() => placeKey(data, path, 'assets', [...(profile.assets ?? []), f])); }}/>
    {/if}
    <SchemaForm tooltips {data} path={[...path, 'assets']} {onEdit} label="File" definition={{type:'array', items:{type:'string'}}}/>
  </section>
  {:else if tab === 'Test Data'}
  <section>
    <h4>{@render caption("Datasets", "CSV, JSON, YAML and XML files supply one record per iteration by default. Read fields through vu.vars.column. Paths are relative to the project folder.")}</h4>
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
            {#if csv}<div class="row">{@render caption("Variable names", "Separate names with commas. Leave this blank to use the first row as column names.")}<input aria-label="Variable names" value={Array.isArray(options.variables) ? options.variables.join(', ') : ''} placeholder="from the first line" onchange={e => option(i, 'variables', e.currentTarget.value)} /></div>
            <label><span>First line</span>
              <Dropdown unset={options.header == null} value={show(options.header)} onchange={v => option(i, 'header', v === '' ? undefined : v === 'true')} options={[{ value: '', label: `Default (${Array.isArray(options.variables) && options.variables.length ? 'a row of data' : 'column names'})` }, { value: 'true', label: 'Column names (skipped as data)' }, { value: 'false', label: 'A row of data' }]} /></label>
            <div class="row">{@render caption("Delimiter", "Use \\t for a tab.")}<input aria-label="Delimiter" class="short" value={show(options.delimiter)} placeholder="," onchange={e => option(i, 'delimiter', e.currentTarget.value)} /></div>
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
    {#if !profileFiles.length}<p class="dim">No files.</p>{/if}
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
        {@render caption("Address family", "Auto allows IPv4 and IPv6. Browser flows use Chromium’s automatic address selection.")}
        <Dropdown aria-label="DNS address family" value={profile.http?.dnsFamily ?? 'auto'}
          options={[{value: 'auto', label: 'Auto'}, {value: 'ipv4', label: 'IPv4 only'}, {value: 'ipv6', label: 'IPv6 only'}]}
          onchange={value => act(() => placeKey(data, [...path, 'http'], 'dnsFamily', value))}/>
      </div>
      <div class="toggle">
        <label><input type="checkbox" checked={profile.http?.dnsPerUser === true} onchange={e => act(() => placeKey(data, [...path, 'http'], 'dnsPerUser', e.currentTarget.checked))}/> Resolve DNS separately for each virtual user</label>
        <SettingHelp label="Per-user DNS" text="Browser users share a resolver, so this setting only affects non-browser requests." />
      </div>
      <div class="row">
        {@render caption("DNS server", "Enter an IP address with an optional port. Browser flows always use the system DNS servers.")}
        <input aria-label="DNS server" class="mono" placeholder="System default" value={profile.http?.dnsServer ?? ''} onchange={e => {
        const value = e.currentTarget.value.trim();
        act(() => value ? placeKey(data, [...path, 'http'], 'dnsServer', value) : deleteIn(data, [...path, 'http', 'dnsServer']));
      }}/>
      </div>
      {#if (profile.http?.dnsFamily ?? 'auto') !== 'auto' || profile.http?.dnsPerUser || profile.http?.dnsServer}
        <p class="hint">Browser flows ignore the DNS settings above.</p>
      {/if}
      <h4>{@render caption("Host mappings", "Map a hostname to an IP address or another hostname. This also applies to browsers started by BreakTest, but not to browsers connected via --browser-endpoint.")}</h4>
      <SchemaForm tooltips {data} path={[...path,'http','hosts']} {onEdit} label="DNS" definition={{type:"object",additionalProperties:{type:"string"}}}/>
    </section>
  {:else if tab === 'Certificates'}
    <section>
      <div class="toggle">
        <label><input type="checkbox" checked={profile.http?.verifyCertificates === true} onchange={e => act(() => e.currentTarget.checked ? placeKey(data, [...path, 'http'], 'verifyCertificates', true) : deleteIn(data, [...path, 'http', 'verifyCertificates']))}/> Verify server certificates</label>
        <SettingHelp label="Verify server certificates" text="Reject certificates that public certificate authorities do not trust. Browser contexts can override this with ignoreHTTPSErrors. Use bt run --verify-tls to enable verification for one run." />
      </div>
      {#if !profile.http?.verifyCertificates}<p class="hint">Verification is off. Self-signed and private CA certificates are accepted.</p>{/if}
      <h4>{@render caption("Client certificate", "For mutual TLS, provide a PEM certificate chain and private key. The client presents the certificate when a server requests it.")}</h4>
      <SchemaForm tooltips {data} path={[...path,'http','clientCertificate']} {onEdit} label="Certificates"/>
    </section>
  {:else if tab in httpFields}
    <section>
      {#if tab === 'Proxy'}<h4>{@render caption("Proxy server", "Route requests through this proxy. Browser flows use it for each browser context.")}</h4>{/if}
      <SchemaForm tooltips {data} path={[...path,'http',httpFields[tab as keyof typeof httpFields]]} {onEdit} label={tab}/>
    </section>
  {/if}
</div>

<style>
  nav { display:flex; flex-wrap:wrap; gap:3px; border-bottom:1px solid var(--line); }
  nav button { background:transparent; border:0; border-radius:0; border-bottom:2px solid transparent; padding:7px 9px; color:var(--dim); }
  nav button.active { color:var(--accent); border-bottom-color:var(--accent); }
  .actions { display: flex; gap: 8px; align-items: center; margin-bottom: 6px; }
  .chip { color: var(--accent); border: 1px solid var(--accent); border-radius: 10px; padding: 1px 9px; font-weight: 600; font-size: 12px; }
  section { margin-top: 14px; }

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
  h4 { font-size: 12px; margin: 14px 0 6px; }
  h4:first-child { margin-top: 0; }
  .caption, .toggle, .toggle label { display: flex; align-items: center; gap: 4px; font-size: 12px; }
  .toggle { margin: 8px 0; }
  .toggle input { margin: 0 3px 0 0; }
  .row input { max-width: 440px; min-width: 0; }
</style>
