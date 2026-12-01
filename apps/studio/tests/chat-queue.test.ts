import {test} from 'node:test';
import assert from 'node:assert/strict';
import {batchPrompt, delivery, draftAfterStop, editQueued, nextBatch, queueStatus, removeQueued, unreadFollowUps, type QueuedMessage} from '../src/lib/chat-queue.ts';

const shot = {} as File;
const q = (id: string, text: string, screenshot?: File): QueuedMessage => ({id, text, ...(screenshot ? {screenshot} : {})});

test('a message is its own turn when idle, joins a running turn only where the CLI reads it, and is queued otherwise', () => {
  assert.equal(delivery({busy: false, followUp: false, queued: 0, screenshot: false}), 'send');
  assert.equal(delivery({busy: true, followUp: true, queued: 0, screenshot: false}), 'turn');
  assert.equal(delivery({busy: true, followUp: false, queued: 0, screenshot: false}), 'queue');
  // Nothing overtakes a queued message, and a running turn takes no screenshot.
  assert.equal(delivery({busy: true, followUp: true, queued: 1, screenshot: false}), 'queue');
  assert.equal(delivery({busy: true, followUp: true, queued: 0, screenshot: true}), 'queue');
  // A queue held after a failed turn keeps new messages behind it.
  assert.equal(delivery({busy: false, followUp: true, queued: 2, screenshot: false}), 'queue');
});

test('the queue waits for the turn, sends after a completed one, and holds after one that did not complete', () => {
  assert.equal(queueStatus({queued: 0, busy: true, held: false}), 'empty');
  assert.equal(queueStatus({queued: 1, busy: true, held: false, last: 'running'}), 'waiting');
  assert.equal(queueStatus({queued: 1, busy: false, held: false, last: 'completed'}), 'ready');
  assert.equal(queueStatus({queued: 1, busy: false, held: false}), 'ready');
  assert.equal(queueStatus({queued: 1, busy: false, held: false, last: 'failed'}), 'paused');
  assert.equal(queueStatus({queued: 1, busy: false, held: false, last: 'stopped'}), 'paused');
  // Sending it failed: it waits for the user rather than retrying.
  assert.equal(queueStatus({queued: 1, busy: false, held: true, last: 'completed'}), 'paused');
});

test('queued messages go out together as one turn, in order, with at most one screenshot', () => {
  const {batch, rest} = nextBatch([q('a', 'First'), q('b', 'Second', shot), q('c', 'Third'), q('d', 'Fourth', shot), q('e', 'Fifth')]);
  assert.deepEqual(batch.map(m => m.id), ['a', 'b', 'c']);
  assert.deepEqual(rest.map(m => m.id), ['d', 'e']);
  assert.equal(batchPrompt(batch), 'First\n\nSecond\n\nThird');
  assert.deepEqual(nextBatch([q('a', ' Only ')]).rest, []);
  assert.equal(batchPrompt([q('a', ' Only '), q('b', '')]), 'Only');
  assert.deepEqual(nextBatch([]), {batch: [], rest: []});
});

test('a queued message can be edited or removed before it is sent', () => {
  const queue = [q('a', 'First'), q('b', 'Second')];
  assert.deepEqual(editQueued(queue, 'b', 'Second, edited'), [q('a', 'First'), q('b', 'Second, edited')]);
  // Emptied by editing: removed, unless it still carries a screenshot.
  assert.deepEqual(editQueued(queue, 'a', '  '), [q('b', 'Second')]);
  assert.equal(editQueued([q('a', 'Look', shot)], 'a', '').length, 1);
  assert.deepEqual(removeQueued(queue, 'a'), [q('b', 'Second')]);
  assert.deepEqual(removeQueued(queue, 'missing'), queue);
});

test('Stop returns what the agent never read to the message box, in the order it was written', () => {
  assert.deepEqual(unreadFollowUps({followUps: [{text: 'Read', step: 3}, {text: 'Unread'}]}), ['Unread']);
  assert.deepEqual(unreadFollowUps(undefined), []);
  assert.equal(draftAfterStop(['Unread'], [q('a', 'Queued 1'), q('b', 'Queued 2')], 'Typing'), 'Unread\n\nQueued 1\n\nQueued 2\n\nTyping');
  assert.equal(draftAfterStop([], [], ' '), '');
});
