// "Save as HTTP flow": the flows a validation can save, the events for one, and what happens to
// the inputs a validation keeps (which hold real secrets) on the way between the windows.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { exportBlocked, exportEvents, saveableFlows } from '../src/lib/validation-export.ts';
import { applyAction, bridgeSamples, emptyReplica, emptyValidation, Follower, isCommand, lightAction, lightState, MAX_FRAMES, MAX_INPUTS, Publisher, type Action, type ValidationItem } from '../src/lib/validation-state.ts';
import { correlationChoice, groupProposals, groupState, setGroup } from '../src/lib/correlation-review.ts';
import type { CorrelationProposal, EngineEvent, Sample } from '../src/lib/backend.ts';

const SECRET = 'hunter2-real-secret';
const request = (fields: Partial<Sample>): Sample => ({ type: 'sample', kind: 'request', name: 'GET /', ms: 10, startMs: 0, transaction: 'Open', transactionId: 't1', flowId: 'shop', flowName: 'Shop', ok: true, status: 200, sent: 0, received: 0, error: null, url: 'https://shop.example.com/', requestHeaders: null, responseHeaders: null, responseBody: null, resourceType: 'document', requestId: 'r1', redirectedFrom: null, initiator: { type: 'parser' }, ...fields });
const transaction = (fields: Partial<Sample>): Sample => request({ kind: 'transaction', name: 'Open', transaction: null, resourceType: undefined, requestId: undefined, ...fields });
const secret = { type: 'inputs', source: 'secret', name: 'pw', value: SECRET, startMs: 1, transactionId: 't1', flowId: 'shop', flowName: 'Shop' } as const;
const data = { type: 'inputs', source: 'data', file: 'users.csv', options: {}, values: { user: 'alice' }, startMs: 2, transactionId: 't1', flowId: 'shop', flowName: 'Shop' } as const;
const variables = { type: 'inputs', source: 'variables', phase: 'setup', values: { region: 'eu' }, startMs: 0, flowId: 'shop', flowName: 'Shop' } as const;
const pause = { type: 'pause', ms: 5000, startMs: 3, transactionId: 't1', flowId: 'shop', flowName: 'Shop' } as const;
const events = (list: unknown[]): EngineEvent[] => list as EngineEvent[];
const run = (list: unknown[]) => { const state = emptyValidation(); applyAction(state, { type: 'reset', phase: '', agent: false }); applyAction(state, { type: 'events', events: events(list) }); return state; };

test('only flows with a browser request can be saved, in run order', () => {
  const state = run([
    { type: 'flow', name: 'API' },
    request({ flowId: 'api', flowName: 'API', resourceType: undefined, name: 'GET /api' }),
    { type: 'flow', name: 'Checkout' },
    request({ flowId: 'checkout', flowName: 'Checkout' }),
    request({ flowId: 'checkout', flowName: 'Checkout', requestId: 'r2' }),
    transaction({ flowId: 'checkout', flowName: 'Checkout' }),
    { type: 'flow', name: 'Shop' },
    request({}),
  ]);
  assert.deepEqual(saveableFlows(state.samples), [{ id: 'checkout', name: 'Checkout', requests: 2 }, { id: 'shop', name: 'Shop', requests: 1 }]);
  assert.deepEqual(saveableFlows([]), []);
  assert.deepEqual(saveableFlows([request({ resourceType: null })]), []);
});

test('the events of one flow: its samples whole, then its inputs and pauses', () => {
  const state = run([
    request({}), request({ requestId: 'r2', redirectedFrom: 'r1', url: 'https://shop.example.com/next' }), transaction({}),
    request({ flowId: 'other', flowName: 'Other' }),
    variables, secret, data, pause, { ...pause, flowId: 'other' },
  ]);
  state.samples[0] && ((state.samples[0] as Sample).responseDiff = 12);
  (state.samples[2] as Sample).screenshot = { mimeType: 'image/png', width: 1, height: 1, size: 3, base64: 'AAAA' };
  const out = exportEvents(state.samples, state.inputs, 'shop') as Record<string, unknown>[];
  assert.deepEqual(out.map((e) => e.type), ['sample', 'sample', 'sample', 'inputs', 'inputs', 'inputs', 'pause']);
  assert.equal(out[0].requestId, 'r1');
  assert.deepEqual(out[0].initiator, { type: 'parser' });
  assert.equal(out[1].redirectedFrom, 'r1');
  assert.equal(out[0].flowId, 'shop');
  assert.ok(!('responseDiff' in out[0]) && !('screenshot' in out[2]), 'what the window added, and the screenshot, are left out');
  assert.equal(out[4].source, 'secret');
  assert.equal(exportEvents(state.samples, state.inputs, 'other').length, 2);
  assert.equal(exportEvents(state.samples, state.inputs, 'nobody').length, 0);
  // The window's own state is not changed by it.
  assert.equal((state.samples[0] as Sample).responseDiff, 12);
});

test('WebSocket frames are kept for the converter and stay in the window of the run', () => {
  const frame = { type: 'webSocketFrame', requestId: 'ws1', direction: 'sent', opcode: 1, data: `login ${SECRET}`, size: 25, startMs: 4, transactionId: 't1', flowId: 'shop', flowName: 'Shop' };
  const closed = { type: 'webSocketClosed', requestId: 'ws1', startMs: 5, flowId: 'shop', flowName: 'Shop' };
  const state = run([request({ resourceType: 'websocket', requestId: 'ws1', status: 101 }), frame, closed]);
  const out = exportEvents(state.samples, state.inputs, 'shop') as Record<string, unknown>[];
  assert.deepEqual(out.map((e) => e.type), ['sample', 'webSocketFrame', 'webSocketClosed']);
  assert.equal(out[1].data, frame.data);
  const light = JSON.stringify(lightAction({ type: 'events', events: events([frame, closed]) }));
  assert.ok(!light.includes(SECRET) && !light.includes('webSocket'));
  assert.deepEqual(lightState(state).inputs, []);
});

test('server-sent events are kept for the converter like WebSocket frames', () => {
  const received = { type: 'serverSentEvent', requestId: 'sse1', eventName: 'price', eventId: '7', data: `token ${SECRET}`, size: 26, startMs: 4, transactionId: 't1', flowId: 'shop', flowName: 'Shop' };
  const state = run([request({ resourceType: 'eventsource', requestId: 'sse1', status: 200 }), received]);
  const out = exportEvents(state.samples, state.inputs, 'shop') as Record<string, unknown>[];
  assert.deepEqual(out.map((e) => e.type), ['sample', 'serverSentEvent']);
  assert.equal(out[1].data, received.data);
  assert.equal(state.frames, 1);
  const light = JSON.stringify(lightAction({ type: 'events', events: events([received]) }));
  assert.ok(!light.includes(SECRET) && !light.includes('serverSentEvent'));
});

test('a validation the chat ran is not saved: it comes without inputs, and those of the run before are not its own', () => {
  const state = run([request({ requestBody: `user=${SECRET}` }), secret, pause]);
  assert.equal(exportBlocked(state), '');
  applyAction(state, { type: 'replace', samples: [request({ requestBody: `user=${SECRET}` })], logs: [], summary: null, running: false, phase: '', exitCode: 0 });
  assert.deepEqual(state.inputs, [], 'the inputs of the run before are gone');
  assert.match(exportBlocked(state), /chat ran/);
  // The detached window knows too, without getting any input.
  assert.match(exportBlocked(lightState(state)), /chat ran/);
  // A validation started here again can be saved.
  applyAction(state, { type: 'reset', phase: '', agent: false });
  assert.equal(exportBlocked(state), '');
});

test('WebSocket messages do not push a secret out, and a validation that lost an event is not saved', () => {
  const frame = { type: 'webSocketFrame', requestId: 'ws1', direction: 'received', opcode: 1, data: 'tick', size: 4, startMs: 4, flowId: 'shop', flowName: 'Shop' };
  const state = run([request({})]);
  applyAction(state, { type: 'events', events: events(Array.from({ length: MAX_FRAMES + 5 }, () => frame)) });
  assert.equal(state.frames, MAX_FRAMES);
  assert.match(exportBlocked(state), /more input data, WebSocket messages and server-sent events than are kept/);
  // The secret read after all those messages is still kept.
  applyAction(state, { type: 'events', events: events([secret]) });
  assert.ok(state.inputs.some((e) => e.type === 'inputs' && e.source === 'secret'));
  // Inputs have their own budget; past it the validation is not saved either.
  const full = run([request({})]);
  applyAction(full, { type: 'events', events: events(Array.from({ length: MAX_INPUTS }, () => data)) });
  assert.equal(exportBlocked(full), '');
  applyAction(full, { type: 'events', events: events([secret]) });
  assert.match(exportBlocked(full), /more input data/);
  applyAction(full, { type: 'reset', phase: '', agent: false });
  assert.equal(exportBlocked(full), '');
});

test('the kept inputs are cleared with the results and by a new run', () => {
  const state = run([request({}), secret, pause]);
  assert.equal(state.inputs.length, 2);
  applyAction(state, { type: 'reset', phase: 'again', agent: false });
  assert.deepEqual(state.inputs, []);
  applyAction(state, { type: 'events', events: events([secret]) });
  applyAction(state, { type: 'clear' });
  assert.deepEqual(state.inputs, []);
});

test('a secret never leaves the window of the run: not in the light state, the actions, a replica or the bridge', () => {
  const state = run([request({ requestHeaders: 'x: y' }), secret, data, pause]);
  assert.ok(JSON.stringify(state.inputs).includes(SECRET));
  assert.ok(!JSON.stringify(lightState(state)).includes(SECRET));
  assert.deepEqual(lightState(state).inputs, []);
  const action: Action = { type: 'events', events: events([request({}), secret, data, pause]) };
  const light = JSON.stringify(lightAction(action));
  assert.ok(!light.includes(SECRET) && !light.includes('"inputs"') && !light.includes('"pause"'));
  assert.ok(light.includes('"sample"'), 'the results still cross');
  // The detached window's copy, from a snapshot and from actions.
  const publisher = new Publisher();
  const replica = emptyReplica();
  const follower = new Follower(replica, () => {});
  follower.take(publisher.snapshot(1, lightState(state)));
  follower.take(publisher.actions(1, [action]));
  assert.ok(replica.state && replica.state.samples.length >= 2);
  assert.ok(!JSON.stringify(replica.state).includes(SECRET));
  assert.deepEqual(replica.state!.inputs, []);
  // The chat bridge gets results only.
  assert.ok(!JSON.stringify(bridgeSamples(state.samples, state.run)).includes(SECRET));
  // And App.svelte hands the state's inputs to nothing but the command that writes the HAR.
  const app = readFileSync(new URL('../src/App.svelte', import.meta.url), 'utf8');
  const uses = app.split('\n').filter((line) => /\.inputs\b/.test(line));
  assert.equal(uses.length, 1, uses.join('\n'));
  assert.match(uses[0], /exportEvents\(/);
});

test('the detached window can ask for a save, naming a flow', () => {
  assert.ok(isCommand({ type: 'saveHttp', flow: 'shop', session: 1 }));
  assert.ok(isCommand({ type: 'saveHttp', flow: '', session: null }));
  assert.ok(!isCommand({ type: 'saveHttp', session: 1 }));
  assert.ok(!isCommand({ type: 'saveHttp', flow: 3, session: 1 }));
});

const input = (id: string, kind: 'secret' | 'data' | 'variables', enabled = true): CorrelationProposal => ({ id, rule: 'input', group: 'Input data', name: id, variable: id, value: 'v', source: 0, sourceLabel: 'data/users.csv', targets: [1], targetLabels: ['POST /'], generic: false, enabled, extract: null, input: kind });
const rule = (id: string, group: string, generic = false): CorrelationProposal => ({ id, rule: id, group, name: id, variable: id, value: 'value-123456', source: 0, sourceLabel: 'GET /', targets: [1], targetLabels: ['POST /'], generic, enabled: !generic, extract: {} });

test('input data is its own group, at the top, even when listed late', () => {
  const groups = groupProposals([rule('g', 'Generic', true), rule('a', 'ASP.NET'), input('input-data:1:user', 'data'), input('input-secret:pw', 'secret'), input('input-variables:region', 'variables', false)]);
  assert.deepEqual(groups.map((g) => [g.title, g.items.length]), [['Input data', 3], ['ASP.NET', 1], ['Generic candidates', 1]]);
});

test('secrets stay on whatever is chosen, other inputs are switched like any proposal', () => {
  const all = [input('input-secret:pw', 'secret'), input('input-data:1:user', 'data'), input('input-variables:short', 'variables', false)];
  const [group] = groupProposals(all);
  assert.equal(groupState({}, group), 'some');
  const none = setGroup({}, group, false);
  assert.equal(none['input-secret:pw'], true);
  assert.equal(none['input-data:1:user'], false);
  assert.equal(groupState(none, group), 'some');
  assert.deepEqual(correlationChoice(all, none, []), { noRules: false, generic: false, skip: ['input-data:1:user'], include: [], ruleFiles: [] });
  assert.deepEqual(correlationChoice(all, { 'input-variables:short': true, 'input-secret:pw': false }, []).include, ['input-variables:short']);
  assert.deepEqual(correlationChoice(all, { 'input-secret:pw': false }, []).skip, []);
});
