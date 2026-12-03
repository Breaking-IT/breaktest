import test from 'node:test';
import assert from 'node:assert/strict';
import { Confirmation, deleteEntriesQuestion, toRequest, unusedRecordingsQuestion } from '../src/lib/confirm.ts';

test('a question written as one text asks its first sentence that ends in a question mark', () => {
  assert.deepEqual(toRequest('Close without saving?'), { title: 'Close without saving?' });
  assert.deepEqual(toRequest('Delete the rule a? Save writes the change.'), { title: 'Delete the rule a?', message: 'Save writes the change.' });
  assert.deepEqual(toRequest('Nothing is asked here.'), { title: 'Nothing is asked here.' });
  // A question mark after the first line does not make the first line a question.
  assert.deepEqual(toRequest('Files changed.\nReplace them?'), { title: 'Files changed.\nReplace them?' });
  const request = { title: 'Go?', confirm: 'Go' };
  assert.equal(toRequest(request), request);
});

test('one question at a time: the answer resolves it, a newer question waits its turn', async () => {
  const confirmation = new Confirmation();
  const seen: (string | null)[] = [];
  const stop = confirmation.subscribe((request) => seen.push(request?.title ?? null));
  const first = confirmation.ask('First?');
  const second = confirmation.ask({ title: 'Second?' });
  assert.equal(confirmation.request?.title, 'First?');
  confirmation.answer(true);
  assert.equal(await first, true);
  assert.equal(confirmation.request?.title, 'Second?');
  confirmation.answer(false);
  assert.equal(await second, false);
  assert.equal(confirmation.request, null);
  stop();
  void confirmation.ask('Unseen?');
  assert.deepEqual(seen, [null, 'First?', 'Second?', null]);
});

test('deleting asks with what goes and that it cannot be undone', () => {
  assert.deepEqual(unusedRecordingsQuestion(1).title, 'Delete 1 recording that no request uses?');
  assert.deepEqual(unusedRecordingsQuestion(3).title, 'Delete 3 recordings that no request uses?');
  const one = deleteEntriesQuestion(['data/users.csv'], false, []);
  assert.deepEqual(one, { title: 'Delete data/users.csv?', message: 'This cannot be undone.', details: undefined, confirm: 'Delete', danger: true });
  assert.equal(deleteEntriesQuestion(['data/'], true, []).title, 'Delete the folder data?');
  const many = deleteEntriesQuestion(['data/', 'flows/a.ts'], true, ['flows/a.ts']);
  assert.equal(many.title, 'Delete these 2 entries?');
  assert.deepEqual(many.details, ['data/', 'flows/a.ts']);
  assert.equal(many.message, 'Folders are deleted with everything in them. Unsaved changes to flows/a.ts will be lost. This cannot be undone.');
});
