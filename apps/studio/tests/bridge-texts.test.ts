import test from 'node:test';
import assert from 'node:assert/strict';
import { BridgeTexts, WHOLE_BELOW, changedRange } from '../src/lib/bridge-texts.ts';
import { generatedCsv } from '../src/lib/backend.ts';

const apply = (before: string, edit: { from: number; to: number; insert: string }) => before.slice(0, edit.from) + edit.insert + before.slice(edit.to);

test('the changed range keeps the common start and end, never half a surrogate pair', () => {
  assert.deepEqual(changedRange('abcdef', 'abXYef'), { from: 2, to: 4, insert: 'XY' });
  assert.deepEqual(changedRange('abc', 'abc'), { from: 3, to: 3, insert: '' });
  assert.deepEqual(changedRange('abc', 'abcd'), { from: 3, to: 3, insert: 'd' });
  assert.deepEqual(changedRange('aXa', 'aa'), { from: 1, to: 2, insert: '' });
  // 😀 and 😁 share their high surrogate; 😀 and 🙀 their low one.
  assert.deepEqual(changedRange('x😀y', 'x😁y'), { from: 1, to: 3, insert: '😁' });
  assert.deepEqual(changedRange('x😀y', 'x🙀y'), { from: 1, to: 3, insert: '🙀' });
  // Past the chunked part, on a large text.
  const big = generatedCsv(1);
  const at = big.length >> 1;
  const edited = big.slice(0, at) + 'changed' + big.slice(at + 3);
  const range = changedRange(big, edited);
  assert.equal(apply(big, range), edited);
  assert.ok(range.to - range.from <= 3 && range.insert.length <= 7);
});

test('a large text goes whole once, then as what changed in it', () => {
  const texts = new BridgeTexts();
  const big = generatedCsv(1);
  assert.ok(big.length >= WHOLE_BELOW);
  const first = texts.encode({ file: '/p/data/big.csv', text: big, dirtyFiles: { '/p/small.ts': 'x' } });
  assert.equal(first.text, big);
  assert.deepEqual(first.textEdits, {});
  const id = first.textIds[''];

  // Something else changed: the text goes as its id alone.
  const kept = texts.encode({ file: '/p/data/big.csv', text: big, dirtyFiles: { '/p/small.ts': 'x' } });
  assert.equal('text' in kept, false);
  assert.deepEqual(kept.textEdits, { '': { base: id, from: 0, to: 0, insert: '' } });
  assert.equal(kept.textIds[''], id);
  // A small text goes whole every time.
  assert.deepEqual(kept.dirtyFiles, { '/p/small.ts': 'x' });

  // Edited: an edit of that text, with an id of its own.
  const edited = 'id2' + big.slice(2);
  const typed = texts.encode({ file: '/p/data/big.csv', text: edited, dirtyFiles: {} });
  assert.notEqual(typed.textIds[''], id);
  const edit = typed.textEdits[''];
  assert.equal(edit.base, id);
  assert.equal(apply(big, edit), edited);

  // Another file opened: the edited one is now an unsaved file, still not sent whole.
  const moved = texts.encode({ file: '/p/small.ts', text: 'x', dirtyFiles: { '/p/data/big.csv': edited } });
  assert.deepEqual(moved.dirtyFiles, {});
  assert.deepEqual(moved.textEdits, { '/p/data/big.csv': { base: typed.textIds[''], from: 0, to: 0, insert: '' } });

  // After the bridge asked for them, the texts go whole again.
  texts.clear();
  const again = texts.encode({ file: '/p/small.ts', text: 'x', dirtyFiles: { '/p/data/big.csv': edited } });
  assert.equal(again.dirtyFiles['/p/data/big.csv'], edited);
  assert.deepEqual(again.textEdits, {});
});

test('a text dropped from a snapshot goes whole when it comes back', () => {
  const texts = new BridgeTexts();
  const big = generatedCsv(1);
  texts.encode({ file: '/p/a.csv', text: big });
  texts.encode({ file: '/p/b.ts', text: 'x' });
  assert.equal(texts.encode({ file: '/p/a.csv', text: big }).text, big);
});
