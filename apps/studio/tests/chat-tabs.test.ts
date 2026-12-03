import {test} from 'node:test';
import assert from 'node:assert/strict';
import {autoTitle, becomesUnread, closedChats, closeQuestion, emptyIndex, neighbour, previewIndex, tabShortcut, tabStatus, tabTitle, type ChatEntry} from '../src/lib/chat-tabs.ts';

const entry = (id: string, updated = 0, title = ''): ChatEntry => ({id, title, agent: 'claude', created: 0, updated});
const key = (key: string, o: Partial<{code: string; metaKey: boolean; ctrlKey: boolean; shiftKey: boolean; altKey: boolean}> = {}) =>
  tabShortcut({key, code: o.code, metaKey: !!o.metaKey, ctrlKey: !!o.ctrlKey, shiftKey: !!o.shiftKey, altKey: !!o.altKey});

test('a tab is named by the user, else after its first message as the backend names it, else New chat', () => {
  assert.equal(tabTitle({title: 'Login fix'}, 'Explain this'), 'Login fix');
  assert.equal(tabTitle({title: ''}, '\n  Explain   what this plan does\nand more'), 'Explain what this plan does');
  assert.equal(tabTitle(undefined), 'New chat');
  assert.equal(autoTitle('Translate all remaining JMeter script markers in these files into working TypeScript'), 'Translate all remaining JMeter script markers…');
  assert.ok([...autoTitle('x'.repeat(200))].length <= 48);
});

test('the strip shows a permission request before work, and work before unread', () => {
  assert.equal(tabStatus({running: true, pending: 1, unread: true}), 'permission');
  assert.equal(tabStatus({running: true, pending: 0, unread: true}), 'working');
  assert.equal(tabStatus({running: false, pending: 0, unread: true}), 'unread');
  assert.equal(tabStatus({running: false, pending: 0, unread: false}), 'idle');
});

test('a turn that ends in a tab not shown leaves it unread', () => {
  assert.equal(becomesUnread({wasRunning: true, running: false, seen: false}), true);
  assert.equal(becomesUnread({wasRunning: true, running: false, seen: true}), false);
  assert.equal(becomesUnread({wasRunning: false, running: false, seen: false}), false);
  assert.equal(becomesUnread({wasRunning: true, running: true, seen: false}), false);
});

test('next and previous go around the ends', () => {
  assert.equal(neighbour(['a', 'b', 'c'], 'c', 1), 'a');
  assert.equal(neighbour(['a', 'b', 'c'], 'a', -1), 'c');
  assert.equal(neighbour(['a', 'b', 'c'], 'b', 1), 'c');
  assert.equal(neighbour(['a'], 'a', 1), 'a');
  assert.equal(neighbour([], null, 1), null);
});

test('keyboard: new, close, next and previous tab', () => {
  assert.equal(key('t', {metaKey: true}), 'new');
  assert.equal(key('T', {ctrlKey: true}), 'new');
  assert.equal(key('w', {metaKey: true}), 'close');
  assert.equal(key('Tab', {ctrlKey: true}), 'next');
  assert.equal(key('Tab', {ctrlKey: true, shiftKey: true}), 'previous');
  assert.equal(key('}', {metaKey: true, shiftKey: true, code: 'BracketRight'}), 'next');
  assert.equal(key('{', {metaKey: true, shiftKey: true, code: 'BracketLeft'}), 'previous');
  // Typing and other shortcuts pass.
  assert.equal(key('t'), null);
  assert.equal(key('Tab'), null);
  assert.equal(key('t', {metaKey: true, shiftKey: true}), null);
  assert.equal(key('w', {metaKey: true, altKey: true}), null);
  assert.equal(key('Enter', {metaKey: true}), null);
});

test('closing asks only while the agent works or waits for an answer', () => {
  assert.deepEqual(closeQuestion('Fix', 'Claude Code', 'working'), { title: 'Close "Fix" and stop Claude Code?', message: '"Fix" is still working.', confirm: 'Close and stop', danger: true });
  assert.match(closeQuestion('Fix', 'Claude Code', 'permission')!.message!, /permission request/);
  assert.equal(closeQuestion('Fix', 'Codex', 'unread'), null);
  assert.equal(closeQuestion('Fix', 'Codex', 'idle'), null);
});

test('closed chats are listed newest first', () => {
  const index = {chats: [entry('a', 1), entry('b', 3), entry('c', 2)], open: ['a'], active: 'a'};
  assert.deepEqual(closedChats(index).map((c) => c.id), ['b', 'c']);
});

test('the preview opens a tab beside the active one and shows a neighbour when it closes', () => {
  let index = previewIndex(emptyIndex(), {add: entry('a')});
  index = previewIndex(index, {add: entry('b')});
  index = previewIndex(index, {active: 'a'});
  index = previewIndex(index, {add: entry('c')});
  assert.deepEqual(index.open, ['a', 'c', 'b']);
  assert.equal(index.active, 'c');
  index = previewIndex(index, {close: 'c'});
  assert.equal(index.active, 'b');
  index = previewIndex(index, {close: 'b'});
  assert.equal(index.active, 'a');
  index = previewIndex(index, {close: 'a'});
  assert.equal(index.active, null);
});
