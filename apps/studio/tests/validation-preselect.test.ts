import test from 'node:test';
import assert from 'node:assert/strict';
import { flowAt, flowOfNode, preselect, sourceOffset } from '../src/lib/validation-preselect.ts';
import { typescriptOutline } from '../src/lib/typescript-plan.ts';
import type { OutlineNode } from '../src/lib/backend.ts';

const shop = `import { flow } from "breaktest";

export const browse = flow({ name: "Browse" }, async (vu) => {
  await vu.transaction("Home", async () => {
    await vu.get("/");
  });
});

export const checkout = flow({ name: "Checkout" }, async (vu) => {
  await vu.get("/cart");
});
`;
const config = `import { defineProject } from "breaktest";
import { browse } from "./flows/shop";
export default defineProject({ profiles: { local: { default: true } }, tests: { smoke: { duration: "1m", flows: [{ flow: browse, loops: 1 }] } } });
`;
/** The outline as the backend assembles it: every node with its file, flows by their id. */
function outline(): OutlineNode[] {
  const stamp = (file: string) => (n: OutlineNode): OutlineNode => ({ ...n, file, detail: n.kind === 'flow' ? `${file || 'breaktest.config.ts'}#${n.detail}` : n.detail, children: n.children.map(stamp(file)) });
  return [...typescriptOutline(config, 'breaktest.config.ts').outline.map(stamp('')), ...typescriptOutline(shop, 'flows/shop.ts').outline.map(stamp('flows/shop.ts'))];
}
const flows = ['flows/shop.ts#browse', 'flows/shop.ts#checkout'];

test('a selected flow, or a transaction or request inside one, is that flow; a test or profile is none', () => {
  const tree = outline();
  const browse = tree.find((n) => n.detail === 'flows/shop.ts#browse')!;
  const transaction = browse.children[0];
  const request = transaction.children[0];
  assert.equal(transaction.kind, 'transaction');
  assert.equal(request.kind, 'request');
  assert.equal(flowOfNode(tree, browse), 'flows/shop.ts#browse');
  assert.equal(flowOfNode(tree, transaction), 'flows/shop.ts#browse');
  // A copy of the node, as the selection holds it after a check: found by its key.
  assert.equal(flowOfNode(tree, { ...request }), 'flows/shop.ts#browse');
  assert.equal(flowOfNode(tree, tree.find((n) => n.kind === 'test')!), null);
  assert.equal(flowOfNode(tree, tree.find((n) => n.kind === 'profile')!), null);
  assert.equal(flowOfNode(tree, null), null);
});

test('in the code editor the flow is the one the cursor is in, or the only one of the file', () => {
  const tree = outline();
  assert.equal(flowAt(tree, 'flows/shop.ts', shop.indexOf('vu.get("/")')), 'flows/shop.ts#browse');
  assert.equal(flowAt(tree, 'flows/shop.ts', shop.indexOf('/cart')), 'flows/shop.ts#checkout');
  // Several flows and the cursor in none of them: no flow to go by.
  assert.equal(flowAt(tree, 'flows/shop.ts', 0), null);
  assert.equal(flowAt(tree, 'flows/shop.ts', null), null);
  const single = [{ kind: 'flow', label: 'A', detail: 'flows/a.ts#default', path: ['@ts', '1'], file: 'flows/a.ts', line: 1, children: [] }];
  assert.equal(flowAt(single, 'flows/a.ts', 0), 'flows/a.ts#default');
  assert.equal(flowAt(tree, '', 10), null, 'the configuration has no flow');
});

test('an editor position counts a CRLF once; the text counts it twice', () => {
  const text = 'a\r\nb\r\nc';
  assert.equal(sourceOffset(text, 2), 3);
  assert.equal(sourceOffset(text, 4), 6);
  assert.equal(sourceOffset('a\nb', 2), 2);
});

test('the validation preselects the flow the user is on; an explicit pick stays until they move to another flow', () => {
  // Opened on a flow: it is the target, also over the target remembered from before.
  let state = preselect('all-sequential', null, 'flows/shop.ts#browse', flows);
  assert.deepEqual(state, { choice: 'flows/shop.ts#browse', pick: null });
  // Nothing flow-specific selected (a test, a profile, the project): the target stays.
  assert.deepEqual(preselect('flows/shop.ts#checkout', null, null, flows), { choice: 'flows/shop.ts#checkout', pick: null });
  // A flow validate does not know (the outline is ahead of the check): the target stays.
  assert.deepEqual(preselect('all-sequential', null, 'flows/new.ts#default', flows).choice, 'all-sequential');
  // The user picks "all" in the dropdown while on browse: opening again on browse keeps it.
  const pick = { target: 'all-parallel', context: 'flows/shop.ts#browse' };
  state = preselect('all-parallel', pick, 'flows/shop.ts#browse', flows);
  assert.deepEqual(state, { choice: 'all-parallel', pick });
  // On a test the pick stays too.
  assert.deepEqual(preselect('all-parallel', pick, null, flows), { choice: 'all-parallel', pick });
  // On another flow: that flow, and the pick is let go.
  assert.deepEqual(preselect('all-parallel', pick, 'flows/shop.ts#checkout', flows), { choice: 'flows/shop.ts#checkout', pick: null });
  // A pick made while on no flow gives way to the first flow the user goes to.
  assert.deepEqual(preselect('all-parallel', { target: 'all-parallel', context: null }, 'flows/shop.ts#browse', flows).choice, 'flows/shop.ts#browse');
});
