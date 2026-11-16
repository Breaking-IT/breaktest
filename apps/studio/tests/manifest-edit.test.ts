import test from 'node:test';
import assert from 'node:assert/strict';
import { createIncluded, manifestBase, uninclude, type ManifestState } from '../src/lib/manifest-edit.ts';

const OLD = 'version: 3\nname: P\ninclude: [flows/]\n';
const CHANGED = 'version: 3\nname: Changed outside Studio\ninclude: [flows/]\n';

function recorder() {
  const stored: [string, boolean][] = [];
  return { stored, store: async (next: string, save: boolean) => { stored.push([next, save]); } };
}

test('a kept manifest without changes is read again from disk before an include edit', async () => {
  // Another file is in the editor; the manifest's buffer is clean but older than the file.
  const state: ManifestState = { kept: { text: OLD, saved: OLD }, read: async () => CHANGED };
  const { stored, store } = recorder();
  const written: string[] = [];
  await createIncluded(state, 'shared/headers/api.yaml', async () => { written.push('api'); }, store);
  assert.deepEqual(written, ['api']);
  assert.deepEqual(stored, [['version: 3\nname: Changed outside Studio\ninclude: [flows/, shared/headers/]\n', true]]);
  // The same for the manifest in the editor without changes.
  assert.deepEqual(await manifestBase({ editor: { text: OLD, saved: OLD }, read: async () => CHANGED }), { text: CHANGED, save: true });
  // Unsaved text wins, and the edit stays unsaved with it.
  const dirty = OLD.replace('name: P', 'name: Typed');
  assert.deepEqual(await manifestBase({ kept: { text: dirty, saved: OLD }, read: async () => CHANGED }), { text: dirty, save: false });
  assert.deepEqual(await manifestBase({ editor: { text: dirty, saved: OLD }, read: async () => CHANGED }), { text: dirty, save: false });
});

test('nothing is written when the manifest cannot include the new file', async () => {
  for (const manifest of ['version: 3\ninclude: flows/\n', 'version: [3\n']) {
    const { stored, store } = recorder();
    const written: string[] = [];
    await assert.rejects(
      createIncluded({ read: async () => manifest }, 'flows/new.yaml', async () => { written.push('new'); }, store),
      /flows\/new\.yaml was not created: breaktest\.yaml cannot include it/,
    );
    assert.deepEqual(written, []);
    assert.deepEqual(stored, []);
  }
  // Covered already: the file is written, the manifest left alone.
  const { stored, store } = recorder();
  const written: string[] = [];
  assert.equal(await createIncluded({ read: async () => OLD }, 'flows/new.yaml', async () => { written.push('new'); }, store), null);
  assert.deepEqual([written, stored], [['new'], []]);
});

test('a new file next to single-file entries is named, not its folder', async () => {
  const { stored, store } = recorder();
  await createIncluded({ read: async () => 'version: 3\ninclude: [flows/checkout-*.yaml]\n' }, 'flows/new.yaml', async () => {}, store);
  assert.deepEqual(stored, [['version: 3\ninclude: [flows/checkout-*.yaml, flows/new.yaml]\n', true]]);
});

test('deleting a file takes out the entry that names it, not folders or patterns', async () => {
  const { stored, store } = recorder();
  const manifest = 'version: 3\ninclude: [flows/, flows/a.yaml, "flows/*.yml"]  # files\n';
  assert.equal(await uninclude({ read: async () => manifest }, 'flows/a.yaml', store), 'removed');
  assert.deepEqual(stored, [['version: 3\ninclude: [flows/, "flows/*.yml"]  # files\n', true]]);
  assert.equal(await uninclude({ read: async () => manifest }, 'flows/b.yaml', store), 'none');
  assert.equal(stored.length, 1);
});
