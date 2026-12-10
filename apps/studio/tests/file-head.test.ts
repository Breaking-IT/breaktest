import test from 'node:test';
import assert from 'node:assert/strict';
import { generatedCsv, headOf, readHead } from '../src/lib/backend.ts';

test('a file within the limit comes whole', () => {
  assert.deepEqual(headOf('a,b\n1,2\n', 8), { text: 'a,b\n1,2\n', size: 8, truncated: false });
});

test('a longer file ends after its last whole line', () => {
  assert.deepEqual(headOf('id,name\n1,anna\n2,bob\n', 18), { text: 'id,name\n1,anna\n', size: 21, truncated: true });
  // One line longer than the limit is cut at the limit.
  assert.deepEqual(headOf('abcdef', 4), { text: 'abcd', size: 6, truncated: true });
});

test('the head is read on its own where the transport can, else cut from the whole file', async () => {
  const text = generatedCsv(1);
  const reads: string[] = [];
  const whole = { readFile: async (path: string) => { reads.push(`whole ${path}`); return text; } };
  const head = await readHead(whole, 'data/big.csv', 64 * 1024);
  assert.ok(head.truncated && head.size === text.length && head.text.length <= 64 * 1024);
  assert.ok(head.text.startsWith('id,email,token,amount\n1,') && head.text.endsWith('\n'));
  const own = { ...whole, readFileHead: async (path: string, max: number) => { reads.push(`head ${path} ${max}`); return headOf('a\n', max); } };
  assert.deepEqual(await readHead(own, 'data/big.csv', 10), { text: 'a\n', size: 2, truncated: false });
  assert.deepEqual(reads, ['whole data/big.csv', 'head data/big.csv 10']);
});
