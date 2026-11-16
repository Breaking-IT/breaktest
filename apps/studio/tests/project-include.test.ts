import test from 'node:test';
import assert from 'node:assert/strict';
import { parseDocument } from 'yaml';
import { readFileSync } from 'node:fs';
import { addInclude, ensureIncluded, includeCovers, includeEntries, removeInclude } from '../src/lib/project-include.ts';
import { fileKind, schemaModeline } from '../src/lib/yaml-schema.ts';
import { newProjectFiles } from '../src/lib/new-project.ts';
import { clearProjectIndex, loadIndex, namesOf, referenceAt, type EditorProject } from '../src/lib/yaml-refs.ts';

// The engine's tests run the same cases (crates/bt-plan/src/include.rs): both sides must give
// exactly these results.
const cases = JSON.parse(readFileSync(new URL('../../../crates/bt-plan/src/include-cases.json', import.meta.url), 'utf8'));
const outcome = (run: () => string | null) => { try { return run(); } catch { return 'error'; } };

test('shared cases: covering files by name', () => {
  for (const {entries, yes, no} of cases.covers) {
    for (const file of yes) assert.ok(includeCovers(entries, file), `${entries} covers ${file}`);
    for (const file of no) assert.ok(!includeCovers(entries, file), `${entries} does not cover ${file}`);
  }
});

test('shared cases: adding, ensuring and removing entries give the engine text', () => {
  for (const {manifest, entry, result} of cases.add) assert.equal(outcome(() => addInclude(manifest, entry)), result, `add ${entry} to ${JSON.stringify(manifest)}`);
  for (const {manifest, file, result} of cases.ensure) assert.equal(outcome(() => ensureIncluded(manifest, file)), result, `ensure ${file} in ${JSON.stringify(manifest)}`);
  for (const {manifest, file, result} of cases.remove) assert.equal(outcome(() => removeInclude(manifest, file)), result, `remove ${file} from ${JSON.stringify(manifest)}`);
});

test('shared cases: a $schema line says what a file is', () => {
  for (const {text, kind} of cases.modeline) assert.equal(schemaModeline(text), kind, JSON.stringify(text));
  assert.equal(fileKind('parts/x.yaml', cases.modeline[0].text), 'flow');
});

test('entries are read from the list', () => {
  assert.deepEqual(includeEntries('version: 3\ninclude: [flows/, "flows/*.yaml"]\n'), ['flows/', 'flows/*.yaml']);
  assert.deepEqual(includeEntries('version: 3\ninclude:\n  - flows/\n  - shared/headers/\n'), ['flows/', 'shared/headers/']);
  assert.deepEqual(includeEntries('version: 3\n'), []);
  assert.deepEqual(includeEntries('version: [3\n'), []);
});

test('a new project includes its flows folder; a first shared file adds its folder', () => {
  const { manifest } = newProjectFiles('shop');
  const entries = parseDocument(manifest).toJS().include;
  assert.deepEqual(entries, ['flows/']);
  assert.ok(manifest.includes('\ninclude: [flows/]\n'), 'on one line');
  for (const file of ['flows/main.yaml', 'flows/flow.yaml']) assert.equal(ensureIncluded(manifest, file), null, file);
  const withHeaders = ensureIncluded(manifest, 'shared/headers/headers.yaml')!;
  assert.equal(withHeaders, manifest.replace('include: [flows/]', 'include: [flows/, shared/headers/]'), 'only the list changes, comments stay');
  assert.deepEqual(Object.keys(parseDocument(manifest).toJS()), ['version', 'name', 'include', 'tests', 'profiles']);
});

test('the project index reads only the files the manifest includes', async () => {
  clearProjectIndex();
  const flow = (n: number) => `name: Flow ${n}\nsteps:\n  - request: {name: R${n}, path: /r, extract: {token${n}: {jsonpath: $.t}}}\n`;
  const disk: Record<string, string> = {
    '': 'version: 3\nname: P\ninclude: [flows/a.yaml, shared/headers/, parts/]\n',
    'flows/a.yaml': flow(1), 'flows/b.yaml': flow(2), 'shared/headers/api.yaml': 'Accept: a\n', 'shared/transactions/login.yaml': 'steps: []\n',
    'parts/login.yaml': '# yaml-language-server: $schema=../schemas/fragment.schema.json\nsteps: []\n',
  };
  const reads: string[] = [];
  const project: EditorProject = { file: '', files: Object.keys(disk).filter(Boolean), read: async (file) => { reads.push(file); return disk[file]; }, open: () => {} };
  const index = await loadIndex(project, disk['']);
  assert.deepEqual(reads.sort(), ['flows/a.yaml', 'parts/login.yaml', 'shared/headers/api.yaml']);
  assert.deepEqual(namesOf(index, 'flow'), ['a']);
  assert.deepEqual(namesOf(index, 'headerSet'), ['api']);
  // What a file outside the three folders is, its `$schema` line says.
  assert.deepEqual(namesOf(index, 'sharedBlock'), ['login']);
  assert.deepEqual(namesOf(index, 'variable'), ['token1']);
  // Without `include` a project is its manifest alone.
  reads.length = 0;
  const bare = await loadIndex({ ...project, read: async (file) => { reads.push(file); return disk[file]; } }, 'version: 3\nname: P\n');
  assert.deepEqual(reads, []);
  assert.deepEqual(namesOf(bare, 'flow'), []);
  // The file in the editor is read from the manifest on disk.
  const open = await loadIndex({ ...project, file: 'flows/a.yaml' }, disk['flows/a.yaml']);
  assert.deepEqual(namesOf(open, 'headerSet'), ['api']);
});

test('an include entry that names a file can be followed; a folder or pattern cannot', () => {
  const text = 'version: 3\nname: P\ninclude: [flows/, flows/co-*.yaml, shared/headers/api.yaml]\n';
  assert.equal(referenceAt(text, text.indexOf('flows/,') + 2), null);
  assert.equal(referenceAt(text, text.indexOf('co-') + 1), null);
  assert.deepEqual(referenceAt(text, text.indexOf('api.yaml'))?.name, 'shared/headers/api.yaml');
  assert.equal(referenceAt(text, text.indexOf('api.yaml'))?.kind, 'file');
});
