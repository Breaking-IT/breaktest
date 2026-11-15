import test from 'node:test';
import assert from 'node:assert/strict';
import { parse } from 'yaml';
import { insertNode, removeNode, canRemove, setDefaultProfile } from '../src/lib/plan-edit.ts';
import { fileNodes, nodeKey } from '../src/lib/backend.ts';

const plan = `version: 2
name: Shop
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
tests:
  load:
    workloads:
      - {flow: browse, users: 1}
      - {flow: browse, users: 2}
`;

test('a new test starts with the first flow, a new profile is default only when it is the first', () => {
  const added = insertNode(plan, null, 'test');
  assert.deepEqual(added.path, ['tests', 'test']);
  assert.deepEqual(parse(added.text).tests.test, { workloads: [{ flow: 'browse', users: 1, iterations: 1 }] });
  assert.equal(parse(insertNode('version: 2\nname: P\n', null, 'test', 'inside', 'checkout').text).tests.test.workloads[0].flow, 'checkout');
  const profile = insertNode(plan, null, 'profile');
  assert.deepEqual(profile.path, ['profiles', 'profile']);
  assert.deepEqual(parse(profile.text).profiles.profile, { variables: {} });
  assert.equal(parse(insertNode('version: 2\nname: P\n', null, 'profile').text).profiles.profile.default, true);
});

test('the default profile moves, leaving one default', () => {
  const next = parse(setDefaultProfile(plan, 'acceptance')).profiles;
  assert.equal(next.acceptance.default, true);
  assert.equal('default' in next.local, false);
  assert.throws(() => setDefaultProfile(plan, 'missing'), /not in this file/);
});

test('steps, workloads and named items are removed; an emptied collection goes too', () => {
  const step = { kind: 'think', path: ['flows', 'browse', 'steps', '1', 'think'] };
  assert.ok(canRemove(step));
  const withoutStep = removeNode(plan, step);
  assert.deepEqual(parse(withoutStep).flows.browse.steps, [{ request: { path: '/a' } }]);
  assert.ok(withoutStep.includes('# the laptop'));
  assert.equal(parse(removeNode(plan, { kind: 'workload', path: ['tests', 'load', 'workloads', '0'] })).tests.load.workloads[0].users, 2);
  assert.equal('tests' in parse(removeNode(plan, { kind: 'test', path: ['tests', 'load'] })), false);
  assert.deepEqual(Object.keys(parse(removeNode(plan, { kind: 'profile', path: ['profiles', 'local'] })).profiles), ['acceptance']);
  assert.equal(canRemove({ kind: 'defaults', path: ['defaults'] }), false);
  assert.equal(canRemove({ kind: 'flow', path: [] }), false);
  assert.throws(() => removeNode(plan, { kind: 'flow', path: ['flows', 'gone'] }), /outline changed/);
});

test('a file in the tree is not mistaken for the flow written in it', () => {
  const [folder] = fileNodes([{ name: 'flows', path: 'flows', dir: true, size: 0, children: [{ name: 'browse.yaml', path: 'flows/browse.yaml', dir: false, size: 12, children: [] }] }]);
  assert.equal(folder.kind, 'folder');
  assert.equal(folder.children[0].kind, 'file');
  assert.notEqual(nodeKey(folder.children[0]), nodeKey({ file: 'flows/browse.yaml', path: [] }));
});
