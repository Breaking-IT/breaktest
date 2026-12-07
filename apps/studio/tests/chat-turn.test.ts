import {test} from 'node:test';
import assert from 'node:assert/strict';
import {formatClock, formatDuration, toolFold, toolMark, turnLayout, turnTime} from '../src/lib/chat-turn.ts';
import type {ChatActivity, ChatTurn} from '../src/lib/agent-chat.ts';

const tool = (step: number|undefined, id: string, status = 'completed'): ChatActivity => ({id, label: id, status, ...(step === undefined ? {} : {step})});
const turn = (fields: Partial<ChatTurn>): ChatTurn => ({id: 't', prompt: 'p', text: '', status: 'completed', error: null, activity: [], ...fields});
const shape = (layout: ReturnType<typeof turnLayout>) => layout.steps.map(s => s.kind !== 'tools' ? s.text : s.items.map(i => i.id).join('+'));

test('the clock of a running turn counts minutes and seconds, then hours', () => {
  assert.equal(formatClock(0), '0:00');
  assert.equal(formatClock(999), '0:00');
  assert.equal(formatClock(42_000), '0:42');
  assert.equal(formatClock(72_500), '1:12');
  assert.equal(formatClock(3_723_000), '1:02:03');
  assert.equal(formatClock(-5_000), '0:00');
});

test('a finished turn says how long it took in the largest two units', () => {
  assert.equal(formatDuration(200), '<1s');
  assert.equal(formatDuration(8_000), '8s');
  assert.equal(formatDuration(60_000), '1m');
  assert.equal(formatDuration(72_000), '1m 12s');
  assert.equal(formatDuration(3_600_000), '1h');
  assert.equal(formatDuration(3_780_000), '1h 3m');
});

test('the header is live while the turn runs and the total once it ends', () => {
  assert.equal(turnTime(turn({status: 'running', startedAt: 1_000}), 43_000), 'Working · 0:42');
  assert.equal(turnTime(turn({status: 'running'}), 43_000), 'Working…');
  assert.equal(turnTime(turn({status: 'completed', startedAt: 1_000, endedAt: 73_000}), 999_999), 'Worked for 1m 12s');
  assert.equal(turnTime(turn({status: 'stopped', startedAt: 1_000, endedAt: 6_000}), 0), 'Stopped after 5s');
  assert.equal(turnTime(turn({status: 'failed', startedAt: 1_000, endedAt: 3_000}), 0), 'Failed after 2s');
  // Saved before times were recorded, or interrupted when Studio quit.
  assert.equal(turnTime(turn({status: 'completed'}), 0), '');
  assert.equal(turnTime(turn({status: 'stopped', startedAt: 1_000}), 0), '');
});

test('interim messages sit between the tool calls they came between, and the last is the reply', () => {
  const layout = turnLayout(turn({
    parts: [{step: 1, text: "I'll inspect"}, {step: 4, text: 'Now checking'}, {step: 7, text: 'Done.'}],
    activity: [tool(2, 'a'), tool(3, 'b'), tool(5, 'c'), tool(6, 'd', 'failed')],
  }));
  assert.deepEqual(shape(layout), ["I'll inspect", 'a+b', 'Now checking', 'c+d']);
  assert.equal(layout.reply, 'Done.');
});

test('a finished turn whose last message came before more tool calls still ends with that message', () => {
  const layout = turnLayout(turn({parts: [{step: 1, text: 'Plan'}, {step: 2, text: 'Summary'}], activity: [tool(3, 'a')]}));
  assert.deepEqual(shape(layout), ['Plan', 'a']);
  assert.equal(layout.reply, 'Summary');
});

test('while running, a message followed by tool calls is a step, not the reply', () => {
  const running = turn({status: 'running', parts: [{step: 1, text: "I'll inspect"}], activity: [tool(2, 'a', 'running')]});
  assert.deepEqual(shape(turnLayout(running)), ["I'll inspect", 'a']);
  assert.equal(turnLayout(running).reply, '');
  const latest = turn({status: 'running', parts: [{step: 1, text: "I'll inspect"}, {step: 3, text: 'Writing'}], activity: [tool(2, 'a')]});
  assert.deepEqual(shape(turnLayout(latest)), ["I'll inspect", 'a']);
  assert.equal(turnLayout(latest).reply, 'Writing');
});

test('bare reads are omitted from groups while targets and refusal reasons remain visible', () => {
  const layout = turnLayout(turn({activity: [
    tool(1, 'read'), tool(2, 'Read · src/a.ts'), {...tool(3, 'Read', 'failed'), note: 'Permission denied'},
  ]}));
  assert.deepEqual(shape(layout), ['Read · src/a.ts+Read']);
  assert.deepEqual(turnLayout(turn({activity: [tool(1, 'Read')]})).steps, []);
  // A bare read that failed without a reason, or is still running, stays visible.
  assert.deepEqual(shape(turnLayout(turn({status: 'running', activity: [
    tool(1, 'read'), tool(2, 'Read', 'failed'), tool(3, 'read', 'running'),
  ]}))), ['Read+read']);
});

test('blank blocks are left out', () => {
  const layout = turnLayout(turn({parts: [{step: 1, text: '  '}, {step: 3, text: 'Done'}], activity: [tool(2, 'a')]}));
  assert.deepEqual(shape(layout), ['a']);
  assert.equal(layout.reply, 'Done');
});

test('a saved turn without steps, or one streamed as one block, shows its tool calls and then its text', () => {
  const saved = turnLayout(turn({text: 'Old reply', activity: [tool(undefined, 'a'), tool(undefined, 'b')]}));
  assert.deepEqual(shape(saved), ['a+b']);
  assert.equal(saved.reply, 'Old reply');
  // Antigravity appends every delta to one block that began before its tool calls.
  const single = turnLayout(turn({parts: [{step: 1, text: 'Looked and fixed it'}], activity: [tool(2, 'a'), tool(3, 'b')]}));
  assert.deepEqual(shape(single), ['a+b']);
  assert.equal(single.reply, 'Looked and fixed it');
  // A note Studio adds before the agent starts has no step and comes first.
  const note = turnLayout(turn({parts: [{step: 1, text: 'Hi'}, {step: 3, text: 'Bye'}], activity: [tool(undefined, 'new-session'), tool(2, 'a')]}));
  assert.deepEqual(shape(note), ['new-session', 'Hi', 'a']);
});

test('a turn with only text has no steps', () => {
  assert.deepEqual(turnLayout(turn({parts: [{step: 1, text: 'Hello'}]})), {steps: [], reply: 'Hello', sent: []});
  assert.deepEqual(turnLayout(turn({status: 'running'})), {steps: [], reply: '', sent: []});
});

const ids = (list: ChatActivity[]) => list.map(i => i.id);

test('the group the agent works in shows the call running now, with the earlier ones folded above', () => {
  const fold = toolFold([tool(1, 'a'), tool(2, 'b', 'failed'), tool(3, 'c'), tool(4, 'd', 'running')], true);
  assert.equal(fold.latest?.id, 'd');
  assert.deepEqual(ids(fold.earlier), ['a', 'b', 'c']);
  assert.equal(fold.summary, '3 earlier tool calls');
  assert.equal(fold.failed, 1);
  // A new call replaces the previous one in that spot.
  const next = toolFold([tool(1, 'a'), tool(2, 'b', 'failed'), tool(3, 'c'), tool(4, 'd'), tool(5, 'e', 'running')], true);
  assert.equal(next.latest?.id, 'e');
  assert.deepEqual(ids(next.earlier), ['a', 'b', 'c', 'd']);
});

test('between calls, or with calls that ended out of order, the current group shows its last or running call', () => {
  assert.equal(toolFold([tool(1, 'a'), tool(2, 'b')], true).latest?.id, 'b');
  const parallel = toolFold([tool(1, 'a', 'running'), tool(2, 'b')], true);
  assert.equal(parallel.latest?.id, 'a');
  assert.deepEqual(ids(parallel.earlier), ['b']);
  const one = toolFold([tool(1, 'a', 'running')], true);
  assert.deepEqual([one.latest?.id, one.earlier, one.summary], ['a', [], '']);
  assert.equal(toolFold([tool(1, 'a'), tool(2, 'b', 'running')], true).summary, '1 earlier tool call');
});

test('a finished group is one folded line, or its only call', () => {
  const done = toolFold([tool(1, 'a'), tool(2, 'b', 'failed'), tool(3, 'c')], false);
  assert.equal(done.latest, null);
  assert.deepEqual(ids(done.earlier), ['a', 'b', 'c']);
  assert.equal(done.summary, '3 tool calls');
  assert.equal(done.failed, 1);
  const single = toolFold([tool(1, 'a', 'failed')], false);
  assert.deepEqual([single.latest?.id, single.earlier, single.summary], ['a', [], '']);
});

test('a call shows running only while its turn runs', () => {
  assert.equal(toolMark({status: 'running'}, true), 'running');
  assert.equal(toolMark({status: 'running'}, false), 'stopped');
  assert.equal(toolMark({status: 'stopped'}, false), 'stopped');
  assert.equal(toolMark({status: 'completed'}, true), 'done');
  assert.equal(toolMark({status: 'failed'}, false), 'failed');
});

test('a message sent into the turn shows where the agent read it, and the reply answers it', () => {
  const read = turnLayout(turn({
    parts: [{step: 1, text: 'Looking'}, {step: 4, text: 'Done, cart too'}],
    activity: [tool(2, 'a')],
    followUps: [{text: 'Also the cart', step: 3}],
  }));
  assert.deepEqual(shape(read), ['Looking', 'a', 'Also the cart']);
  assert.equal(read.steps[2].kind, 'asked');
  assert.equal(read.reply, 'Done, cart too');
  assert.deepEqual(read.sent, []);
  // Read, but not answered yet: the earlier message is no reply to it.
  const waiting = turnLayout(turn({status: 'running', parts: [{step: 1, text: 'A story'}], followUps: [{text: 'PINEAPPLE', step: 2}]}));
  assert.deepEqual(shape(waiting), ['A story', 'PINEAPPLE']);
  assert.equal(waiting.reply, '');
  // Sent but not read: it waits below the steps.
  const sent = turnLayout(turn({status: 'running', parts: [{step: 1, text: 'Looking'}], followUps: [{text: 'Also the cart'}]}));
  assert.deepEqual(sent.sent, ['Also the cart']);
  assert.equal(sent.reply, 'Looking');
});
