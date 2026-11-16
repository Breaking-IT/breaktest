import test from 'node:test';
import assert from 'node:assert/strict';
import { parseDocument } from 'yaml';
import { addInclude, ensureIncluded, includeCovers, includeEntries } from '../src/lib/project-include.ts';
import { newProjectFiles } from '../src/lib/new-project.ts';
import { clearProjectIndex, loadIndex, namesOf, referenceAt, type EditorProject } from '../src/lib/yaml-refs.ts';

test('folders, patterns and single files cover files by name', () => {
  const entries = ['flows/', 'shared/headers', 'shared/transactions/log*.yaml', 'extra/one.yaml', './deep/**/*.yaml'];
  for (const file of ['flows/browse.yaml', 'flows/a.yml', 'shared/headers/api.yaml', 'shared/transactions/login.yaml', 'extra/one.yaml', 'deep/a/b/c.yaml']) assert.ok(includeCovers(entries, file), file);
  for (const file of ['flows/sub/x.yaml', 'flows/readme.md', 'shared/transactions/home.yaml', 'extra/two.yaml', 'flows.yaml']) assert.ok(!includeCovers(entries, file), file);
  assert.deepEqual(includeEntries('version: 3\ninclude: [flows/, "flows/*.yaml"]\n'), ['flows/', 'flows/*.yaml']);
  assert.deepEqual(includeEntries('version: 3\ninclude:\n  - flows/\n  - shared/headers/\n'), ['flows/', 'shared/headers/']);
  assert.deepEqual(includeEntries('version: 3\n'), []);
  assert.deepEqual(includeEntries('version: [3\n'), []);
});

test('an entry is added to the list, comments and layout kept', () => {
  const flow = '# Project\nversion: 3\nname: Shop # the shop\ninclude: [flows/] # what is read\n\n# Tests\ntests: {}\n';
  assert.equal(addInclude(flow, 'shared/headers/'), flow.replace('[flows/]', '[flows/, shared/headers/]'));
  const block = 'version: 3\ninclude:\n  - flows/\n  # the rest\n  - shared/headers/\ntests: {}\n';
  assert.equal(addInclude(block, 'flows/*.yml'), block.replace('  - shared/headers/\n', '  - shared/headers/\n  - flows/*.yml\n'));
  const none = '# Project\nversion: 3\nname: Shop\n\n# Tests: who runs what\ntests: {}\n';
  assert.equal(addInclude(none, 'flows/'), '# Project\nversion: 3\nname: Shop\ninclude: [flows/]\n\n# Tests: who runs what\ntests: {}\n');
  assert.throws(() => addInclude('version: 3\ninclude: flows/\n', 'x/'));
});

test('the folder of a new file is included once', () => {
  const first = ensureIncluded('version: 3\nname: P\n', 'flows/new.yaml')!;
  assert.equal(first, 'version: 3\nname: P\ninclude: [flows/]\n');
  assert.equal(ensureIncluded(first, 'flows/other.yaml'), null);
  assert.equal(ensureIncluded(first, 'shared/headers/api.yaml'), 'version: 3\nname: P\ninclude: [flows/, shared/headers/]\n');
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
