import test from 'node:test';
import assert from 'node:assert/strict';
import { buildIndex, contentFiles, loadIndex, namesOf, clearProjectIndex, projectIndexSize, LatestByFile, type EditorProject } from '../src/lib/yaml-refs.ts';
import { parsed, editable, clearParsed, hasAliases } from '../src/lib/yaml-cache.ts';
import { textChange } from '../src/lib/text-change.ts';
import { moveNode } from '../src/lib/plan-edit.ts';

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
  const disk: Record<string, string> = { '': 'version: 3\nname: P\ninclude: [flows/]\n', 'flows/a.yaml': flow(1), 'flows/b.yaml': flow(2), 'data/users.csv': 'email\n' };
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

test('one parse per text: shared documents, and an edit works on a copy', () => {
  clearParsed();
  const text = 'a: 1\n';
  const doc = parsed(text);
  assert.equal(parsed(text), doc);
  const copy = editable(text);
  assert.notEqual(copy, doc, 'an edit never changes the document readers hold');
  copy.set('a', 2);
  assert.equal(parsed(text), doc, 'the shared document stays cached');
  assert.equal(doc.get('a'), 1);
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

test('a failed edit leaves the shared document as its text says', () => {
  clearParsed();
  const text = 'flows:\n  main:\n    steps:\n      - request: &r {name: A, path: /a}\n      - request: {name: B, path: /b}\n      - request: *r\n';
  const doc = parsed(text);
  const alias = { kind: 'request', path: ['flows', 'main', 'steps', '2', 'request'] };
  const first = { kind: 'request', path: ['flows', 'main', 'steps', '0', 'request'] };
  assert.throws(() => moveNode(text, alias, first, 'before'), /alias/);
  assert.equal(parsed(text), doc, 'readers keep the same document');
  assert.equal(doc.getIn(['flows', 'main', 'steps', 1, 'request', 'name']), 'B');
  assert.equal(doc.getIn(['flows', 'main', 'steps', 0, 'request', 'name']), 'A');
});

test('the project index keeps one text per file, however often the file is edited', () => {
  clearProjectIndex();
  const plan = 'version: 3\nname: P\n';
  for (let version = 0; version < 120; version++) { const yaml = { '': plan, 'flows/a.yaml': flow(version) }; contentFiles(yaml); buildIndex(yaml, {}); }
  const size = projectIndexSize();
  assert.equal(size.files, 4, 'two files, each in the content-file and definition caches');
  assert.equal(size.chars, 2 * (plan.length + flow(119).length));
  clearProjectIndex();
  assert.deepEqual(projectIndexSize(), { files: 0, chars: 0 });
});

test('the per-file cache stays under its size, dropping the least recently used file', () => {
  const cache = new LatestByFile<number>(10);
  cache.set('a', '12345', 1); cache.set('b', '1234', 2);
  assert.equal(cache.get('a', '12345'), 1);
  cache.set('c', '123', 3);
  assert.equal(cache.get('b', '1234'), undefined, 'b was used least recently');
  assert.equal(cache.get('a', '12345'), 1);
  assert.equal(cache.get('a', 'other'), undefined, 'another text of a file is not answered');
  assert.ok(cache.chars <= 10);
});
