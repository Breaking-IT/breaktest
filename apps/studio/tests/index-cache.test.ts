import test from 'node:test';
import assert from 'node:assert/strict';
import { buildIndex, loadIndex, namesOf, type EditorProject } from '../src/lib/yaml-refs.ts';
import { parsed, editable, clearParsed, hasAliases } from '../src/lib/yaml-cache.ts';
import { textChange } from '../src/lib/text-change.ts';

const flow = (n: number) => `name: Flow ${n}\nsteps:\n  - csv: {file: data/users.csv}\n  - request: {name: R${n}, path: /r, extract: {token${n}: {jsonpath: $.t}}}\n`;

test('the project index answers the same from its cache, and follows a changed CSV file', () => {
  const yaml = { '': 'version: 3\nname: P\n', 'flows/a.yaml': flow(1), 'flows/b.yaml': flow(2) };
  const first = buildIndex(yaml, { 'data/users.csv': 'email,password\n' });
  const again = buildIndex(yaml, { 'data/users.csv': 'email,password\n' });
  assert.deepEqual(again.definitions, first.definitions);
  assert.deepEqual(namesOf(first, 'variable'), ['email', 'password', 'token1', 'token2']);
  // The file names the CSV file: other columns give other variables, without a change to the YAML.
  const changed = buildIndex(yaml, { 'data/users.csv': 'email,pin\n' });
  assert.deepEqual(namesOf(changed, 'variable'), ['email', 'pin', 'token1', 'token2']);
  const unread = buildIndex(yaml, {});
  assert.equal(unread.unreadCsv.length, 2);
});

test('loading the index again reads only files whose stamp changed', async () => {
  const disk: Record<string, string> = { '': 'version: 3\nname: P\n', 'flows/a.yaml': flow(1), 'flows/b.yaml': flow(2), 'data/users.csv': 'email\n' };
  const stamps: Record<string, number> = { 'flows/a.yaml': 1, 'flows/b.yaml': 1, 'data/users.csv': 1 };
  const reads: string[] = [];
  const project: EditorProject = {
    file: '', files: Object.keys(disk).filter(Boolean),
    read: async (file) => { reads.push(file); return disk[file]; },
    stamp: (file) => stamps[file] === undefined ? undefined : `/p/${file}|${stamps[file]}`,
    open: () => {},
  };
  await loadIndex(project, disk['']);
  assert.deepEqual(reads.sort(), ['data/users.csv', 'flows/a.yaml', 'flows/b.yaml'], 'the open file is the text given');
  reads.length = 0;
  await loadIndex(project, disk['']);
  assert.deepEqual(reads, [], 'files whose stamp did not change are not read again');
  disk['flows/b.yaml'] = flow(3); stamps['flows/b.yaml'] = 2;
  reads.length = 0;
  const index = await loadIndex(project, disk['']);
  assert.deepEqual(reads, ['flows/b.yaml']);
  assert.ok(namesOf(index, 'variable').includes('token3'));
});

test('one parse per text: shared documents, handed over once for an edit', () => {
  clearParsed();
  const text = 'a: 1\n';
  const doc = parsed(text);
  assert.equal(parsed(text), doc);
  assert.equal(editable(text), doc, 'an edit takes the shared document');
  assert.notEqual(parsed(text), doc, 'and the cache reads the text again afterwards');
  assert.equal(hasAliases(parsed('a: &x 1\nb: *x\n')), true);
  assert.equal(hasAliases(parsed('a: 1\n')), false);
});

test('the editor replaces only the part of the text that changed', () => {
  assert.deepEqual(textChange('abcdef', 'abXYef'), { from: 2, to: 4, insert: 'XY' });
  assert.deepEqual(textChange('same', 'same'), { from: 4, to: 4, insert: '' });
  assert.deepEqual(textChange('aaa', 'aaaa'), { from: 3, to: 3, insert: 'a' });
  assert.deepEqual(textChange('', 'new'), { from: 0, to: 0, insert: 'new' });
  // A surrogate pair is never split.
  const change = textChange('x😀y', 'x😃y');
  assert.equal('x😀y'.slice(0, change.from) + change.insert + 'x😀y'.slice(change.to), 'x😃y');
  assert.equal(change.from, 1);
  for (const [a, b] of [['steps:\n  - a\n  - b\n', 'steps:\n  - b\n  - a\n'], ['abc', ''], ['', ''], ['aXa', 'aa']]) {
    const c = textChange(a, b);
    assert.equal(a.slice(0, c.from) + c.insert + a.slice(c.to), b);
  }
});
