<script lang="ts">
  // The profile screen: an environment's HTTP settings, headers, variables and files. Profiles
  // stand alone, so a copy holds every setting itself.
  import { parseDocument } from 'yaml';
  import { parsed } from './yaml-cache.ts';
  import { writeYaml } from "./yaml-write.ts";
  import SchemaForm from './SchemaForm.svelte';
  import HeaderTable from './HeaderTable.svelte';
  import { setDefaultProfile, duplicateProfile } from './plan-edit';
  import { placeKey } from './key-order';
  import { addProfileFile, removeProfileFile, setCsvOption, setFilePath, fileOf, isValueFile, freeName, previewRows, type CsvKey } from './profile-edit';
  import type { Backend } from './backend';

  let { text, path, onEdit, api, folder, files = [], onOpenFile, onSelect, onFilesChanged }: {
    text: string; path: (string | number)[]; onEdit: (text: string) => void; api: Backend;
    /** The folder profile files are relative to: the project folder, or the plan file's. */
    folder: string;
    /** Files beside the plan, relative to `folder`. */
    files?: string[];
    onOpenFile: (file: string) => void;
    onSelect: (path: string[]) => void;
    onFilesChanged?: () => void;
  } = $props();

  const doc = $derived(parsed(text));
  const profile: any = $derived((doc.getIn(path, true) as any)?.toJSON?.() ?? {});
  const id = $derived(String(path.at(-1)));
  const profileFiles: unknown[] = $derived(Array.isArray(profile.files) ? profile.files : []);
  let error = $state('');
  let creating = $state<string | null>(null);
  let previews = $state<Record<string, string[][] | string>>({});
  const abs = (file: string) => folder ? `${folder}/${file}` : file;

  function act(change: () => string) {
    try { const next = change(); if (next !== text) onEdit(next); error = ''; }
    catch (e) { error = e instanceof Error ? e.message : String(e); }
  }
  function duplicate() {
    try { const copy = duplicateProfile(text, id); onEdit(copy.text); onSelect(copy.path); error = ''; }
    catch (e) { error = String(e); }
  }
  async function importFile() {
    try {
      const source = await api.pickDataFile();
      if (!source) return;
      const name = source.split(/[\\/]/).pop() || 'data.csv';
      const target = freeName(files, 'data', name);
      await api.save(abs(target), await api.readFile(source));
      act(() => addProfileFile(text, path, target));
      onFilesChanged?.();
    } catch (e) { error = String(e); }
  }
  async function createFile() {
    const name = (creating ?? '').trim().replace(/^\/+/, '');
    if (!name) { error = 'Enter a file name, for example data/users.csv.'; return; }
    if (files.includes(name)) { error = `${name} already exists; add it from the list instead.`; return; }
    try {
      const body = /\.csv$/i.test(name) ? 'username,password\n' : /\.json$/i.test(name) ? '{}\n' : /\.xml$/i.test(name) ? '<values/>\n' : 'name: value\n';
      await api.save(abs(name), body);
      act(() => addProfileFile(text, path, name));
      creating = null;
      onFilesChanged?.();
      onOpenFile(name);
    } catch (e) { error = String(e); }
  }
  async function preview(file: string, delimiter?: string) {
    if (previews[file]) { delete previews[file]; return; }
    try { previews[file] = previewRows(await api.readFile(abs(file)), delimiter); }
    catch (e) { previews[file] = String(e); }
  }
  const option = (i: number, key: CsvKey, value: unknown) => act(() => setCsvOption(text, path, i, key, value));
  const show = (v: unknown) => v === undefined || v === null ? '' : String(v);
</script>

<div class="profile-editor">
  <div class="actions">
    {#if profile.default === true}<span class="chip" title="Validation and tests that name no profile use it">Default profile</span>
    {:else}<button onclick={() => act(() => setDefaultProfile(text, id))}>Set as default profile</button>{/if}
    <button onclick={duplicate} title="A copy with every setting of this one; profiles do not inherit">Duplicate profile</button>
  </div>
  {#if error}<p class="error" role="alert">{error}</p>{/if}

  <section>
    <h4>HTTP settings</h4>
    <SchemaForm {text} document={doc} path={[...path, 'http']} {onEdit} definition={{ $ref: '#/$defs/HttpSettings' }} />
    <div class="row">
      <span>Cookies</span>
      <select class:unset={profile.cookies == null} value={show(profile.cookies)} onchange={e => act(() => { const d = parseDocument(text); const v = e.currentTarget.value; if (!v) d.deleteIn([...path, 'cookies']); else placeKey(d, path, 'cookies', v === 'true'); return writeYaml(d); })}>
        <option value="">Default (a cookie jar per user)</option><option value="true">A cookie jar per user</option><option value="false">No cookies</option>
      </select>
    </div>
    <SchemaForm {text} document={doc} path={[...path, 'scripts', 'timeout']} {onEdit} label="Script timeout" definition={{ anyOf: [{ $ref: '#/$defs/Duration' }, { type: 'null' }] }} />
  </section>

  <section>
    <HeaderTable {text} path={[...path, 'headers']} title="Headers" {onEdit} />
    <p class="hint">Sent with every request. A flow's overrides, the request's header sets and its own headers come on top.</p>
  </section>

  <section>
    <h4>Variables</h4>
    <SchemaForm {text} document={doc} path={[...path, 'variables']} {onEdit} label="variable" />
  </section>

  <section>
    <h4>Files</h4>
    <p class="hint">A .yaml, .json or .xml file sets a variable per value when a user starts. A .csv file gives every iteration its next row, a variable per column. Paths are relative to {folder ? 'the project folder' : 'the plan file'}.</p>
    {#each profileFiles as entry, i (i)}
      {@const file = fileOf(entry)}
      {@const csv = !isValueFile(file)}
      {@const options: any = entry && typeof entry === 'object' ? entry : {}}
      <div class="file">
        <div class="file-head">
          <span class="badge">{csv ? 'CSV' : 'values'}</span>
          <input class="mono path" aria-label="File {i + 1}" value={file} onchange={e => act(() => setFilePath(text, path, i, e.currentTarget.value.trim()))} />
          <button class="ghost" onclick={() => onOpenFile(file)} title="Open the file in the editor">Edit</button>
          {#if csv}<button class="ghost" onclick={() => preview(file, options.delimiter)}>{previews[file] ? 'Hide rows' : 'Read first 10 rows'}</button>{/if}
          <button class="ghost" aria-label="Remove {file} from the profile" title="Remove from the profile (the file stays)" onclick={() => act(() => removeProfileFile(text, path, i))}>✕</button>
        </div>
        {#if csv}
          <details class="csv-options" open={Object.keys(options).some(k => k !== 'file')}>
          <summary>CSV options{#if Object.keys(options).some(k => k !== 'file')}<span class="dim"> · {Object.keys(options).filter(k => k !== 'file').join(', ')}</span>{/if}</summary>
          <div class="csv">
            <label><span>Variable names</span><input value={Array.isArray(options.variables) ? options.variables.join(', ') : ''} placeholder="from the first line" title="Comma separated; empty: the first line names the columns" onchange={e => option(i, 'variables', e.currentTarget.value)} /></label>
            <label><span>First line</span>
              <select class:unset={options.header == null} value={show(options.header)} onchange={e => option(i, 'header', e.currentTarget.value === '' ? undefined : e.currentTarget.value === 'true')}>
                <option value="">Default ({Array.isArray(options.variables) && options.variables.length ? 'a row of data' : 'column names'})</option><option value="true">Column names (skipped as data)</option><option value="false">A row of data</option>
              </select></label>
            <label><span>Delimiter</span><input class="short" value={show(options.delimiter)} placeholder="," title="Use \t for a tab" onchange={e => option(i, 'delimiter', e.currentTarget.value)} /></label>
            <label><span>Quoted data</span>
              <select class:unset={options.quoted == null} value={show(options.quoted)} onchange={e => option(i, 'quoted', e.currentTarget.value === '' ? undefined : e.currentTarget.value === 'true')}>
                <option value="">Default (allowed)</option><option value="true">Allowed</option><option value="false">Not parsed</option>
              </select></label>
            <label><span>Order</span>
              <select class:unset={options.order == null} value={show(options.order)} onchange={e => option(i, 'order', e.currentTarget.value)}>
                <option value="">Default (sequential)</option><option value="sequential">Sequential</option><option value="random">Random</option>
              </select></label>
            {#if options.order === 'random'}<label><span>Seed</span><input class="short" value={show(options.seed)} placeholder="random each run" onchange={e => option(i, 'seed', e.currentTarget.value)} /></label>{/if}
            <label><span>At the end of the file</span>
              <select class:unset={options.onEnd == null} value={show(options.onEnd)} onchange={e => option(i, 'onEnd', e.currentTarget.value)}>
                <option value="">Default (start again)</option><option value="recycle">Start again</option><option value="stopUser">Stop the user</option><option value="stopTest">Stop the test</option>
              </select></label>
            <label><span>Sharing</span>
              <select class:unset={options.sharing == null} value={show(options.sharing)} onchange={e => option(i, 'sharing', e.currentTarget.value)}>
                <option value="">Default (all users)</option><option value="all">All users</option><option value="workload">Each flow entry</option><option value="user">Each user</option>
                {#if options.sharing === 'shared' || options.sharing === 'perUser'}<option value={options.sharing}>{options.sharing}</option>{/if}
              </select></label>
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
      {#if creating === null}<button onclick={() => creating = freeName(files, 'data', 'users.csv')}>Create file…</button>
      {:else}<input class="mono" aria-label="New file name" bind:value={creating} onkeydown={e => { if (e.key === 'Enter') createFile(); if (e.key === 'Escape') creating = null; }} /><button class="primary" onclick={createFile}>Create</button><button class="ghost" onclick={() => creating = null}>Cancel</button>{/if}
      {#if files.filter(f => !profileFiles.some(p => fileOf(p) === f) && /\.(csv|txt|tsv|ya?ml|json|xml)$/i.test(f) && !/^(flows|shared)\//.test(f) && f !== 'breaktest.yaml').length}
        <select aria-label="Add a file of the project" value="" onchange={e => { const f = e.currentTarget.value; e.currentTarget.value = ''; if (f) act(() => addProfileFile(text, path, f)); }}>
          <option value="">Add an existing file…</option>
          {#each files.filter(f => !profileFiles.some(p => fileOf(p) === f) && /\.(csv|txt|tsv|ya?ml|json|xml)$/i.test(f) && !/^(flows|shared)\//.test(f) && f !== 'breaktest.yaml') as f (f)}<option value={f}>{f}</option>{/each}
        </select>
      {/if}
    </div>
  </section>
</div>

<style>
  .actions { display: flex; gap: 8px; align-items: center; margin-bottom: 6px; }
  .chip { color: var(--accent); border: 1px solid var(--accent); border-radius: 10px; padding: 1px 9px; font-weight: 600; font-size: 12px; }
  section { margin-top: 14px; border-top: 1px solid var(--line); padding-top: 10px; }
  h4 { margin: 0 0 8px; font-size: 13px; }
  .hint { color: var(--dim); font-size: 11px; margin: 0 0 8px; }
  .row, .csv label { display: grid; grid-template-columns: minmax(110px, 190px) minmax(0, 1fr); align-items: center; gap: 12px; margin: 6px 0; font-size: 12px; }
  .row select, .csv select, .csv input { max-width: 440px; width: 100%; }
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
</style>
