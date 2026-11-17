import test from 'node:test';
import assert from 'node:assert/strict';
import { fileNodes, nodeKey } from '../src/lib/backend.ts';

test('a file in the tree is not mistaken for the flow written in it', () => {
  const [folder] = fileNodes([{ name: 'flows', path: 'flows', dir: true, size: 0, children: [{ name: 'browse.ts', path: 'flows/browse.ts', dir: false, size: 12, children: [] }] }]);
  assert.equal(folder.kind, 'folder');
  assert.equal(folder.children[0].kind, 'file');
  assert.notEqual(nodeKey(folder.children[0]), nodeKey({ file: 'flows/browse.ts', path: [] }));
});
