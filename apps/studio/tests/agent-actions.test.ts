// What the chat's agent asks Studio to do (agent-actions.ts): the parameters, what they name,
// the options of a save, and replies that never carry a validation's inputs.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { appliedCounts, browserMissing, chatRun, correlationFor, harDefaults, harOptions, openTarget, saveHttp, type SaveDeps } from '../src/lib/agent-actions.ts';
import { exportEvents } from '../src/lib/validation-export.ts';
import { applyAction, BRIDGE_LONG_FRAMES, bridgeIndices, bridgePageStats, bridgeSamples, emptyValidation, type ValidationItem, type ValidationOptions } from '../src/lib/validation-state.ts';
import type { BrowserLongFrameEvent, BrowserStatsEvent, CorrelationProposal, EngineEvent, HarAnalysis, HarOptions, OutlineNode, Sample } from '../src/lib/backend.ts';
import type { BrowserStatus } from '../src/lib/browser-support.ts';

const SECRET = 'hunter2-real-secret';
const node = (kind: string, label: string, detail = '', file = ''): OutlineNode => ({ kind, label, detail, path: ['@ts', '0'], file, line: 1, children: [] });
const outline = [
  node('flow', 'Shop', 'flows/shop.ts#default', 'flows/shop.ts'),
  node('flow', 'Checkout', 'flows/checkout.ts#checkout', 'flows/checkout.ts'),
  node('test', 'smoke'), node('profile', 'local', 'default'),
];
const request = (fields: Partial<Sample>): Sample => ({ type: 'sample', kind: 'request', name: 'GET /', ms: 10, startMs: 0, transaction: 'Open', transactionId: 't1', flowId: 'flows/shop.ts#default', flowName: 'Shop', ok: true, status: 200, sent: 0, received: 0, error: null, url: 'https://shop.example.com/', requestHeaders: null, responseHeaders: null, responseBody: null, resourceType: 'document', requestId: 'r1', redirectedFrom: null, initiator: { type: 'parser' }, ...fields });
const secret = { type: 'inputs', source: 'secret', name: 'pw', value: SECRET, startMs: 1, transactionId: 't1', flowId: 'flows/shop.ts#default', flowName: 'Shop' } as const;
const run = (list: unknown[]) => { const state = emptyValidation(); applyAction(state, { type: 'reset', phase: '', agent: false }); applyAction(state, { type: 'events', events: list as EngineEvent[] }); applyAction(state, { type: 'exit', code: 0 }); return state; };
const options: ValidationOptions = { onError: 'continue', thinkTime: false, headed: false, viewport: '' };

test('open names one flow, test, profile, file or result, and lists what exists when it is not found', () => {
  const place = { outline, files: ['breaktest.config.ts', 'flows/shop.ts'], samples: [] as ValidationItem[] };
  const flow = openTarget({ flow: 'flows/checkout.ts#checkout' }, place);
  assert.equal(flow.kind === 'node' && flow.node.label, 'Checkout');
  // A flow's file name or export names it when only one flow has it.
  assert.deepEqual(openTarget({ flow: 'shop' }, place).opened, { flow: 'flows/shop.ts#default', name: 'Shop' });
  assert.throws(() => openTarget({ flow: 'cart' }, place), /No flow `cart`: the flows are `flows\/shop.ts#default`, `flows\/checkout.ts#checkout`/);
  assert.deepEqual(openTarget({ test: 'smoke' }, place).opened, { test: 'smoke' });
  assert.throws(() => openTarget({ profile: 'prod' }, place), /No profile `prod`: the profiles are `local`/);
  assert.deepEqual(openTarget({ file: './flows/shop.ts', line: 4 }, place), { kind: 'file', file: 'flows/shop.ts', line: 4, opened: { file: 'flows/shop.ts', line: 4 } });
  assert.throws(() => openTarget({ file: 'flows/nope.ts' }, place), /not a file of the project/);
  assert.throws(() => openTarget({ flow: 'shop', test: 'smoke' }, place), /Name one thing/);
  assert.throws(() => openTarget({ line: 3 }, place), /Name one thing/);
  assert.throws(() => openTarget({ flow: 3 }, place), /`flow` must be a string/);
  assert.throws(() => openTarget({ node: 'x' }, place), /Unknown parameter `node`/);
  assert.throws(() => openTarget({ result: 0 }, place), /Studio shows no validation/);
});

test('a result is the one the chat lists at that index, also when earlier failures come first', () => {
  const samples: ValidationItem[] = [{ flow: 'Shop' }, request({ name: 'GET /broken', ok: false, status: 500 }), ...Array.from({ length: 120 }, (_, i) => request({ name: `GET /${i}` }))];
  const listedByBridge = bridgeSamples(samples);
  const indices = bridgeIndices(samples);
  assert.equal(indices.length, listedByBridge.length);
  assert.deepEqual(indices.map((i) => (samples[i] as Sample).name), listedByBridge.map((s) => (s as Sample).name));
  const first = openTarget({ result: 0 }, { outline, files: [], samples });
  assert.deepEqual(first.kind === 'result' && [first.index, first.opened.name], [1, 'GET /broken']);
  const last = openTarget({ result: 100 }, { outline, files: [], samples });
  assert.equal(last.kind === 'result' && last.index, samples.length - 1);
  assert.throws(() => openTarget({ result: 101 }, { outline, files: [], samples }), /has 101 results: `result` is their index, 0 to 100/);
  assert.throws(() => openTarget({ result: 0 }, { outline, files: [], samples: [{ flow: 'Shop' }, request({})] }), /where the flow `Shop` starts/);
});

test('validate runs a target with the options for this run only', () => {
  const flows = outline.filter((n) => n.kind === 'flow').map((n) => n.detail);
  const one = chatRun({ flow: 'checkout', headed: true, viewport: '1280x720' }, flows, options);
  assert.deepEqual(one, { target: 'flows/checkout.ts#checkout', options: { onError: 'continue', thinkTime: false, headed: true, viewport: '1280x720' } });
  assert.equal(options.headed, false, "the user's options are not changed");
  assert.equal(chatRun({}, flows, options).target, 'all-sequential');
  assert.equal(chatRun({ parallel: true, thinkTime: true }, flows, options).target, 'all-parallel');
  assert.throws(() => chatRun({ flow: 'shop', parallel: true }, flows, options), /`parallel` runs all flows/);
  assert.throws(() => chatRun({ viewport: 'wide' }, flows, options), /WIDTHxHEIGHT/);
  assert.equal(chatRun({ viewport: '' }, flows, { ...options, viewport: '800x600' }).options.viewport, '');
  assert.throws(() => chatRun({}, [], options), /no flows/);
});

test('missing browser support is said, not offered in a dialog', () => {
  const status = (fields: Partial<BrowserStatus>): BrowserStatus => ({ playwright: '1.65', ready: true, missing: null, missingHeaded: null, root: '/r', systemRoot: null, package: { installed: true }, node: {}, headless: null, chromium: null, ...fields });
  assert.equal(browserMissing(status({}), true), '');
  assert.match(browserMissing(status({ ready: false, missing: 'no browser' }), false), /Browser support is not installed \(no browser\)/);
  assert.match(browserMissing(status({ missingHeaded: 'no Chromium' }), true), /full Chromium.*validate without `headed`/);
  assert.equal(browserMissing(status({ missingHeaded: 'no Chromium' }), false), '');
});

const analysis: HarAnalysis = { origins: [['shop.example.com', 'https://shop.example.com'], ['cdn.example.net', 'https://cdn.example.net']], requests: 12, hosts: [['shop.example.com', 10], ['cdn.example.net', 2]], uploads: [], explicitTransactions: true, source: 'validation', flowId: 'flows/shop.ts#default', flowName: 'Shop', inputs: [{ name: 'pw', source: 'secret' }, { name: 'user', source: 'data', file: 'users.csv' }], recordedThinkTime: false };

test("a save's defaults are the wizard's for a validation", () => {
  const wizard: HarOptions = { name: 'Shop (HTTP)', hosts: null, ignoreErrors: true, addIndex: false, idleSeconds: 4, delay: { mode: 'none' }, thinkVariables: null, uploads: 'saveFiles', correlation: { noRules: false, generic: false, skip: [], include: [], ruleFiles: ['/rules.json'] }, recordedOrigin: 'https://shop.example.com', baseUrl: 'https://shop.example.com', includeSecHeaders: true, separatePreflights: false, recordIds: true };
  assert.deepEqual(harDefaults(analysis, ['/rules.json']), wizard);
  assert.deepEqual(harOptions(analysis, {}, ['/rules.json']), wizard);
  assert.deepEqual(harDefaults({ ...analysis, recordedThinkTime: true }, []).delay, { mode: 'asRecorded', percent: 50 });
});

test('the options the chat sets are checked as the wizard checks them', () => {
  const cdn = harOptions(analysis, { hosts: ['cdn.example.net'] }, []);
  assert.deepEqual([cdn.hosts, cdn.baseUrl, cdn.recordedOrigin], [['cdn.example.net'], 'https://cdn.example.net', 'https://cdn.example.net']);
  assert.equal(harOptions(analysis, { hosts: ['cdn.example.net', 'shop.example.com'] }, []).hosts, null);
  assert.throws(() => harOptions(analysis, { hosts: ['evil.example'] }, []), /Not a host of the validation: `evil.example`/);
  const custom = harOptions(analysis, { baseUrl: 'https://staging.example.com' }, []);
  assert.deepEqual([custom.baseUrl, custom.recordedOrigin], ['https://staging.example.com', 'https://shop.example.com']);
  assert.throws(() => harOptions(analysis, { baseUrl: 'https://u:p@x.example' }, []), /without credentials/);
  assert.deepEqual([harOptions(analysis, { baseUrl: '' }, []).baseUrl, harOptions(analysis, { baseUrl: '' }, []).recordedOrigin], [undefined, undefined]);
  assert.throws(() => harOptions(analysis, { delay: { mode: 'asRecorded' } }, []), /ran without think time/);
  assert.deepEqual(harOptions(analysis, { delay: { mode: 'random', minMs: 100 } }, []).delay, { mode: 'random', minMs: 100, maxMs: 25000 });
  assert.throws(() => harOptions(analysis, { delay: { mode: 'fixed', seconds: 1 } }, []), /Unknown parameter `seconds`/);
  assert.throws(() => harOptions(analysis, { delay: { mode: 'random', minMs: 9, maxMs: 1 } }, []), /minMs/);
  assert.throws(() => harOptions(analysis, { idleSeconds: 0 }, []), /idleSeconds/);
  assert.equal(harOptions(analysis, { addIndex: true, uploads: 'referenceOnly' }, []).uploads, 'referenceOnly');
});

const proposal = (id: string, fields: Partial<CorrelationProposal> = {}): CorrelationProposal => ({ id, rule: id, group: 'OAuth', name: id, variable: id, value: 'value-123456', source: 0, sourceLabel: 'GET /', targets: [1, 2], targetLabels: ['POST /', 'GET /me'], generic: false, enabled: true, extract: {}, ...fields });
const proposals = [
  proposal('input-secret:pw', { group: 'Input data', input: 'secret', value: SECRET, extract: null }),
  proposal('input-data:1:user', { group: 'Input data', input: 'data', value: 'alice'.repeat(20), extract: null }),
  proposal('csrf'),
  proposal('generic:1', { generic: true, enabled: false, group: 'Generic' }),
];

test('correlation ids switch proposals; a secret stays applied', () => {
  const none = correlationFor(proposals, undefined, ['/r.json']);
  assert.deepEqual(none, { noRules: false, generic: false, skip: [], include: [], ruleFiles: ['/r.json'] });
  assert.deepEqual(appliedCounts(proposals, none), { inputs: 2, correlations: 1 });
  const chosen = correlationFor(proposals, { skip: ['csrf', 'input-data:1:user'], include: ['generic:1'] }, []);
  assert.deepEqual([chosen.skip, chosen.include], [['input-data:1:user', 'csrf'], ['generic:1']]);
  assert.deepEqual(appliedCounts(proposals, chosen), { inputs: 1, correlations: 1 });
  // Without the rules only what is included is correlated; the secret still is.
  const bare = correlationFor(proposals, { noRules: true, include: ['csrf'] }, []);
  assert.deepEqual([bare.include, appliedCounts(proposals, bare)], [['csrf'], { inputs: 2, correlations: 1 }]);
  assert.throws(() => correlationFor(proposals, { skip: ['input-secret:pw'] }, []), /is a secret/);
  assert.throws(() => correlationFor(proposals, { include: ['nope'] }, []), /No proposal `nope`/);
  assert.throws(() => correlationFor(proposals, { skip: ['csrf'], include: ['csrf'] }, []), /both/);
});

/** Studio's side of a save, in memory: what it was asked for, and the HAR's life. */
function studio(state = run([request({}), request({ requestId: 'r2', requestBody: `pw=${SECRET}` }), secret]), fail = '') {
  const calls: { har?: unknown[]; imported?: HarOptions; flowId?: string; discarded: string[]; saved: number; shown: string[] } = { discarded: [], saved: 0, shown: [] };
  const deps: SaveDeps = {
    state, busy: '', root: '/p', manifest: '/p/breaktest.config.ts', flows: outline.filter((n) => n.kind === 'flow').map((n) => n.detail),
    api: {
      harAnalyze: async () => analysis,
      ruleFiles: async () => [],
      // As if the token of a secret were its value: the reply still leaves it out.
      harCorrelations: async () => proposals,
      harImportProject: async (_har, _manifest, flow, options) => {
        if (fail) throw new Error(fail);
        calls.imported = options; calls.flowId = flow;
        return { path: `/p/flows/${flow}.ts`, flow, requests: 11, transactions: 3, notes: [`added as flow \`${flow}\` (flows/${flow}.ts), imported in breaktest.config.ts; Validate runs it once; add it to a test to run it under load`] };
      },
      validationHarDiscard: async (har) => { calls.discarded.push(har); },
    },
    // App.svelte's writeValidationHar: the one place the inputs go.
    writeHar: async (flow) => { calls.har = exportEvents(state.samples, state.inputs, flow); return '/tmp/validation-shop.har'; },
    save: async () => { calls.saved++; return true; },
    show: async (file) => { calls.shown.push(file); return 'flows/shop-http.ts#default'; },
  };
  return { deps, calls };
}

test('a preview changes nothing and its reply holds no secret', async () => {
  const { deps, calls } = studio();
  const reply = await saveHttp({ preview: true }, deps);
  const text = JSON.stringify(reply);
  assert.ok(JSON.stringify(calls.har).includes(SECRET), 'the converter gets the secret');
  assert.ok(!text.includes(SECRET), text);
  assert.ok(!text.includes('"inputs":[{"type"'), 'no input event');
  assert.equal(calls.imported, undefined);
  assert.equal(calls.saved, 0);
  assert.deepEqual(calls.discarded, ['/tmp/validation-shop.har']);
  assert.equal(reply.flowId, 'shop-http');
  const shown = reply.proposals as Record<string, unknown>[];
  assert.ok(!('value' in shown[0]) && shown[0].input === 'secret');
  assert.equal((shown[1].value as string).length, 41, 'long values are cut');
  assert.equal(shown[2].targets, 2);
  assert.deepEqual((reply.analysis as Record<string, unknown>).inputs, [{ name: 'pw', source: 'secret' }, { name: 'user', source: 'data', file: 'users.csv' }]);
  assert.deepEqual(reply.applied, { inputs: 2, correlations: 1 });
});

test("the actions' module reads no validation's inputs: only the analysis' input names", () => {
  const source = readFileSync(new URL('../src/lib/agent-actions.ts', import.meta.url), 'utf8');
  const uses = source.split('\n').filter((line) => /\.inputs\b/.test(line) && !line.trimStart().startsWith('//'));
  assert.ok(uses.length > 0 && uses.every((line) => /analysis\.inputs\b/.test(line) && !/state\.inputs/.test(line)), uses.join('\n'));
});

test('a save imports with the options asked for, shows the flow, and says what it added', async () => {
  const { deps, calls } = studio();
  const reply = await saveHttp({ flowId: 'shop-http', options: { hosts: ['shop.example.com'], correlation: { skip: ['csrf'] } } }, deps);
  assert.equal(calls.saved, 1);
  assert.equal(calls.flowId, 'shop-http');
  assert.deepEqual(calls.imported?.hosts, ['shop.example.com']);
  assert.deepEqual(calls.imported?.correlation?.skip, ['csrf']);
  assert.deepEqual(calls.shown, ['/p/flows/shop-http.ts']);
  assert.deepEqual(reply, { flow: 'flows/shop-http.ts#default', flowId: 'shop-http', file: 'flows/shop-http.ts', requests: 11, transactions: 3, notes: reply.notes, applied: { inputs: 2, correlations: 0 } });
  assert.ok(!JSON.stringify(reply).includes(SECRET));
  assert.deepEqual(calls.discarded, ['/tmp/validation-shop.har']);
});

test('the HAR goes also when the import fails, and the error is what Studio says', async () => {
  const { deps, calls } = studio(undefined, 'flows/shop-http.ts already exists');
  await assert.rejects(saveHttp({}, deps), /already exists/);
  assert.deepEqual(calls.discarded, ['/tmp/validation-shop.har']);
  await assert.rejects(saveHttp({ flowId: 'shop' }, deps), /has a flow `shop` already/);
  await assert.rejects(saveHttp({ flowId: '-x' }, deps), /flowId/);
});

test('what cannot be saved says why, and a validation the chat ran points to studio_validate', async () => {
  const agent = run([request({})]);
  applyAction(agent, { type: 'replace', samples: [request({})], logs: [], summary: null, running: false, phase: '', exitCode: 0 });
  await assert.rejects(saveHttp({}, studio(agent).deps), /chat's own validate tool.*studio_validate/);
  await assert.rejects(saveHttp({}, studio(emptyValidation()).deps), /Studio shows no validation/);
  const running = run([request({})]);
  await assert.rejects(saveHttp({}, studio({ ...running, running: true }).deps), /A validation is running/);
  const two = run([request({}), request({ flowId: 'flows/checkout.ts#checkout', flowName: 'Checkout' })]);
  await assert.rejects(saveHttp({}, studio(two).deps), /several browser flows: name one with `flow`: `flows\/shop.ts#default \(Shop\)`, `flows\/checkout.ts#checkout \(Checkout\)`/);
  await assert.rejects(saveHttp({ flow: 'Cart' }, studio(two).deps), /no browser flow `Cart`/);
  const { deps, calls } = studio(two);
  await saveHttp({ flow: 'Checkout', preview: true }, deps);
  assert.ok((calls.har as { flowId?: string }[]).every((e) => e.flowId === 'flows/checkout.ts#checkout'));
  const busy = studio();
  busy.deps.busy = 'The import wizard is open in Studio';
  await assert.rejects(saveHttp({}, busy.deps), /import wizard is open/);
  await assert.rejects(saveHttp({ options: { recordIds: false } }, studio().deps), /Unknown parameter `recordIds`/);
});

test('the bridge gets the 200 long frames with the most blocking time, each with its longest script', () => {
  const frames: BrowserLongFrameEvent[] = Array.from({ length: 300 }, (_, i) => ({
    type: 'browserLongFrame', transactionId: 't', page: '/', startMs: i, durationMs: 100 + i, blockingMs: (i * 7) % 300,
    scripts: [{ function: `f${i}`, durationMs: 90 }, { function: 'other', durationMs: 5 }],
  }));
  const stats: Record<string, BrowserStatsEvent> = {
    t: { type: 'browserStats', transactionId: 't', cpu: { taskMs: 1, scriptMs: 1, layoutMs: 0, styleMs: 0 }, layouts: 0, styleRecalcs: 0, pages: [
      { page: '/', nodes: 1, listeners: 1, documents: 1, frames: 1, heapUsed: 1, heapTotal: 2 }, { page: '/b', nodes: 1, listeners: 1, documents: 1, frames: 1, heapUsed: 1, heapTotal: 2 },
    ] },
  };
  const sent = bridgePageStats(stats, frames);
  assert.equal(sent.longFrames.length, BRIDGE_LONG_FRAMES);
  // The 100 least blocking frames are gone (blocking is (i * 7) % 300, a permutation of 0..299).
  assert.ok(sent.longFrames.every((f) => f.blockingMs >= 100));
  assert.deepEqual(sent.longFrames.map((f) => f.startMs), [...sent.longFrames.map((f) => f.startMs)].sort((a, b) => a - b));
  assert.ok(sent.longFrames.every((f) => f.scripts?.length === 1 && f.scripts[0].function === `f${f.startMs}`));
  assert.equal(frames[0].scripts?.length, 2, 'the validation itself is not changed');
  assert.equal(sent.stats.length, 1);
  assert.equal(sent.stats[0].pages.length, 1);
  assert.deepEqual(bridgePageStats({}, []), { stats: [], longFrames: [] });
});
