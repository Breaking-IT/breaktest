import { test } from 'node:test';
import assert from 'node:assert/strict';
import { compareDocuments, compareTitle, NOT_CAPTURED, responseDiffPercent, type RunMessage } from '../src/lib/compare-document.ts';
import { collapse, sideBySide, unified, type Recorded } from '../src/lib/recorded.ts';

const recording = (request: Partial<Recorded['request']> = {}, response: Partial<Recorded['response']> = {}): Recorded => ({
  version: 1, id: 'k1f3', startedAt: '2026-09-23T10:21:00.000Z',
  request: { method: 'POST', url: 'https://shop.example.com/api/login?next=%2Fhome&lang=en', httpVersion: 'HTTP/2', headers: [':authority: shop.example.com', 'Content-Type: application/json', 'Accept: */*'], body: { mimeType: 'application/json', size: 35, text: '{"user":"anna","password":"secret"}' }, ...request },
  response: { status: 200, statusText: 'OK', headers: ['Content-Type: application/json', 'Date: Tue, 10 Nov 2026 10:00:00 GMT', 'X-Shop: 1'], body: { mimeType: 'application/json', size: 30, text: '{"user":"anna","items":[1,2]}' }, ...response },
});
const head = (status: string, ...lines: string[]) => [`HTTP/1.1 ${status}`, ...lines, '', ''].join('\r\n');
const run = (fields: Partial<RunMessage> = {}): RunMessage => ({
  method: 'POST', url: 'http://localhost:8080/api/login?lang=en&next=%2Fhome',
  requestHeaders: 'POST /api/login?lang=en&next=%2Fhome HTTP/1.1\r\nhost: localhost:8080\r\naccept: */*\r\ncontent-type: application/json\r\n\r\n',
  requestBody: '{ "password": "secret", "user": "anna" }', requestBodySize: 40,
  status: 200, responseHeaders: head('200 OK', 'x-shop: 1', 'date: Tue, 10 Nov 2026 10:00:00 GMT', 'content-type: application/json'), responseBody: '{ "items": [1, 2], "user": "anna" }', responseStats: { decodedBytes: 34 },
  ...fields,
});
const changed = (c: ReturnType<typeof compareDocuments>) => c.lines.filter((l) => l.op !== 'same').map((l) => `${l.op === 'removed' ? '-' : '+'}${l.text}`);

test('the response is one document: status, sorted lowercase headers, an empty line, the formatted body', () => {
  const { left, right } = compareDocuments(recording(), run({ responseHeaders: head('200 OK', 'x-shop: 1', 'date: Wed, 11 Nov 2026 09:00:00 GMT', 'content-type: application/json') }), 'response');
  assert.deepEqual(left, [
    'HTTP 200', 'content-type: application/json', 'date: Tue, 10 Nov 2026 10:00:00 GMT', 'x-shop: 1', '',
    '{', '  "items": [', '    1,', '    2', '  ],', '  "user": "anna"', '}',
  ]);
  assert.deepEqual(right.slice(0, 5), ['HTTP 200', 'content-type: application/json', 'date: Wed, 11 Nov 2026 09:00:00 GMT', 'x-shop: 1', '']);
  assert.deepEqual(right.slice(5), left.slice(5), 'key order and white space are not differences');
});

test('the request is one document: request line without host, sorted lowercase headers, body', () => {
  const { left, right, volatile } = compareDocuments(recording(), run(), 'request');
  // The query parameters are in name order; `:authority` of HTTP/2 becomes `host`.
  assert.deepEqual(left.slice(0, 5), ['POST /api/login?lang=en&next=%2Fhome', 'accept: */*', 'content-type: application/json', 'host: shop.example.com', '']);
  assert.deepEqual(right.slice(0, 5), ['POST /api/login?lang=en&next=%2Fhome', 'accept: */*', 'content-type: application/json', 'host: localhost:8080', '']);
  assert.deepEqual(right.slice(5), left.slice(5));
  // Only the host differs, as it does with another base URL: dimmed.
  assert.deepEqual([...volatile].filter((line) => line.startsWith('host')).sort(), ['host: localhost:8080', 'host: shop.example.com']);
});

test('equal documents give no differences; header order alone gives none either', () => {
  const same = compareDocuments(recording({ headers: ['Accept: */*'], url: 'https://a/x', body: null }), run({ url: 'http://b/x', requestHeaders: 'POST /x HTTP/1.1\r\nACCEPT: */*\r\n', requestBody: null }), 'request');
  assert.deepEqual(changed(same), []);
  const reordered = compareDocuments(recording(), run({ responseHeaders: head('200 OK', 'x-shop: 1', 'content-type: application/json', 'date: Tue, 10 Nov 2026 10:00:00 GMT') }), 'response');
  assert.deepEqual(changed(reordered), []);
  assert.ok(reordered.lines.every((l) => l.op === 'same'));
});

test('a changed header value and a changed JSON field are one changed line each', () => {
  const header = compareDocuments(recording(), run({ responseHeaders: head('200 OK', 'content-type: application/json', 'date: Tue, 10 Nov 2026 10:00:00 GMT', 'x-shop: 2') }), 'response');
  assert.deepEqual(changed(header), ['-x-shop: 1', '+x-shop: 2']);
  const field = compareDocuments(recording(), run({ responseBody: '{"user":"bob","items":[1,2]}' }), 'response');
  assert.deepEqual(changed(field), ['-  "user": "anna"', '+  "user": "bob"']);
  const status = compareDocuments(recording(), run({ status: 500 }), 'response');
  assert.deepEqual(changed(status), ['-HTTP 200', '+HTTP 500']);
  const rows = sideBySide(header.lines).filter((r) => r.kind !== 'same');
  assert.deepEqual(rows.map((r) => [r.kind, r.left, r.right]), [['changed', 'x-shop: 1', 'x-shop: 2']]);
  // The date is expected to change: marked to be dimmed, still shown.
  assert.equal(header.volatile.has('date: Tue, 10 Nov 2026 10:00:00 GMT'), true);
  assert.equal(header.volatile.has('x-shop: 1'), false);
});

test('a body the run did not keep reads as one line on both sides, not as a removal', () => {
  const discarded = compareDocuments(recording(), run({ responseBody: null, responseStats: { decodedBytes: 34 } }), 'response');
  assert.equal(discarded.left.at(-1), NOT_CAPTURED);
  assert.equal(discarded.right.at(-1), NOT_CAPTURED);
  assert.deepEqual(changed(discarded), []);
  // Size unknown, but the recording had a body.
  assert.equal(compareDocuments(recording(), run({ responseBody: null, responseStats: null }), 'response').right.at(-1), NOT_CAPTURED);
  // Not stored with the recording.
  assert.equal(compareDocuments(recording({}, { body: { size: 9_000_000, omitted: 'larger than 8 MiB' } }), run(), 'response').left.at(-1), NOT_CAPTURED);
  // An empty body on both sides ends with the empty line.
  const none = compareDocuments(recording({}, { status: 204, headers: [], body: null }), run({ status: 204, responseHeaders: head('204 No Content'), responseBody: null, responseStats: { decodedBytes: 0 } }), 'response');
  assert.deepEqual(none.left, ['HTTP 204', '']);
  assert.deepEqual(changed(none), []);
});

test('binary bodies are compared by size and type', () => {
  const image = recording({}, { headers: ['Content-Type: image/png'], body: { mimeType: 'image/png', size: 2048, binary: true } });
  const same = compareDocuments(image, run({ responseHeaders: head('200 OK', 'content-type: image/png'), responseBody: '�PNG', responseStats: { decodedBytes: 2048 } }), 'response');
  assert.equal(same.left.at(-1), '(binary body, 2.0 KiB, image/png)');
  assert.deepEqual(changed(same), []);
  const grown = compareDocuments(image, run({ responseHeaders: head('200 OK', 'content-type: image/png'), responseBody: '�PNG', responseStats: { decodedBytes: 4096 } }), 'response');
  assert.deepEqual(changed(grown), ['-(binary body, 2.0 KiB, image/png)', '+(binary body, 4.0 KiB, image/png)']);
  const upload = compareDocuments(recording({ headers: ['Content-Type: application/octet-stream'], body: { mimeType: 'application/octet-stream', size: 6, binary: true } }), run({ requestHeaders: 'content-type: application/octet-stream', requestBody: null, requestBodyBase64: 'AAECAwQFBgc=', requestBodySize: undefined }), 'request');
  assert.equal(upload.right.at(-1), '(binary body, 8 B, application/octet-stream)');
});

test('a body of another type than the recorded one is compared as received; a long one by its first 64 KiB', () => {
  const html = compareDocuments(recording(), run({ responseHeaders: head('200 OK', 'content-type: text/html'), responseBody: '<html><body>Login</body></html>' }), 'response');
  assert.ok(changed(html).some((line) => line === '+<html><body>Login</body></html>'));
  const long = '{"rows":[' + '1,'.repeat(60_000) + '1]}';
  const cut = compareDocuments(recording({}, { body: { mimeType: 'application/json', size: long.length, text: long } }), run({ responseBody: long.slice(0, 65536), responseStats: { decodedBytes: long.length } }), 'response');
  assert.deepEqual(changed(cut).filter((line) => !line.startsWith('+content') && !line.startsWith('-content')).slice(2), []);
  assert.equal(cut.left.at(-1), cut.right.at(-1));
});

test('a complete validation body still compares changes after 64 KiB', () => {
  const prefix = 'x'.repeat(70_000);
  const baseline = recording({}, { headers: ['Content-Type: text/plain'], body: { size: prefix.length + 4, text: prefix + '\nold' } });
  const sample = run({ responseHeaders: head('200 OK', 'content-type: text/plain'), responseBody: prefix + '\nnew',
    responseBodyTruncated: false, responseStats: { decodedBytes: prefix.length + 4 } });
  assert.ok(changed(compareDocuments(baseline, sample, 'response')).includes('+new'));
  assert.ok(responseDiffPercent(baseline, sample)! > 0);
});

test('the request line and the body of another request differ', () => {
  const other = compareDocuments(recording(), run({ method: 'PUT', url: 'https://shop.example.com/api/signin?next=%2Fhome&lang=de', requestBody: '{"user":"bob","password":"secret"}' }), 'request');
  const lines = changed(other);
  assert.ok(lines.includes('-POST /api/login?lang=en&next=%2Fhome') && lines.includes('+PUT /api/signin?lang=de&next=%2Fhome'));
  assert.ok(lines.includes('-  "user": "anna"') && lines.includes('+  "user": "bob"'));
  // The method and target come from the head when the sample does not carry them.
  const fromHead = compareDocuments(recording({ method: 'GET', url: 'https://shop.example.com/api/home', body: null, headers: ['Host: shop.example.com'] }), run({ method: null, url: null, requestHeaders: ':method: GET\n:scheme: https\n:authority: shop.example.com\n:path: /api/home\n', requestBody: null, requestBodySize: null }), 'request');
  assert.deepEqual(changed(fromHead), []);
});

test('unified and side by side rows follow the diff; long unchanged stretches fold', () => {
  const c = compareDocuments(recording(), run({ responseBody: '{"user":"bob","items":[1,2]}' }), 'response');
  const split = sideBySide(c.lines), one = unified(c.lines);
  assert.equal(split.length, c.lines.filter((l) => l.op !== 'removed').length);
  const pair = split.filter((r) => r.kind === 'changed');
  assert.deepEqual(pair.map((r) => [r.left, r.right]), [['  "user": "anna"', '  "user": "bob"']]);
  assert.equal(pair[0].leftNo, pair[0].rightNo);
  assert.deepEqual(one.filter((r) => r.kind !== 'same').map((r) => [r.kind, r.kind === 'removed' ? r.left : r.right]), [['removed', '  "user": "anna"'], ['added', '  "user": "bob"']]);
  assert.equal(one.length, c.lines.length);
  // Unchanged lines far from the change fold: three stay before it, the closing brace after.
  const folded = collapse(split);
  assert.deepEqual(folded.map((r) => r.kind), ['skip', 'same', 'same', 'same', 'changed', 'same']);
  assert.equal(compareTitle('response'), 'Response · recorded ↔ this run');
  assert.match(compareTitle('request', '2026-09-23T10:21:00.000Z'), /^Request · recorded 2[34] Sep \d\d:\d\d ↔ this run$/);
  assert.equal(compareTitle('request', 'junk'), 'Request · recorded ↔ this run');
});

test('two documents of about 2,000 lines are compared in a few milliseconds', () => {
  const rows = (n: number, tweak: (i: number) => string) => JSON.stringify({ items: Array.from({ length: n }, (_, i) => ({ id: i, name: tweak(i) })) });
  const big = (text: string): Recorded['response'] => ({ status: 200, headers: ['Content-Type: application/json'], body: { mimeType: 'application/json', size: text.length, text } });
  const measure = (a: string, b: string) => {
    const recorded = recording({}, big(a));
    const message = run({ responseHeaders: head('200 OK', 'content-type: application/json'), responseBody: b, responseStats: { decodedBytes: b.length } });
    compareDocuments(recorded, message, 'response');
    const times: number[] = [];
    let result = compareDocuments(recorded, message, 'response');
    for (let i = 0; i < 5; i++) { const t = performance.now(); result = compareDocuments(recorded, message, 'response'); times.push(performance.now() - t); }
    return { ms: Math.min(...times), lines: result.left.length, changes: changed(result).length };
  };
  // 520 items are 2,000+ lines when laid out. A few scattered changes, as a run usually has.
  const few = measure(rows(520, (i) => `n${i}`), rows(520, (i) => (i % 97 === 0 ? `x${i}` : `n${i}`)));
  assert.ok(few.lines > 1900, `${few.lines} lines`);
  assert.equal(few.changes, 2 * 6);
  assert.ok(few.ms < 50, `${few.ms.toFixed(1)} ms`);
  // The worst case for the line diff: every line differs.
  const all = measure(rows(520, (i) => `n${i}`), rows(520, (i) => `m${i}`));
  assert.ok(all.ms < 250, `${all.ms.toFixed(1)} ms for ${all.lines} lines that all differ`);
  console.log(`# diff of ${few.lines} lines: ${few.ms.toFixed(1)} ms (a few changes), ${all.ms.toFixed(1)} ms (every item differs)`);
});

test('response diff percentage counts normalized lines and distinguishes unavailable bodies', async () => {
  const {responseDiffPercent} = await import('../src/lib/compare-document.ts');
  const rec = recording({}, {headers: [], body: {text: 'first\nsecond', size: 12}});
  const actual = run({responseHeaders: '', responseBody: 'first\nsecond', responseStats: null});
  assert.equal(responseDiffPercent(rec, actual), 0);
  assert.ok(Math.abs(responseDiffPercent(rec, {...actual, responseBody:'first\nnew'})! - 100 / 3) < 0.00001);
  assert.equal(responseDiffPercent(rec, {...actual, status: 404, responseBody:'third\nfourth'}), 100);
  assert.equal(responseDiffPercent(rec, {...actual, responseBody:null}), null);
  assert.equal(responseDiffPercent(recording({}, {body:{size:100,binary:true}}), actual), null);
});
