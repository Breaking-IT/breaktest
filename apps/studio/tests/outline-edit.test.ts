import test from 'node:test';
import assert from 'node:assert/strict';
import { parseDocument } from 'yaml';
import { moveNode, accepts, removeNode, canRemove, duplicateNode, canDuplicate, toggleEnabled, canDisable, insertNode, canInsert, type Placement } from '../src/lib/plan-edit.ts';
import { moveInOutline, removeFromOutline, duplicateInOutline, toggleInOutline, insertInOutline, reconcile, sameShape, findInOutline, outlineMemory, uidsOf } from '../src/lib/outline-edit.ts';
import { clearParsed } from '../src/lib/yaml-cache.ts';
import type { OutlineNode } from '../src/lib/backend.ts';

const { previewOutline } = await import('../src/lib/backend.ts');

// Every kind of list the explorer shows: setup/steps/teardown, nested containers, if with
// then and else, once, choose options, workloads, and named items.
const plan = `version: 3
name: Shapes
tests:
  load:
    duration: 1m
    flows:
      - {flow: a, loops: 1}
      - {flow: b, loops: 2}
      - {flow: a, loops: 3}
  soak:
    duration: 5m
    flows:
      - {flow: b, loops: 1}
profiles:
  one: {default: true}
  two: {}
shared:
  transactions:
    login:
      steps:
        - request: {name: L1, path: /l1}
        - request: {name: L2, path: /l2}
flows:
  a:
    setup:
      - request: {name: S1, path: /s1}
    steps:
      - request: {name: A1, path: /a1}
      - transaction:
          name: T
          steps:
            - request: {name: T1, path: /t1}
            - think: 1s
            - request: {name: T3, path: /t3}
      - if:
          condition: "true"
          then:
            - request: {name: I1, path: /i1}
          else:
            - request: {name: E1, path: /e1}
      - once:
          - request: {name: O1, path: /o1}
      - choose:
          by: random
          options:
            - steps:
                - request: {name: C1, path: /c1}
            - steps:
                - request: {name: C2, path: /c2}
      - request: {name: A6, path: /a6}
      - parallel:
          steps: []
    teardown:
      - request: {name: D1, path: /d1}
  b:
    name: B
    steps:
      - request: {name: B1, path: /b1}
      - retry:
          times: 2
          steps:
            - request: {name: R1, path: /r1}
`;

const outline = (text: string): OutlineNode[] => previewOutline(parseDocument(text));
const flat = (nodes: OutlineNode[]): OutlineNode[] => nodes.flatMap((n) => [n, ...flat(n.children)]);
const show = (nodes: OutlineNode[], depth = 0): string => nodes.map((n) => `${'  '.repeat(depth)}${n.kind} ${n.path.join('/')}${n.disabled ? ' (off)' : ''}\n${show(n.children, depth + 1)}`).join('');

test('a move changes the tree as the check of the moved text shows it, for every move the explorer allows', () => {
  const before = outline(plan);
  const nodes = flat(before);
  let moves = 0;
  for (const source of nodes) for (const target of nodes) for (const placement of ['before', 'inside', 'after'] as Placement[]) {
    if (!accepts(source, target, placement)) continue;
    clearParsed();
    let result;
    try { result = moveNode(plan, source, target, placement); } catch { continue; }
    const expected = outline(result.text);
    const actual = moveInOutline(before, source, target, placement, result.path);
    assert.ok(sameShape(actual, expected), `${source.path.join('/')} ${placement} ${target.path.join('/')}\nexpected:\n${show(expected)}\nactual:\n${show(actual)}`);
    moves++;
  }
  assert.ok(moves > 200, `only ${moves} moves tried`);
});

test('remove, duplicate, toggle and insert change the tree as the check shows it', () => {
  const before = outline(plan);
  for (const node of flat(before)) {
    if (canRemove(node)) {
      const text = removeNode(plan, node);
      assert.ok(sameShape(removeFromOutline(before, node), outline(text)), `remove ${node.path.join('/')}`);
    }
    if (canDuplicate(node) && node.kind !== 'workload') {
      const result = duplicateNode(plan, node);
      assert.ok(sameShape(duplicateInOutline(before, node, result.path), outline(result.text)), `duplicate ${node.path.join('/')}`);
    }
    if (canDisable(node)) {
      const text = toggleEnabled(plan, node);
      assert.ok(sameShape(toggleInOutline(before, node), outline(text)), `toggle ${node.path.join('/')}`);
    }
    if (canInsert(node) && node.kind !== 'workload') for (const placement of ['before', 'inside', 'after'] as Placement[]) {
      if (placement !== 'inside' && ['flow', 'fragment'].includes(node.kind)) continue;
      let result;
      try { result = insertNode(plan, node, 'request', placement); } catch { continue; }
      const actual = insertInOutline(before, { kind: 'request', label: 'New request', detail: '' }, node, placement, result.path);
      assert.ok(sameShape(actual, outline(result.text)), `insert ${placement} ${node.path.join('/')}\nexpected:\n${show(outline(result.text))}\nactual:\n${show(actual)}`);
    }
  }
});

test('nodes of an included file are not renumbered by an edit of the plan file', () => {
  const included: OutlineNode = { kind: 'request', label: 'X', detail: '', path: ['steps', '0', 'request'], file: 'part.yaml', line: 1, children: [] };
  const flow: OutlineNode = { kind: 'flow', label: 'F', detail: 'f', path: ['flows', 'f'], line: 1, children: [
    { kind: 'request', label: 'A', detail: '', path: ['flows', 'f', 'steps', '0', 'request'], line: 2, children: [] },
    included,
    { kind: 'request', label: 'B', detail: '', path: ['flows', 'f', 'steps', '2', 'request'], line: 3, children: [] },
  ] };
  const after = removeFromOutline([flow], flow.children[0]);
  assert.equal(after[0].children[0], included);
  assert.deepEqual(after[0].children[1].path, ['flows', 'f', 'steps', '1', 'request']);
});

test('reconcile keeps the nodes that did not change, and row identities across checks', () => {
  const first = reconcile([], outline(plan));
  const again = reconcile(first, outline(plan));
  assert.equal(again, first, 'an unchanged check changes nothing');
  const source = findInOutline(first, 'flows/a/steps/0/request')!;
  const target = findInOutline(first, 'flows/a/steps/1/transaction')!;
  const moved = moveNode(plan, source, target, 'after');
  const optimistic = moveInOutline(first, source, target, 'after', moved.path);
  // The moved request keeps its row; the transaction (now first) keeps its own.
  assert.equal(findInOutline(optimistic, 'flows/a/steps/1/request')!.uid, source.uid);
  assert.equal(findInOutline(optimistic, 'flows/a/steps/0/transaction')!.uid, target.uid);
  const checked = reconcile(optimistic, outline(moved.text));
  // Other flows, tests and profiles are the same objects as before the move.
  for (const id of ['flows/b', 'tests/load', 'profiles/one', 'shared/transactions/login']) assert.equal(findInOutline(checked, id), findInOutline(first, id), id);
  assert.equal(findInOutline(checked, 'flows/a/steps/1/request')!.uid, source.uid);
  const uids = flat(checked).map((n) => n.uid);
  assert.equal(new Set(uids).size, uids.length, 'row identities are unique');
});

test('a check that cannot read the plan does not cost the rows their identities', () => {
  const first = reconcile([], outline(plan));
  let memory = outlineMemory([], first);
  const broken = reconcile(first, [], memory);
  assert.deepEqual(broken, []);
  memory = outlineMemory(memory, broken);
  const recovered = reconcile(broken, outline(plan), memory);
  assert.deepEqual(flat(recovered).map((n) => n.uid), flat(first).map((n) => n.uid), 'the rows of before the error');
  // In a project only the file that cannot be read loses its items; the others stay.
  const other = { kind: 'flow', label: 'B', detail: 'b', path: [], file: 'flows/b.yaml', line: 1, children: [{ kind: 'request', label: 'R', detail: '', path: ['steps', '0', 'request'], file: 'flows/b.yaml', line: 2, children: [] }] };
  const project = reconcile([], [...outline(plan), other]);
  memory = outlineMemory([], project);
  const partial = reconcile(project, [other], memory);
  assert.equal(partial[0], project.at(-1), 'the readable file keeps its nodes');
  memory = outlineMemory(memory, partial);
  assert.deepEqual([...uidsOf(memory)].sort(), [...uidsOf(project)].sort(), 'the unreadable file is remembered');
  const back = reconcile(partial, [...outline(plan), other], memory);
  assert.deepEqual(flat(back).map((n) => n.uid), flat(project).map((n) => n.uid));
  const uids = flat(back).map((n) => n.uid);
  assert.equal(new Set(uids).size, uids.length, 'row identities stay unique');
});

test('reconcile never keeps a TypeScript item of an older text', async () => {
  const { typescriptOutline } = await import('../src/lib/typescript-plan.ts');
  const before = 'import { defineProject } from "breaktest";\nexport default defineProject({ profiles: { a: { http: { baseUrl: "https://a.example" } } } });\n';
  const after = before.replace('" }', '", maxConnectionsPerHost: 8 }');
  const first = reconcile([], typescriptOutline(before).outline), next = reconcile(first, typescriptOutline(after).outline);
  const profile = (nodes: typeof first) => nodes.find((n) => n.kind === 'profile') as (typeof first)[number] & { source: { revision: string } };
  assert.notEqual(profile(next), profile(first));
  assert.equal(profile(next).uid, profile(first).uid);
  assert.notEqual(profile(next).source.revision, profile(first).source.revision);
  assert.equal(reconcile(next, typescriptOutline(after).outline), next);
});
