import test from 'node:test';
import assert from 'node:assert/strict';
import { parse } from 'yaml';
import { addProfileFile, removeProfileFile, setCsvOption, setFilePath, freeName, previewRows, isValueFile, dataFiles, newDataFile } from '../src/lib/profile-edit.ts';

// A profile's form model, as the profile form edits it (typescript-forms.ts).
const plan = `profiles:
  local:
    default: true # the laptop
    files:
      - data/users.csv
`;
const local = ['profiles', 'local'];
const files = (text: string) => parse(text).profiles.local.files;

test('files are added once and the list goes when its last file does', () => {
  const added = addProfileFile(plan, local, 'data/values.json');
  assert.deepEqual(files(added), ['data/users.csv', 'data/values.json']);
  assert.equal(addProfileFile(added, local, 'data/values.json'), added);
  // The engine reads a plain path by its extension: a CSV file named otherwise is `{ file }`.
  assert.deepEqual(files(addProfileFile(plan, local, 'data/rows.tsv')), ['data/users.csv', { file: 'data/rows.tsv' }]);
  const tsv = setCsvOption(addProfileFile(plan, local, 'data/rows.tsv'), local, 1, 'delimiter', '\\t');
  assert.deepEqual(files(setCsvOption(tsv, local, 1, 'delimiter', '')), ['data/users.csv', { file: 'data/rows.tsv' }]);
  assert.deepEqual(files(addProfileFile('profiles:\n  local: {}\n', local, 'a.csv')), ['a.csv']);
  const removed = removeProfileFile(plan, local, 0);
  assert.equal('files' in parse(removed).profiles.local, false);
  assert.match(removed, /# the laptop/);
});

test('a CSV option turns the path into an entry with options, and back when none is left', () => {
  let text = setCsvOption(plan, local, 0, 'sharing', 'user');
  assert.deepEqual(files(text), [{ file: 'data/users.csv', sharing: 'user' }]);
  text = setCsvOption(text, local, 0, 'variables', 'email, password,');
  assert.deepEqual(files(text)[0].variables, ['email', 'password']);
  assert.match(text, /variables: \[email, password\]/);
  text = setCsvOption(text, local, 0, 'header', false);
  assert.equal(files(text)[0].header, false);
  text = setCsvOption(text, local, 0, 'seed', '42');
  assert.equal(files(text)[0].seed, 42);
  assert.throws(() => setCsvOption(text, local, 0, 'seed', 'x'), /whole number/);
  text = setFilePath(text, local, 0, 'data/customers.csv');
  assert.equal(files(text)[0].file, 'data/customers.csv');
  for (const key of ['sharing', 'variables', 'header', 'seed'] as const) text = setCsvOption(text, local, 0, key, '');
  assert.deepEqual(files(text), ['data/customers.csv']);
});

test('helpers: free names, value files and a CSV preview', () => {
  assert.equal(freeName(['data/users.csv'], 'data', 'users.csv'), 'data/users-2.csv');
  assert.equal(freeName([], 'data', 'users.csv'), 'data/users.csv');
  // YAML value files are no longer read by the engine: JSON and XML are.
  assert.ok(!isValueFile('env/acc.yml'));
  assert.ok(isValueFile('env/acc.json') && isValueFile('env/acc.xml'));
  assert.ok(!isValueFile('data/users.csv'));
  assert.deepEqual(previewRows('sku;name\nA1;"Lamp; small"\n\n', ';'), [['sku', 'name'], ['A1', 'Lamp; small']]);
  assert.equal(previewRows('a\n'.repeat(20)).length, 10);
  assert.deepEqual(previewRows('a\tb\n', '\\t'), [['a', 'b']]);
});

test('a project offers its data files and creates new ones in data/', () => {
  const project = ['breaktest.config.ts', 'flows/a.ts', 'data/users.csv', 'data/rows.tsv', 'env/acc.json', 'env/acc.yaml', 'recorded/r1.json', 'tsconfig.json', 'package.json', 'node_modules/x/data.csv', '.vscode/settings.json', 'notes.txt'];
  assert.deepEqual(dataFiles(project), ['data/users.csv', 'data/rows.tsv', 'env/acc.json', 'notes.txt']);
  assert.deepEqual(newDataFile('orders.csv', []), { name: 'data/orders.csv', body: 'username,password\n' });
  assert.equal(newDataFile('data/orders', []).name, 'data/orders.csv');
  assert.equal(newDataFile('env/acc.json', []).body, '{}\n');
  assert.throws(() => newDataFile('values.yaml', []), /\.csv/);
  assert.throws(() => newDataFile('', []), /Enter a file name/);
  assert.throws(() => newDataFile('../x.csv', []), /inside the project/);
  assert.throws(() => newDataFile('data/users.csv', ['data/users.csv']), /already exists/);
});
