import test from 'node:test';
import assert from 'node:assert/strict';
import { createIn, nameError, relativeError, renameIn, renamedPath, taken } from '../src/lib/file-actions.ts';

const ROOT = 'p';
const project = () => new Map([
  ['p/breaktest.config.ts', 'config'],
  ['p/flows/browse.ts', 'browse'],
  ['p/flows/checkout.ts', 'checkout'],
  ['p/data/users.csv', 'name\n'],
]);

test('a name is one plain path component', () => {
  for (const bad of ['', '  ', '.', '..', 'a/b', 'a\\b', '../x', '/etc', 'a\0b']) assert.ok(nameError(bad), JSON.stringify(bad));
  assert.equal(nameError('notes.txt'), null);
  assert.equal(nameError(' .env '), null);
});

test('a relative path stays below the project folder', () => {
  for (const bad of ['..', '../x', 'a/../b', 'a/./b', '/etc', '\\x', 'C:/x', 'a//b', 'a/']) assert.ok(relativeError(bad), bad);
  assert.equal(relativeError(''), null);
  assert.equal(relativeError('data/nested'), null);
});

test('a renamed path follows a file or a folder', () => {
  assert.equal(renamedPath('flows/a.ts', 'flows/a.ts', 'flows/b.ts'), 'flows/b.ts');
  assert.equal(renamedPath('flows/a.ts', 'flows', 'steps'), 'steps/a.ts');
  assert.equal(renamedPath('flowsx/a.ts', 'flows', 'steps'), null);
  assert.equal(renamedPath('flows', 'flows/a.ts', 'flows/b.ts'), null);
});

test('a name is taken by a file or by a folder holding files', () => {
  const files = [...project().keys()];
  assert.ok(taken(files, 'p/flows'));
  assert.ok(taken(files, 'p/flows/browse.ts'));
  assert.ok(!taken(files, 'p/flow'));
  assert.ok(!taken(files, 'p/flows/browse'));
});

test('a new file is empty, in the folder asked for, and never replaces one', () => {
  const files = project();
  assert.equal(createIn(files, ROOT, 'data', 'more.csv'), 'data/more.csv');
  assert.equal(files.get('p/data/more.csv'), '');
  assert.equal(createIn(files, ROOT, '', 'README.md'), 'README.md');
  assert.throws(() => createIn(files, ROOT, 'data', 'users.csv'), /already exists/);
  assert.equal(files.get('p/data/users.csv'), 'name\n');
  assert.throws(() => createIn(files, ROOT, '', 'flows'), /already exists/);
  assert.throws(() => createIn(files, ROOT, '..', 'x.ts'), /inside the project/);
  assert.throws(() => createIn(files, ROOT, 'data', '../x.ts'), /not a file name/);
  assert.ok(![...files.keys()].some(f => !f.startsWith('p/')));
});

test('a rename stays in its folder and refuses a taken name', () => {
  const files = project();
  assert.equal(renameIn(files, ROOT, 'flows/browse.ts', 'shop.ts', 'p/breaktest.config.ts'), 'flows/shop.ts');
  assert.equal(files.get('p/flows/shop.ts'), 'browse');
  assert.ok(!files.has('p/flows/browse.ts'));
  assert.throws(() => renameIn(files, ROOT, 'flows/shop.ts', 'checkout.ts', 'p/breaktest.config.ts'), /already exists/);
  assert.equal(files.get('p/flows/checkout.ts'), 'checkout');
  assert.equal(files.get('p/flows/shop.ts'), 'browse');
  assert.throws(() => renameIn(files, ROOT, 'flows/shop.ts', '../shop.ts', 'p/breaktest.config.ts'), /not a file name/);
  assert.throws(() => renameIn(files, ROOT, '../flows/shop.ts', 'x.ts', 'p/breaktest.config.ts'), /inside the project/);
  assert.throws(() => renameIn(files, ROOT, 'flows/missing.ts', 'x.ts', 'p/breaktest.config.ts'), /does not exist/);
  assert.equal(renameIn(files, ROOT, 'flows/shop.ts', 'shop.ts', 'p/breaktest.config.ts'), 'flows/shop.ts');
  // A folder takes its files along.
  assert.equal(renameIn(files, ROOT, 'flows', 'steps', 'p/breaktest.config.ts'), 'steps');
  assert.deepEqual([...files.keys()].filter(f => f.startsWith('p/steps/')).sort(), ['p/steps/checkout.ts', 'p/steps/shop.ts']);
  assert.throws(() => renameIn(files, ROOT, 'steps', 'data', 'p/breaktest.config.ts'), /already exists/);
});

test('the configuration, and a folder holding the plan, keep their names', () => {
  const files = project();
  assert.throws(() => renameIn(files, ROOT, 'breaktest.config.ts', 'x.ts', 'p/breaktest.config.ts'), /keeps its name/);
  assert.throws(() => renameIn(files, ROOT, 'flows', 'steps', 'p/flows/browse.ts'), /keeps its name/);
  assert.ok(files.has('p/breaktest.config.ts'));
});
