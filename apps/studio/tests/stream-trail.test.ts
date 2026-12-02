// What a validation's WebSockets and event streams carried: grouped per socket, in order, with
// the engine's markers, the close and the window's own bounds.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { applyAction, emptyValidation, lightAction, lightState, MAX_FRAMES } from '../src/lib/validation-state.ts';
import { hexDump, MAX_TRAIL_MESSAGES, offsetText, prettyText, previewText, trailKey, TRAIL_DATA } from '../src/lib/stream-trail.ts';
import { streamValidation, validationEvents } from '../src/lib/mock-validation.ts';
import type { EngineEvent } from '../src/lib/backend.ts';

const frame = (requestId: string, direction: 'sent' | 'received', data: string, startMs: number, extra: Record<string, unknown> = {}): EngineEvent =>
  ({ type: 'webSocketFrame', requestId, direction, opcode: 1, data, size: data.length, startMs, flowId: 'f', flowName: 'F', transactionId: 't', ...extra });
const run = (events: EngineEvent[]) => {
  const state = emptyValidation();
  applyAction(state, { type: 'reset', phase: '', agent: false });
  applyAction(state, { type: 'events', events });
  return state;
};
const key = (id: string) => trailKey('f', id);

test('frames are grouped per socket, in order, with the close', () => {
  const state = run([
    frame('p1:ws1', 'sent', 'hello', 10), frame('p1:ws2', 'received', 'other', 11), frame('p1:ws1', 'received', 'hi', 12),
    { type: 'webSocketClosed', requestId: 'p1:ws1', startMs: 20, flowId: 'f' },
  ]);
  const one = state.trails[key('p1:ws1')];
  assert.deepEqual(one.messages.map((m) => [m.direction, m.data, m.at]), [['sent', 'hello', 10], ['received', 'hi', 12]]);
  assert.equal(one.kind, 'websocket');
  assert.equal(one.closedAt, 20);
  assert.equal(state.trails[key('p1:ws2')].closedAt, null);
  // The same ids of another flow are another socket.
  assert.equal(state.trails[trailKey('g', 'p1:ws1')], undefined);
  // "Save as HTTP flow" keeps what it kept: every event, whole.
  assert.equal(state.inputs.length, 4);
  assert.equal(state.frames, 4);
});

test('the engine’s dropped marker and truncated flag are kept; event streams are their own kind', () => {
  const state = run([
    frame('w', 'received', 'x'.repeat(10), 1, { truncated: true, size: 70000 }),
    { type: 'webSocketFrame', requestId: 'w', direction: 'received', dropped: true, startMs: 2, flowId: 'f' },
    { type: 'serverSentEvent', requestId: 's', eventName: 'price', eventId: '7', data: '{"a":1}', size: 7, startMs: 3, flowId: 'f' },
    { type: 'serverSentEvent', requestId: 's', dropped: true, startMs: 4, flowId: 'f' },
  ]);
  const ws = state.trails[key('w')].messages;
  assert.equal(ws[0].truncated, true); assert.equal(ws[0].size, 70000);
  assert.equal(ws[1].dropped, true);
  const sse = state.trails[key('s')];
  assert.equal(sse.kind, 'sse');
  assert.deepEqual([sse.messages[0].eventName, sse.messages[0].eventId], ['price', '7']);
  assert.equal(sse.messages[1].dropped, true);
});

test('a socket is bounded per socket, per message and in all; a new run starts empty', () => {
  const many = Array.from({ length: MAX_TRAIL_MESSAGES + 5 }, (_, i) => frame('w', 'sent', 'm', i));
  const state = run(many);
  const trail = state.trails[key('w')];
  assert.equal(trail.messages.length, MAX_TRAIL_MESSAGES);
  assert.equal(trail.cut, true);
  // A long message keeps its start, its size and says it was cut.
  const long = run([frame('w', 'sent', 'a'.repeat(TRAIL_DATA + 10), 1)]).trails[key('w')].messages[0];
  assert.equal(long.data.length, TRAIL_DATA); assert.equal(long.truncated, true); assert.equal(long.size, TRAIL_DATA + 10);
  // The window's total: past MAX_FRAMES no more is kept and the HTTP flow cannot be saved.
  const flood = emptyValidation();
  flood.trailed = MAX_FRAMES; flood.frames = MAX_FRAMES;
  applyAction(flood, { type: 'events', events: [frame('w', 'sent', 'm', 1)] });
  assert.equal(flood.trails[key('w')].messages.length, 0);
  assert.equal(flood.trails[key('w')].cut, true);
  assert.equal(flood.inputsCut, true);
  applyAction(state, { type: 'reset', phase: '', agent: false });
  assert.deepEqual(state.trails, {}); assert.equal(state.trailed, 0);
});

test('the messages stay in the window of the run: neither actions nor snapshots carry them', () => {
  const events = [frame('w', 'received', 'secret-token', 1), { type: 'webSocketClosed', requestId: 'w', startMs: 2, flowId: 'f' } as EngineEvent];
  assert.deepEqual((lightAction({ type: 'events', events }) as { events: unknown[] }).events, []);
  const state = run(events);
  assert.ok(state.trails[key('w')]);
  const light = lightState(state);
  assert.deepEqual(light.trails, {}); assert.equal(light.trailed, 0);
  assert.ok(!JSON.stringify(light).includes('secret-token'));
});

test('the mock validation’s sockets are on their handshake requests', () => {
  const events = validationEvents({ requests: 5, stopOnError: false, thinkTime: false, browser: true });
  const state = run(events);
  const handshake = events.find((e) => e.type === 'sample' && e.requestId === 'p1:ws1');
  assert.ok(handshake && handshake.type === 'sample');
  const trail = state.trails[trailKey(handshake.flowId, 'p1:ws1')];
  assert.ok(trail && trail.messages.length >= 5 && trail.closedAt != null);
  assert.ok(trail.messages.every((m) => m.at >= (handshake.startMs ?? 0)));
  assert.ok(state.trails[trailKey(handshake.flowId, 'p1:ws2')].messages.some((m) => m.dropped));
  assert.ok(state.trails[trailKey(handshake.flowId, 'p1:prices')].messages.length === 1);
  void streamValidation;
});

test('previews: text on one line, JSON pretty-printed, binary as hex, offsets', () => {
  const text = { at: 0, data: '{"a":1,\n "b":[1,2]}', size: 20, opcode: 1 };
  assert.equal(previewText(text), '{"a":1, "b":[1,2]}');
  assert.deepEqual(prettyText(text), { text: '{\n  "a": 1,\n  "b": [\n    1,\n    2\n  ]\n}', json: true });
  assert.equal(prettyText({ ...text, data: 'not json' }).json, false);
  assert.equal(prettyText({ ...text, truncated: true }).json, false, 'a cut message is not parsed');
  const bin = { at: 0, data: 'AAEC/w==', size: 4, opcode: 2 };
  assert.equal(previewText(bin), '00 01 02 ff');
  assert.equal(hexDump(bin.data), '0000  00 01 02 ff');
  assert.equal(offsetText(112, 100), '12 ms'); assert.equal(offsetText(103, 100), '3.0 ms'); assert.equal(offsetText(2600, 100), '2.50 s');
});
