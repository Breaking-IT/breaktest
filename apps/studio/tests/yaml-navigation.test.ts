import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {EditorState, EditorSelection} from '@codemirror/state';
import {buildIndex, definitionsOf, loadIndex, referenceAt, templateAt, valueFile, type EditorProject} from '../src/lib/yaml-refs.ts';
import {hoverInfo, keyInfo} from '../src/lib/yaml-hover.ts';
import {yamlSuggestions, type PlanCompletion} from '../src/lib/yaml-complete.ts';
import {fileKind, plainOf, schemas} from '../src/lib/yaml-schema.ts';
import {indentWidth, shiftLines, indentLines, outdentLines} from '../src/lib/yaml-indent.ts';

const shop = new URL('../../../examples/shop/', import.meta.url);
const shopFiles: Record<string, string> = {
  '': readFileSync(new URL('breaktest.yaml', shop), 'utf8'),
  'flows/browse.yaml': readFileSync(new URL('flows/browse.yaml', shop), 'utf8'),
  'flows/checkout.yaml': readFileSync(new URL('flows/checkout.yaml', shop), 'utf8'),
  'shared/home.yaml': readFileSync(new URL('shared/home.yaml', shop), 'utf8'),
  'data/customers.csv': readFileSync(new URL('data/customers.csv', shop), 'utf8'),
  'scripts/iban.js': readFileSync(new URL('scripts/iban.js', shop), 'utf8'),
};
const project = (file: string, opened: string[] = []): EditorProject => ({
  file, mainLabel: 'breaktest.yaml', files: Object.keys(shopFiles).filter(Boolean),
  read: async (f) => { opened.push(f); if (shopFiles[f] === undefined) throw new Error('missing'); return shopFiles[f]; },
  open: () => {},
});
const refAt = (text: string, needle: string, offset = 1) => referenceAt(text, text.indexOf(needle) + offset);

test('references: templates, header sets, shared blocks, flows, profiles and files', () => {
  const checkout = shopFiles['flows/checkout.yaml'];
  assert.deepEqual(refAt(checkout, 'useHeaders: [api, json]', 'useHeaders: [api, '.length + 1), {kind: 'headerSet', name: 'json', from: checkout.indexOf('useHeaders: [api, json]') + 18, to: checkout.indexOf('useHeaders: [api, json]') + 22});
  assert.equal(refAt(checkout, '${orderId}', 3)?.name, 'orderId');
  assert.equal(refAt(checkout, 'call: home', 7)?.kind, 'sharedBlock');
  assert.deepEqual(refAt(checkout, 'data/customers.csv', 2), {kind: 'file', name: 'data/customers.csv', from: checkout.indexOf('data/customers.csv'), to: checkout.indexOf('data/customers.csv') + 18});
  const manifest = shopFiles[''];
  assert.equal(refAt(manifest, 'flow: checkout', 7)?.kind, 'flow');
  assert.equal(refAt(manifest, 'profile: acceptance', 10)?.name, 'acceptance');
  assert.equal(refAt('tests:\n  t:\n    setup: [login]\n', 'login')?.kind, 'flow');
  assert.equal(refAt('steps:\n  - request: {path: /a}\n', 'path')?.kind, undefined); // a key is not a reference
  // Innermost template, function calls, expressions and $$ escapes.
  const line = 'x: "${upper(${name})} $${literal} ${= 1 + 2}"';
  assert.equal(templateAt(line, line.indexOf('name') + 1)?.name, 'name');
  assert.equal(templateAt(line, line.indexOf('upper') + 1)?.kind, 'function');
  assert.equal(templateAt(line, line.indexOf('literal'))?.kind, undefined);
  assert.equal(templateAt(line, line.indexOf('= 1') + 1)?.kind, 'expression');
});

test('resolver finds definitions in the current and the upcoming locations', () => {
  const current = buildIndex({'': 'headerProfiles:\n  api: {Accept: application/json}\nfragments:\n  login: {steps: []}\n'});
  const upcoming = buildIndex({'': 'shared:\n  headers:\n    api:\n      Accept: application/json\n  transactions:\n    login: {steps: []}\n'});
  for (const index of [current, upcoming]) {
    const [set] = definitionsOf(index, {kind: 'headerSet', name: 'api', from: 0, to: 0});
    assert.deepEqual(set.headers, [['Accept', 'application/json']]);
    assert.equal(definitionsOf(index, {kind: 'sharedBlock', name: 'login', from: 0, to: 0}).length, 1);
  }
  assert.equal(definitionsOf(upcoming, {kind: 'headerSet', name: 'api', from: 0, to: 0})[0].line, 3);
});

test('project index: variables from profiles, extractors, CSV headers, scripts and files', async () => {
  const opened: string[] = [];
  const index = await loadIndex(project('flows/checkout.yaml', opened), shopFiles['flows/checkout.yaml']);
  assert.ok(opened.includes('data/customers.csv') && opened.includes('scripts/iban.js') && opened.includes(''));
  const find = (name: string) => definitionsOf(index, {kind: 'variable', name, from: 0, to: 0}, 'flows/checkout.yaml');
  assert.deepEqual(find('baseUrl').map((d) => [d.source, d.profile, d.value]), [['profile', 'local', 'http://localhost'], ['profile', 'acceptance', 'https://shop.acceptance.example']]);
  assert.deepEqual(find('orderId').map((d) => [d.source, d.file, d.detail, d.value]), [['extract', 'flows/checkout.yaml', 'jsonpath: $.id', 'Pay']]);
  assert.deepEqual(find('categorySlug').map((d) => [d.source, d.file]), [['extract', 'shared/home.yaml']]);
  const email = find('email')[0];
  assert.deepEqual([email.source, email.detail, email.file, email.line], ['csv', 'data/customers.csv', 'flows/checkout.yaml', 5]);
  assert.equal(find('iban')[0]?.source, 'script');
  assert.equal(definitionsOf(index, {kind: 'sharedBlock', name: 'home', from: 0, to: 0})[0].file, 'shared/home.yaml');
  assert.equal(definitionsOf(index, {kind: 'flow', name: 'browse', from: 0, to: 0})[0].file, 'flows/browse.yaml');
  const api = definitionsOf(index, {kind: 'headerSet', name: 'api', from: 0, to: 0})[0];
  assert.deepEqual([api.file, api.line], ['', 21]);
  // A `match: all` extractor provides name_count and name_N.
  const all = buildIndex({'': 'steps:\n  - request: {path: /, extract: {ids: {jsonpath: $.*, which: all}}}\n'});
  assert.equal(definitionsOf(all, {kind: 'variable', name: 'ids_count', from: 0, to: 0})[0].name, 'ids');
});

test('profile value files: YAML/JSON/XML values and CSV columns', () => {
  const plan = 'profiles:\n  acc:\n    variables: {baseUrl: x}\n    files:\n      - env/acc.yaml\n      - env/acc.xml\n      - data/users.csv\n      - {file: data/orders.txt, delimiter: ";"}\n';
  const index = buildIndex({'': plan}, {
    'env/acc.yaml': 'host: h\ndb:\n  port: 5432\n',
    'env/acc.xml': '<?xml version="1.0"?><env><db><user>u</user></db><empty/></env>',
    'data/users.csv': 'login,password\na,b\n',
    'data/orders.txt': 'order;amount\n',
  });
  const one = (name: string) => definitionsOf(index, {kind: 'variable', name, from: 0, to: 0})[0];
  assert.deepEqual([one('db.port').source, one('db.port').value, one('db.port').profile, one('db.port').detail], ['profileFile', '5432', 'acc', 'env/acc.yaml']);
  assert.equal(one('db.user').value, 'u');
  assert.equal(one('empty').value, '');
  assert.deepEqual([one('password').source, one('password').detail], ['csv', 'data/users.csv']);
  assert.equal(one('amount').detail, 'data/orders.txt');
  assert.deepEqual(valueFile('a.json', '{"a": {"b": true}}'), [['a.b', 'true']]);
  // Unread CSV files are mentioned when a variable is not found.
  const unread = buildIndex({'': plan});
  assert.match(hoverInfo({kind: 'variable', name: 'login', from: 0, to: 0}, unread).lines[0], /column of data\/users\.csv/);
});

test('hover shows header sets, static values and where other variables come from', async () => {
  const index = await loadIndex(project('flows/checkout.yaml'), shopFiles['flows/checkout.yaml']);
  const label = (f: string) => f || 'breaktest.yaml';
  const at = (kind: any, name: string) => hoverInfo({kind, name, from: 0, to: 0}, index, 'flows/checkout.yaml', label);
  assert.deepEqual(at('headerSet', 'json'), {title: 'Header set json', lines: ['Defined in breaktest.yaml:23'], code: 'Content-Type: application/json'});
  assert.deepEqual(at('variable', 'baseUrl'), {title: '${baseUrl}', lines: ['Profile variable (breaktest.yaml)'], code: 'local: http://localhost\nacceptance: https://shop.acceptance.example'});
  assert.deepEqual(at('variable', 'orderId').lines, ['Extracted by request "Pay" with jsonpath: $.id at flows/checkout.yaml:23']);
  assert.deepEqual(at('variable', 'firstName').lines, ['Column of data/customers.csv, read at flows/checkout.yaml:5']);
  assert.deepEqual(at('variable', 'iban').lines, ['Set by script scripts/iban.js at flows/checkout.yaml:16']);
  assert.match(at('variable', 'nope').lines[0], /Not defined/);
  assert.equal(at('function', 'uuid').title, 'uuid()');
  const set = buildIndex({'': 'steps:\n  - set: {token: abc, next: "${token}x"}\n'});
  assert.deepEqual(hoverInfo({kind: 'variable', name: 'token', from: 0, to: 0}, set).lines, ['Set to `abc` at this file:2']);
  assert.match(hoverInfo({kind: 'variable', name: 'next', from: 0, to: 0}, set).lines[0], /computed when it runs/);
  const key = keyInfo('steps:\n  - request:\n      useHeaders: [a]\n', 28, schemas.flow)!;
  assert.equal(key.title, 'useHeaders — list');
  assert.match(key.lines[0], /Header profiles/);
  assert.match(keyInfo('steps:\n  - request: {}\n', 12, schemas.flow)!.lines[0], /Send an HTTP request/);
});

test('completion: step kinds and list items with descriptions and skeletons', () => {
  const at = (text: string, file?: string) => yamlSuggestions(text, text.length, {file})!;
  const steps = at('flows:\n  f:\n    steps: ');
  const request = steps.options.find((o) => o.label === 'request') as PlanCompletion;
  assert.equal(request.description, 'Send an HTTP request.');
  assert.equal(plainOf(request.template!), '\n  - request:\n      name: \n      method: GET\n      path: /');
  assert.equal(steps.from, 'flows:\n  f:\n    steps:'.length); // the space after the colon is replaced
  const assertion = at('steps:\n  - request:\n      path: /\n      assert: ', 'flows/a.yaml');
  const status = assertion.options.find((o) => o.label === 'status') as PlanCompletion;
  assert.equal(plainOf(status.template!), '\n  - status: 200');
  assert.ok(assertion.options.some((o) => o.label === 'jsonpath' && (o as PlanCompletion).description));
  // Typing filters the list items.
  assert.deepEqual(at('steps:\n  - request:\n      assert: max', 'flows/a.yaml').options.map((o) => o.label), ['maxDuration', 'maxSize']);
  // A new list item offers step kinds first; a nested key gets its block indented under it.
  const item = at('steps:\n  - ', 'flows/a.yaml');
  assert.equal(item.options[0].label, 'request');
  const transaction = item.options.find((o) => o.label === 'transaction') as PlanCompletion;
  assert.equal(plainOf(transaction.template!), 'transaction:\n    name: \n    steps:\n      - ');
  // The snippet's fields are CodeMirror fields; a literal `{` is escaped.
  assert.match(transaction.template!, /name: \$\{\}/);
  // Keys of a mapping, enums and references still work.
  assert.ok(at('steps:\n  - request:\n      ', 'flows/a.yaml').options.some((o) => o.label === 'useHeaders'));
  assert.ok(at('steps:\n  - request:\n      report: ', 'flows/a.yaml').options.some((o) => o.label === 'onError'));
  const names = yamlSuggestions('steps:\n  - call: ', 17, {file: 'flows/a.yaml', names: (kind) => kind === 'sharedBlock' ? ['home'] : []})!;
  assert.deepEqual(names.options.map((o) => o.label), ['home']);
  assert.ok(yamlSuggestions('a: ${ema', 8, {variables: () => ['email']})!.options.some((o) => o.label === 'email'));
  assert.equal(yamlSuggestions('steps:\n  - ', 11, {file: 'scripts/x.js'}), null);
});

test('schema per file: modeline, then folder', () => {
  assert.equal(fileKind('flows/a.yaml'), 'flow');
  assert.equal(fileKind('shared/b.yml'), 'fragment');
  assert.equal(fileKind(''), 'plan');
  assert.equal(fileKind('x.yaml', '# yaml-language-server: $schema=../schemas/flow.schema.json\n'), 'flow');
});

test('indent: width from the file, Tab and Shift-Tab by that width with spaces', () => {
  assert.equal(indentWidth('a:\n  b:\n    c: 1\n'), 2);
  assert.equal(indentWidth('a:\n    b: 1\n'), 4);
  assert.equal(indentWidth('a: 1\n'), 2);
  const text = 'a:\n  b: 1\n  c: 2\n';
  assert.deepEqual(shiftLines(text, [{from: 5, to: 5}], 2, 1), [{from: 3, to: 3, insert: '  '}]);
  // A selection ending at the start of a line leaves that line alone.
  assert.deepEqual(shiftLines(text, [{from: 3, to: 10}], 2, 1).map((c) => c.from), [3]);
  assert.deepEqual(shiftLines(text, [{from: 0, to: text.length}], 2, -1), [{from: 3, to: 5, insert: ''}, {from: 10, to: 12, insert: ''}]);
  // Outdent snaps to the previous multiple of the width.
  assert.deepEqual(shiftLines('   x', [{from: 4, to: 4}], 2, -1), [{from: 0, to: 1, insert: ''}]);
  const run = (doc: string, anchor: number, head: number, command: typeof indentLines) => {
    let state = EditorState.create({doc, selection: EditorSelection.single(anchor, head)});
    command({state, dispatch: (spec: any) => { state = state.update(spec).state; }} as any);
    return state;
  };
  const indented = run('a:\n    b: 1\n', 5, 5, indentLines);
  assert.equal(indented.doc.toString(), 'a:\n        b: 1\n');
  assert.ok(!indented.doc.toString().includes('\t'));
  assert.equal(indented.selection.main.head, 9);
  assert.equal(run('a:\n  b:\n    c: 1\n', 3, 16, outdentLines).doc.toString(), 'a:\nb:\n  c: 1\n');
});
