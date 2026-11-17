import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {EditorState, EditorSelection} from '@codemirror/state';
import {requestName, buildIndex, definitionsOf, loadIndex, referenceAt, templateAt, valueFile, type EditorProject} from '../src/lib/yaml-refs.ts';
import {hoverInfo, keyInfo} from '../src/lib/yaml-hover.ts';
import {yamlSuggestions, type PlanCompletion} from '../src/lib/yaml-complete.ts';
import {fileKind, plainOf, schemas} from '../src/lib/yaml-schema.ts';
import {indentWidth, shiftLines, indentLines, outdentLines} from '../src/lib/yaml-indent.ts';

const shop = new URL('../../../examples/shop/', import.meta.url);
const shopFiles: Record<string, string> = {
  '': readFileSync(new URL('breaktest.yaml', shop), 'utf8'),
  'flows/browse.yaml': readFileSync(new URL('flows/browse.yaml', shop), 'utf8'),
  'flows/checkout.yaml': readFileSync(new URL('flows/checkout.yaml', shop), 'utf8'),
  'shared/headers/api.yaml': readFileSync(new URL('shared/headers/api.yaml', shop), 'utf8'),
  'shared/headers/json.yaml': readFileSync(new URL('shared/headers/json.yaml', shop), 'utf8'),
  'shared/transactions/home.yaml': readFileSync(new URL('shared/transactions/home.yaml', shop), 'utf8'),
  'data/customers.csv': readFileSync(new URL('data/customers.csv', shop), 'utf8'),
  'scripts/iban.js': readFileSync(new URL('scripts/iban.js', shop), 'utf8'),
};
const project = (file: string, opened: string[] = []): EditorProject => ({
  file, mainLabel: 'breaktest.yaml', files: Object.keys(shopFiles).filter(Boolean),
  read: async (f) => { opened.push(f); if (shopFiles[f] === undefined) throw new Error('missing'); return shopFiles[f]; },
  open: () => {},
});
const refAt = (text: string, needle: string, offset = 1) => referenceAt(text, text.indexOf(needle) + offset);

test('references: templates, header sets, shared transactions, flows, profiles and files', () => {
  const checkout = shopFiles['flows/checkout.yaml'];
  assert.deepEqual(refAt(checkout, 'useHeaders: [api, json]', 'useHeaders: [api, '.length + 1), {kind: 'headerSet', name: 'json', from: checkout.indexOf('useHeaders: [api, json]') + 18, to: checkout.indexOf('useHeaders: [api, json]') + 22});
  assert.equal(refAt(checkout, '${orderId}', 3)?.name, 'orderId');
  assert.equal(refAt(checkout, 'call: home', 7)?.kind, 'sharedBlock');
  assert.deepEqual(refAt(checkout, 'data/customers.csv', 2), {kind: 'file', name: 'data/customers.csv', from: checkout.indexOf('data/customers.csv'), to: checkout.indexOf('data/customers.csv') + 18});
  const manifest = shopFiles[''];
  assert.equal(refAt(manifest, 'flow: checkout', 7)?.kind, 'flow');
  assert.equal(refAt(manifest, 'profile: acceptance', 10)?.name, 'acceptance');
  assert.equal(refAt('tests:\n  t:\n    setup: [login]\n', 'login')?.kind, 'flow');
  assert.equal(refAt('flows:\n  f:\n    profile: local\n    steps: []\n', 'local')?.kind, 'profile');
  assert.equal(refAt(shopFiles['flows/browse.yaml'], 'useHeaders: [api]', 13)?.kind, 'headerSet');
  assert.deepEqual(refAt('profiles:\n  p:\n    files: [env/p.yaml]\n', 'env/p')?.name, 'env/p.yaml');
  // Free names (a header or variable called `flow`) are not references.
  assert.equal(refAt('profiles:\n  p:\n    headers: {flow: x}\n    variables: {profile: y}\n', ': x', 2), null);
  assert.equal(refAt('profiles:\n  p:\n    variables: {profile: y}\n', ': y', 2), null);
  assert.equal(refAt('steps:\n  - request: {path: /a}\n', 'path')?.kind, undefined); // a key is not a reference
  // Innermost template, function calls, expressions and $$ escapes.
  const line = 'x: "${upper(${name})} $${literal} ${= 1 + 2}"';
  assert.equal(templateAt(line, line.indexOf('name') + 1)?.name, 'name');
  assert.equal(templateAt(line, line.indexOf('upper') + 1)?.kind, 'function');
  assert.equal(templateAt(line, line.indexOf('literal'))?.kind, undefined);
  assert.equal(templateAt(line, line.indexOf('= 1') + 1)?.kind, 'expression');
});

test('resolver finds v3 definitions in the plan and in project folders', () => {
  const inPlan = buildIndex({'': 'shared:\n  headers:\n    api:\n      Accept: application/json\n  transactions:\n    login: {steps: []}\n'});
  const inFiles = buildIndex({
    '': 'version: 3\nname: x\n',
    'shared/headers/api.yaml': '# a set\nAccept: application/json\n',
    'shared/transactions/login.yaml': 'steps: []\n',
  });
  for (const index of [inPlan, inFiles]) {
    const [set] = definitionsOf(index, {kind: 'headerSet', name: 'api', from: 0, to: 0});
    assert.deepEqual(set.headers, [['Accept', 'application/json']]);
    assert.equal(definitionsOf(index, {kind: 'sharedBlock', name: 'login', from: 0, to: 0}).length, 1);
  }
  assert.equal(definitionsOf(inPlan, {kind: 'headerSet', name: 'api', from: 0, to: 0})[0].line, 3);
  assert.deepEqual(definitionsOf(inFiles, {kind: 'headerSet', name: 'api', from: 0, to: 0}).map((d) => [d.file, d.line]), [['shared/headers/api.yaml', 2]]);
  // The v2 spellings are gone.
  const old = buildIndex({'': 'headerProfiles:\n  api: {Accept: a}\nfragments:\n  login: {steps: []}\n', 'shared/login.yaml': 'steps: []\n'});
  assert.equal(definitionsOf(old, {kind: 'headerSet', name: 'api', from: 0, to: 0}).length, 0);
  assert.equal(definitionsOf(old, {kind: 'sharedBlock', name: 'login', from: 0, to: 0}).length, 0);
});

test('flow overrides: variables are known values, in the plan and in a flow file', () => {
  const plan = 'profiles:\n  local:\n    variables: {basket: small}\nflows:\n  checkout:\n    profile: local\n    overrides:\n      headers: {X-Channel: web}\n      variables: {basket: large}\n    steps: []\n';
  const index = buildIndex({'': plan, 'flows/browse.yaml': 'overrides:\n  variables:\n    basket: medium\nsteps: []\n'});
  const defs = definitionsOf(index, {kind: 'variable', name: 'basket', from: 0, to: 0});
  assert.deepEqual(defs.map((d) => [d.source, d.profile ?? d.flow, d.value, d.file, d.line]), [
    ['profile', 'local', 'small', '', 3], ['override', 'checkout', 'large', '', 9], ['override', 'browse', 'medium', 'flows/browse.yaml', 3]]);
  const info = hoverInfo({kind: 'variable', name: 'basket', from: 0, to: 0}, index);
  assert.equal(info.code, 'local: small\nflow checkout: large\nflow browse: medium');
  assert.deepEqual(info.lines, ['Profile variable (this file)', 'Set by the overrides of flow checkout at this file:9', 'Set by the overrides of flow browse at flows/browse.yaml:3']);
  // Override headers are not variables.
  assert.equal(definitionsOf(index, {kind: 'variable', name: 'X-Channel', from: 0, to: 0}).length, 0);
  // Completion of `${` knows them too.
  assert.ok(yamlSuggestions(plan + 'x: ${bas', plan.length + 8)!.options.some((o) => o.label === 'basket'));
  const flowFile = 'overrides:\n  variables: {coupon: X1}\nsteps:\n  - request: {path: "/${co';
  assert.ok(yamlSuggestions(flowFile, flowFile.length, {file: 'flows/a.yaml'})!.options.some((o) => o.label === 'coupon'));
});

test('go to definition: every reference kind in examples/shop resolves', async () => {
  const at = async (file: string, needle: string, offset: number) => {
    const text = shopFiles[file], ref = referenceAt(text, text.indexOf(needle) + offset)!;
    assert.ok(ref, needle);
    const [d] = definitionsOf(await loadIndex(project(file), text), ref, file);
    return [ref.kind, d?.file, d?.line];
  };
  assert.deepEqual(await at('flows/checkout.yaml', 'useHeaders: [api, json]', 14), ['headerSet', 'shared/headers/api.yaml', 4]);
  assert.deepEqual(await at('flows/checkout.yaml', 'useHeaders: [api, json]', 19), ['headerSet', 'shared/headers/json.yaml', 2]);
  assert.deepEqual(await at('shared/transactions/home.yaml', 'useHeaders: [api]', 13), ['headerSet', 'shared/headers/api.yaml', 4]);
  assert.deepEqual(await at('flows/browse.yaml', 'call: home', 7), ['sharedBlock', 'shared/transactions/home.yaml', 4]);
  assert.deepEqual(await at('', 'flow: checkout', 7), ['flow', 'flows/checkout.yaml', 2]);
  assert.deepEqual(await at('', '{flow: browse', 8), ['flow', 'flows/browse.yaml', 4]);
  assert.deepEqual(await at('', 'profile: acceptance', 10), ['profile', '', 52]);
  assert.deepEqual(await at('flows/checkout.yaml', 'data/customers.csv', 2), ['file', 'data/customers.csv', 1]);
  assert.deepEqual(await at('flows/checkout.yaml', 'scripts/iban.js', 2), ['file', 'scripts/iban.js', 1]);
  assert.deepEqual(await at('flows/checkout.yaml', '${orderId}', 3), ['variable', 'flows/checkout.yaml', 24]);
  assert.deepEqual(await at('flows/browse.yaml', '${categorySlug}', 3), ['variable', 'shared/transactions/home.yaml', 19]);
});

test('project index: variables from profiles, extractors, CSV headers, scripts and files', async () => {
  const opened: string[] = [];
  const index = await loadIndex(project('flows/checkout.yaml', opened), shopFiles['flows/checkout.yaml']);
  assert.ok(opened.includes('data/customers.csv') && opened.includes('scripts/iban.js') && opened.includes(''));
  const find = (name: string) => definitionsOf(index, {kind: 'variable', name, from: 0, to: 0}, 'flows/checkout.yaml');
  // A profile's base URL is a setting, not a variable.
  assert.equal(find('baseUrl').length, 0);
  assert.deepEqual(find('orderId').map((d) => [d.source, d.file, d.detail, d.value]), [['extract', 'flows/checkout.yaml', 'jsonpath: $.id', 'Pay']]);
  assert.deepEqual(find('categorySlug').map((d) => [d.source, d.file, d.value]), [['extract', 'shared/transactions/home.yaml', '/api/categories']]);
  const email = find('email')[0];
  assert.deepEqual([email.source, email.detail, email.file, email.line], ['csv', 'data/customers.csv', 'flows/checkout.yaml', 6]);
  assert.equal(find('iban')[0]?.source, 'script');
  assert.equal(definitionsOf(index, {kind: 'sharedBlock', name: 'home', from: 0, to: 0})[0].file, 'shared/transactions/home.yaml');
  assert.equal(definitionsOf(index, {kind: 'flow', name: 'browse', from: 0, to: 0})[0].file, 'flows/browse.yaml');
  const api = definitionsOf(index, {kind: 'headerSet', name: 'api', from: 0, to: 0})[0];
  assert.deepEqual([api.file, api.line, api.headers], ['shared/headers/api.yaml', 4, [['Accept', 'application/json']]]);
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
  assert.deepEqual(at('headerSet', 'json'), {title: 'Header set json', lines: ['Defined in shared/headers/json.yaml:2'], code: 'Content-Type: application/json'});
  assert.deepEqual(at('headerSet', 'api'), {title: 'Header set api', lines: ['Defined in shared/headers/api.yaml:4'], code: 'Accept: application/json'});
  assert.deepEqual(at('profile', 'acceptance'), {title: 'Profile acceptance', lines: ['Defined in breaktest.yaml:52'], code: 'baseUrl: https://shop.acceptance.example'});
  assert.deepEqual(at('flow', 'checkout'), {title: 'Flow checkout', lines: ['Defined in flows/checkout.yaml:2', 'Name: Purchase']});
  assert.deepEqual(at('sharedBlock', 'home').title, 'Shared transaction home');
  // Hover on a `useHeaders` item in the open file shows the set's headers.
  const checkout = shopFiles['flows/checkout.yaml'];
  const json = referenceAt(checkout, checkout.indexOf('api, json]') + 6)!;
  assert.equal(hoverInfo(json, index, 'flows/checkout.yaml', label).code, 'Content-Type: application/json');
  assert.deepEqual(at('variable', 'orderId').lines, ['Extracted by request "Pay" with jsonpath: $.id at flows/checkout.yaml:24']);
  assert.deepEqual(at('variable', 'firstName').lines, ['Column of data/customers.csv, read at flows/checkout.yaml:6']);
  assert.deepEqual(at('variable', 'iban').lines, ['Set by script scripts/iban.js at flows/checkout.yaml:17']);
  // A request without a name is named by its path, without the query string.
  const unnamed = buildIndex({'': 'steps:\n  - request: {path: "/api/o/${id}?x=1", extract: {a: {jsonpath: $.a}}}\n  - request: {url: "https://h.example/p?q", extract: {b: {jsonpath: $.b}}}\n'});
  assert.match(hoverInfo({kind: 'variable', name: 'a', from: 0, to: 0}, unnamed).lines[0], /request "\/api\/o\/\$\{id\}" /);
  assert.match(hoverInfo({kind: 'variable', name: 'b', from: 0, to: 0}, unnamed).lines[0], /request "\/p" /);
  assert.match(at('variable', 'nope').lines[0], /Not defined/);
  assert.equal(at('function', 'uuid').title, 'uuid()');
  const set = buildIndex({'': 'steps:\n  - set: {token: abc, next: "${token}x"}\n'});
  assert.deepEqual(hoverInfo({kind: 'variable', name: 'token', from: 0, to: 0}, set).lines, ['Set to `abc` at this file:2']);
  assert.match(hoverInfo({kind: 'variable', name: 'next', from: 0, to: 0}, set).lines[0], /computed when it runs/);
  const key = keyInfo('steps:\n  - request:\n      useHeaders: [a]\n', 28, schemas.flow)!;
  assert.equal(key.title, 'useHeaders — list');
  assert.match(key.lines[0], /shared\.headers/);
  assert.match(keyInfo('steps:\n  - request:\n      id: a1f3\n', 27, schemas.flow)!.lines[0], /Stable identity of this request/);
  assert.match(keyInfo('steps:\n  - request:\n      rec: a1f3\n', 27, schemas.flow)!.lines[0], /Deprecated spelling of `id`/);
  assert.match(keyInfo('tests:\n  t:\n    duration: 1m\n', 18, schemas.plan)!.lines[0], /hard stop/);
  assert.match(keyInfo('profile: x\nsteps: []\n', 2, schemas.flow)!.lines[0], /validation runs/);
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

test('completion: v3 tests, stages, profiles and names', () => {
  const at = (text: string, file?: string, names?: (kind: any) => string[]) => yamlSuggestions(text, text.length, {file, names})!;
  const tmpl = (r: ReturnType<typeof at>, label: string) => plainOf((r.options.find((o) => o.label === label) as PlanCompletion).template!);
  // `tests: ` offers a whole test first: duration and a flow entry with a stage.
  const tests = at('version: 3\ntests: ');
  assert.equal(tests.options[0].label, 'test');
  assert.equal(tmpl(tests, 'test'), '\n  name:\n    duration: 10m\n    flows:\n      - flow: \n        stages:\n          - users: 1\n            ramp: 1m');
  // Keys of a test, of a test's flow entry, and of a flow.
  const testKeys = at('tests:\n  t:\n    ').options.map((o) => o.label);
  for (const key of ['duration', 'profile', 'flows', 'setup', 'teardown', 'order']) assert.ok(testKeys.includes(key), key);
  assert.ok(!testKeys.includes('workloads') && !testKeys.includes('enabled'));
  const entryKeys = at('tests:\n  t:\n    flows:\n      - flow: a\n        ').options.map((o) => o.label);
  for (const key of ['stages', 'loops', 'pacing', 'model', 'duration', 'arrivals', 'maxUsers']) assert.ok(entryKeys.includes(key), key);
  assert.ok(!entryKeys.includes('users') && !entryKeys.includes('rampUp') && !entryKeys.includes('onError'));
  const flowKeys = at('', 'flows/a.yaml').options.map((o) => o.label);
  for (const key of ['profile', 'onError', 'overrides', 'steps']) assert.ok(flowKeys.includes(key), key);
  assert.deepEqual(at('overrides:\n  ', 'flows/a.yaml').options.map((o) => o.label).sort(), ['headers', 'http', 'variables']);
  const top = at('').options.map((o) => o.label);
  assert.ok(top.includes('shared') && !top.includes('defaults') && !top.includes('headerProfiles') && !top.includes('fragments'));
  const profileKeys = at('profiles:\n  p:\n    ').options.map((o) => o.label);
  for (const key of ['http', 'headers', 'variables', 'files', 'default']) assert.ok(profileKeys.includes(key), key);
  // A flow entry and a stage in a list come as a whole.
  assert.equal(tmpl(at('tests:\n  t:\n    flows: '), 'flow'), '\n  - flow: \n    stages:\n      - users: 1\n        ramp: 1m');
  const stages = at('tests:\n  t:\n    flows:\n      - flow: a\n        stages: ');
  assert.equal(tmpl(stages, 'users'), '\n  - users: 10\n    ramp: 1m');
  assert.equal(tmpl(stages, 'rate'), '\n  - rate: 1\n    rampTo: 5\n    ramp: 1m');
  assert.equal(tmpl(at('tests:\n  t:\n    flows:\n      - flow: a\n        stages:\n          - '), 'users'), 'users: 10\n  ramp: 1m');
  // Names: profiles for tests and flows, flows for entries, header sets and transactions.
  const plan = 'profiles:\n  local: {}\n  acc: {}\nflows:\n  f:\n    steps: []\ntests:\n  t:\n    profile: ';
  assert.deepEqual(at(plan).options.map((o) => o.label).sort(), ['acc', 'local']);
  assert.deepEqual(at('profile: ', 'flows/a.yaml', (k) => k === 'profile' ? ['local', 'acc'] : []).options.map((o) => o.label), ['local', 'acc']);
  assert.deepEqual(at('flows:\n  f:\n    steps: []\ntests:\n  t:\n    flows:\n      - flow: ').options.map((o) => o.label), ['f']);
  assert.deepEqual(at('steps:\n  - request:\n      useHeaders: [', 'flows/a.yaml', (k) => k === 'headerSet' ? ['api', 'json'] : []).options.map((o) => o.label), ['api', 'json']);
  assert.deepEqual(at('shared:\n  headers:\n    api: {}\nflows:\n  f:\n    steps:\n      - request: {useHeaders: [').options.map((o) => o.label), ['api']);
  assert.deepEqual(at('shared:\n  transactions:\n    home: {steps: []}\nflows:\n  f:\n    steps:\n      - call: ').options.map((o) => o.label), ['home']);
  // `rec` is a request key.
  assert.ok(at('steps:\n  - request:\n      ', 'flows/a.yaml').options.some((o) => o.label === 'rec'));
  // A header set file is a plain mapping: no plan keys offered.
  assert.equal(at('', 'shared/headers/api.yaml').options.length, 0);
});

test('schema per file: modeline, then folder', () => {
  assert.equal(fileKind('flows/a.yaml'), 'flow');
  assert.equal(fileKind('shared/transactions/b.yml'), 'fragment');
  assert.equal(fileKind('shared/headers/api.yaml'), 'headers');
  assert.equal(fileKind('x.yaml', '# yaml-language-server: $schema=../../schemas/headers.schema.json\n'), 'headers');
  for (const [file, kind] of [['', 'plan'], ['flows/browse.yaml', 'flow'], ['shared/headers/api.yaml', 'headers'], ['shared/transactions/home.yaml', 'fragment']] as const)
    assert.equal(fileKind(file, shopFiles[file]), kind, file);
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

test('a request default name cuts at the query start outside ${...}', () => {
  assert.equal(requestName(undefined, '/a?x=1'), '/a');
  assert.equal(requestName(undefined, '/a/${= n > 1 ? "b" : "c"}?x=1'), '/a/${= n > 1 ? "b" : "c"}');
  assert.equal(requestName(undefined, undefined, 'https://h.example/p/${= a ? b : c}?q=1'), '/p/${= a ? b : c}');
  assert.equal(requestName(undefined, undefined, 'https://${host}/p?q=1'), '/p');
  assert.equal(requestName(undefined, undefined, 'https://h.example'), '/');
  assert.equal(requestName('named', '/a'), 'named');
});
