import test from 'node:test';
import assert from 'node:assert/strict';
import { reconcile, outlineMemory, uidsOf } from '../src/lib/outline-edit.ts';
import { typescriptOutline } from '../src/lib/typescript-plan.ts';
import { nodeKey, type OutlineNode } from '../src/lib/backend.ts';

// A project of two files: the config with a test and profiles, and a flow file.
const config = `import { defineProject } from "breaktest";
import { browse } from "./flows/browse";

export default defineProject({
    name: "Shop",
    profiles: { one: { default: true, http: { baseUrl: "http://localhost" } }, two: {} },
    tests: { load: { duration: "1m", flows: [{ flow: browse, loops: 1 }] } },
});
`;
const flow = `import { flow } from "breaktest";

export const browse = flow({ name: "Browse" }, async (vu) => {
    await vu.get("/a", { name: "A" });
    await vu.transaction("Group", async () => {
        await vu.get("/b", { name: "B" });
    });
    await vu.get("/c", { name: "C" });
});
`;
/** The outline of a file as a check stamps it: every node with its file ('' for the config). */
const outlineOf = (text: string, file: string): OutlineNode[] => {
  const stamp = (nodes: OutlineNode[]): OutlineNode[] => nodes.map((n) => ({ ...n, file, children: stamp(n.children) }));
  return stamp(typescriptOutline(text, file || 'breaktest.config.ts').outline);
};
const project = (flowText = flow) => [...outlineOf(config, ''), ...outlineOf(flowText, 'flows/browse.ts')];
const flat = (nodes: OutlineNode[]): OutlineNode[] => nodes.flatMap((n) => [n, ...flat(n.children)]);
const find = (nodes: OutlineNode[], label: string) => flat(nodes).find((n) => n.label === label)!;

test('reconcile keeps the nodes that did not change, and row identities across checks', () => {
  const first = reconcile([], project());
  assert.equal(reconcile(first, project()), first, 'an unchanged check changes nothing');
  // An edit of the flow file: its items are read again, the config's stay the same objects.
  const edited = flow.replace('{ name: "C" }', '{ name: "C2" }');
  const checked = reconcile(first, project(edited));
  for (const label of ['load', 'one', 'two']) assert.equal(find(checked, label), find(first, label), label);
  assert.notEqual(find(checked, 'A'), find(first, 'A'), 'an item of an older text is never kept');
  assert.equal(find(checked, 'A').uid, find(first, 'A').uid, 'but it keeps its row');
  assert.equal(find(checked, 'C2').uid, find(first, 'C').uid, 'a renamed request keeps its row');
  const uids = flat(checked).map((n) => n.uid);
  assert.equal(new Set(uids).size, uids.length, 'row identities are unique');
});

test('a check that cannot read a file does not cost its rows their identities', () => {
  const first = reconcile([], project());
  let memory = outlineMemory([], first);
  const broken = reconcile(first, [], memory);
  assert.deepEqual(broken, []);
  memory = outlineMemory(memory, broken);
  const recovered = reconcile(broken, project(), memory);
  assert.deepEqual(flat(recovered).map((n) => n.uid), flat(first).map((n) => n.uid), 'the rows of before the error');
  // Only the file that cannot be read loses its items; the others stay.
  memory = outlineMemory([], first);
  const partial = reconcile(first, outlineOf(config, ''), memory);
  assert.equal(partial[0], first[0], 'the readable file keeps its nodes');
  memory = outlineMemory(memory, partial);
  assert.deepEqual([...uidsOf(memory)].sort(), [...uidsOf(first)].sort(), 'the unreadable file is remembered');
  const back = reconcile(partial, project(), memory);
  assert.deepEqual(flat(back).map((n) => n.uid), flat(first).map((n) => n.uid));
  assert.ok(flat(back).every((n) => nodeKey(n)), 'every row has a key');
});

test('reconcile never keeps a TypeScript item of an older text', async () => {
  const before = 'import { defineProject } from "breaktest";\nexport default defineProject({ profiles: { a: { http: { baseUrl: "https://a.example" } } } });\n';
  const after = before.replace('" }', '", maxConnectionsPerHost: 8 }');
  const first = reconcile([], typescriptOutline(before).outline), next = reconcile(first, typescriptOutline(after).outline);
  const profile = (nodes: typeof first) => nodes.find((n) => n.kind === 'profile') as (typeof first)[number] & { source: { revision: string } };
  assert.notEqual(profile(next), profile(first));
  assert.equal(profile(next).uid, profile(first).uid);
  assert.notEqual(profile(next).source.revision, profile(first).source.revision);
  assert.equal(reconcile(next, typescriptOutline(after).outline), next);
});
