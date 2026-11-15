import test from 'node:test';
import assert from 'node:assert/strict';
import { parse } from 'yaml';
import { insertNode, insertFileOf, planLevel, removeNode, canRemove, setDefaultProfile, duplicateProfile, newItemFile, toggleEnabled, canDisable } from '../src/lib/plan-edit.ts';
import { fileNodes, nodeKey } from '../src/lib/backend.ts';

const plan = `version: 3
name: Shop
tests:
  load:
    duration: 10m
    flows:
      - {flow: browse, stages: [{users: 1}]}
      - {flow: browse, stages: [{users: 2}]}
profiles:
  local:
    default: true # the laptop
    variables: {baseUrl: http://localhost}
  acceptance:
    variables: {baseUrl: https://acc}
flows:
  browse:
    steps:
      - request: {path: /a}
      # the second one
      - think: 1s
`;

test('a new test runs the first flow once, a new profile is default only when it is the first', () => {
  const added = insertNode(plan, null, 'test');
  assert.deepEqual(added.path, ['tests', 'test']);
  assert.deepEqual(parse(added.text).tests.test, { duration: '1m', flows: [{ flow: 'browse', loops: 1 }] });
  const fresh = insertNode('version: 3\nname: P\n', null, 'test', 'inside', 'checkout').text;
  assert.equal(parse(fresh).tests.test.flows[0].flow, 'checkout');
  assert.equal('enabled' in parse(fresh).tests.test, false);
  const profile = insertNode(plan, null, 'profile');
  assert.deepEqual(profile.path, ['profiles', 'profile']);
  assert.deepEqual(parse(profile.text).profiles.profile, {});
  assert.equal(parse(insertNode('version: 3\nname: P\n', null, 'profile').text).profiles.profile.default, true);
});

test('new collections are written in the order of a plan file', () => {
  const text = 'version: 3\nname: P\nflows:\n  main: {steps: []}\n';
  const keys = (t: string) => Object.keys(parse(t));
  const withTest = insertNode(text, null, 'test').text;
  assert.deepEqual(keys(withTest), ['version', 'name', 'tests', 'flows']);
  const withProfile = insertNode(withTest, null, 'profile').text;
  assert.deepEqual(keys(withProfile), ['version', 'name', 'tests', 'profiles', 'flows']);
  const withShared = insertNode(withProfile, null, 'headers').text;
  assert.deepEqual(keys(withShared), ['version', 'name', 'tests', 'profiles', 'shared', 'flows']);
});

test('shared transactions and header sets go under shared', () => {
  const transaction = insertNode(plan, null, 'fragment');
  assert.deepEqual(transaction.path, ['shared', 'transactions', 'transaction']);
  assert.deepEqual(parse(transaction.text).shared.transactions.transaction, { steps: [] });
  const headers = insertNode(transaction.text, null, 'headers');
  assert.deepEqual(headers.path, ['shared', 'headers', 'headers']);
  assert.deepEqual(parse(headers.text).shared.headers.headers, {});
  assert.equal('fragments' in parse(headers.text), false);
  // A step added to an empty `steps: []` makes it a block list.
  const step = insertNode(transaction.text, { kind: 'fragment', path: transaction.path }, 'think').text;
  assert.match(step, /transaction:\n {6}steps:\n {8}- think: 1s/);
  // Removing the last of each takes `shared` out with it.
  const one = removeNode(headers.text, { kind: 'headerProfile', path: headers.path });
  assert.deepEqual(Object.keys(parse(one).shared), ['transactions']);
  assert.equal('shared' in parse(removeNode(one, { kind: 'fragment', path: transaction.path })), false);
  assert.ok(canRemove({ kind: 'fragment', path: ['shared', 'transactions', 'home'] }));
  assert.equal(canRemove({ kind: 'fragment', path: ['shared', 'transactions'] }), false);
});

test('in a project a new item is a file in its folder', () => {
  assert.deepEqual(newItemFile('flow'), { folder: 'flows', stem: 'flow', body: 'name: New flow\nsteps: []\n' });
  assert.equal(newItemFile('fragment').folder, 'shared/transactions');
  assert.equal(newItemFile('headers').folder, 'shared/headers');
});

test('a profile is duplicated with all its settings, after the original and not default', () => {
  const copy = duplicateProfile(plan, 'local');
  assert.deepEqual(copy.path, ['profiles', 'local-copy']);
  const profiles = parse(copy.text).profiles;
  assert.deepEqual(Object.keys(profiles), ['local', 'local-copy', 'acceptance']);
  assert.deepEqual(profiles['local-copy'], { variables: { baseUrl: 'http://localhost' } });
  assert.equal(profiles.local.default, true);
  assert.deepEqual(duplicateProfile(copy.text, 'local').path, ['profiles', 'local-copy2']);
  assert.throws(() => duplicateProfile(plan, 'missing'), /not in this file/);
});

test('only steps are enabled and disabled; a test has no enabled flag', () => {
  assert.equal(canDisable({ kind: 'test', path: ['tests', 'load'] }), false);
  assert.throws(() => toggleEnabled(plan, { kind: 'test', path: ['tests', 'load'] }), /step/);
  assert.ok(canDisable({ kind: 'think', path: ['flows', 'browse', 'steps', '1', 'think'] }));
});

test('the default profile moves, leaving one default', () => {
  const next = parse(setDefaultProfile(plan, 'acceptance')).profiles;
  assert.equal(next.acceptance.default, true);
  assert.equal(Object.keys(next.acceptance)[0], 'default');
  assert.equal('default' in next.local, false);
  assert.throws(() => setDefaultProfile(plan, 'missing'), /not in this file/);
});

test('steps, workloads and named items are removed; an emptied collection goes too', () => {
  const step = { kind: 'think', path: ['flows', 'browse', 'steps', '1', 'think'] };
  assert.ok(canRemove(step));
  const withoutStep = removeNode(plan, step);
  assert.deepEqual(parse(withoutStep).flows.browse.steps, [{ request: { path: '/a' } }]);
  assert.ok(withoutStep.includes('# the laptop'));
  assert.deepEqual(parse(removeNode(plan, { kind: 'workload', path: ['tests', 'load', 'flows', '0'] })).tests.load.flows[0].stages, [{ users: 2 }]);
  assert.equal('tests' in parse(removeNode(plan, { kind: 'test', path: ['tests', 'load'] })), false);
  assert.deepEqual(Object.keys(parse(removeNode(plan, { kind: 'profile', path: ['profiles', 'local'] })).profiles), ['acceptance']);
  assert.equal(canRemove({ kind: 'flow', path: [] }), false);
  assert.throws(() => removeNode(plan, { kind: 'flow', path: ['flows', 'gone'] }), /outline changed/);
});

test('a file in the tree is not mistaken for the flow written in it', () => {
  const [folder] = fileNodes([{ name: 'flows', path: 'flows', dir: true, size: 0, children: [{ name: 'browse.yaml', path: 'flows/browse.yaml', dir: false, size: 12, children: [] }] }]);
  assert.equal(folder.kind, 'folder');
  assert.equal(folder.children[0].kind, 'file');
  assert.notEqual(nodeKey(folder.children[0]), nodeKey({ file: 'flows/browse.yaml', path: [] }));
});

test('a second profile starts with the default profile\'s base URL', () => {
  const text = 'version: 3\nname: P\nprofiles:\n  local:\n    default: true\n    http: {baseUrl: http://localhost:8080}\n  acc:\n    http: {baseUrl: https://acc}\n';
  const added = insertNode(text, null, 'profile');
  assert.deepEqual(parse(added.text).profiles.profile, { http: { baseUrl: 'http://localhost:8080' } });
  // The other profiles are written as they were.
  assert.ok(added.text.startsWith(text));
  // The only profile is the default one, marked or not.
  assert.deepEqual(parse(insertNode('profiles:\n  only:\n    http:\n      baseUrl: http://one\n', null, 'profile').text).profiles.profile, { http: { baseUrl: 'http://one' } });
  // No base URL to copy: an empty profile, as before.
  assert.deepEqual(parse(insertNode('profiles:\n  a: {}\n  b: {}\n', null, 'profile').text).profiles.profile, {});
});

test('tests and profiles added from a node in a flow file go to the plan file', () => {
  const inFlowFile = { file: 'flows/browse.yaml', kind: 'request', path: ['steps', '0', 'request'] };
  assert.equal(insertFileOf(inFlowFile, 'test'), '');
  assert.equal(insertFileOf(inFlowFile, 'profile'), '');
  assert.equal(insertFileOf(inFlowFile, 'flow'), '');
  // Steps go into the file of the node they are added to.
  assert.equal(insertFileOf(inFlowFile, 'request'), 'flows/browse.yaml');
  assert.equal(insertFileOf(null, 'think'), '');
  assert.equal(planLevel('test') && planLevel('profile') && planLevel('headers') && !planLevel('request') && !planLevel('toString'), true);
});
