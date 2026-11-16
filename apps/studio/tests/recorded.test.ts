import { test } from 'node:test';
import assert from 'node:assert/strict';
import { parse } from 'yaml';
import { changes, collapse, diffLines, diffRecording, dropRecId, normalHeaders, prettyBody, prettyMarkup, recIds, sideBySide, splitHead, unified, volatileHeader, type Recorded } from '../src/lib/recorded.ts';
import { canDuplicate, duplicateNode, removeNode } from '../src/lib/plan-edit.ts';

const ops = (a: string[], b: string[], max?: number) => diffLines(a, b, max).map((line) => `${line.op === 'same' ? ' ' : line.op === 'removed' ? '-' : '+'}${line.text}`);

test('a line diff keeps what both sides share and marks the rest', () => {
  assert.deepEqual(ops(['a', 'b', 'c'], ['a', 'b', 'c']), [' a', ' b', ' c']);
  assert.deepEqual(ops(['a', 'b', 'c'], ['a', 'x', 'c']), [' a', '-b', '+x', ' c']);
  assert.deepEqual(ops(['a', 'b', 'c', 'd'], ['a', 'c', 'd', 'e']), [' a', '-b', ' c', ' d', '+e']);
  assert.deepEqual(ops([], ['a']), ['+a']);
  assert.deepEqual(ops(['a'], []), ['-a']);
  assert.deepEqual(ops([], []), []);
  // The shortest script: one line moved is one removal and one addition.
  assert.deepEqual(ops(['1', '2', '3', '4', '5'], ['2', '3', '4', '5', '1']), ['-1', ' 2', ' 3', ' 4', ' 5', '+1']);
  // Applying the script to the left gives the right, whatever the input.
  const left = Array.from({ length: 300 }, (_, i) => `line ${i % 7 === 0 ? 'x' : i}`), right = left.filter((_, i) => i % 5 !== 0).concat(['tail']).map((l, i) => (i % 11 === 0 ? `${l}!` : l));
  const script = diffLines(left, right);
  assert.deepEqual(script.filter((l) => l.op !== 'added').map((l) => l.text), left);
  assert.deepEqual(script.filter((l) => l.op !== 'removed').map((l) => l.text), right);
});

test('past its limit a diff shows the middle as replaced, and is still right', () => {
  const left = Array.from({ length: 50 }, (_, i) => `a${i}`), right = Array.from({ length: 50 }, (_, i) => `b${i}`);
  const script = diffLines(['same', ...left, 'end'], ['same', ...right, 'end'], 10);
  assert.equal(script[0].op, 'same'); assert.equal(script.at(-1)!.op, 'same');
  assert.equal(changes(script), 100);
  assert.deepEqual(script.filter((l) => l.op !== 'added').map((l) => l.text), ['same', ...left, 'end']);
});

test('rows pair removed lines with the lines that replace them, and long unchanged runs fold', () => {
  const script = diffLines(['a', 'b', 'c', 'd'], ['a', 'x', 'y', 'z', 'd']);
  assert.deepEqual(sideBySide(script), [
    { kind: 'same', left: 'a', right: 'a', leftNo: 1, rightNo: 1 },
    { kind: 'changed', left: 'b', right: 'x', leftNo: 2, rightNo: 2 },
    { kind: 'changed', left: 'c', right: 'y', leftNo: 3, rightNo: 3 },
    { kind: 'added', right: 'z', rightNo: 4 },
    { kind: 'same', left: 'd', right: 'd', leftNo: 4, rightNo: 5 },
  ]);
  assert.deepEqual(unified(script).map((r) => r.kind), ['same', 'removed', 'removed', 'added', 'added', 'added', 'same']);
  const many = Array.from({ length: 20 }, (_, i) => String(i));
  const rows = collapse(sideBySide(diffLines([...many, 'old', ...many], [...many, 'new', ...many])), 2);
  assert.deepEqual(rows.map((r) => (r.kind === 'skip' ? `skip ${r.skipped}` : r.kind)), ['skip 18', 'same', 'same', 'changed', 'same', 'same', 'skip 18']);
  // A short unchanged run is not worth folding.
  assert.equal(collapse(sideBySide(diffLines(['a', 'b', 'c'], ['a', 'b', 'c']))).length, 1);
  assert.equal(collapse(sideBySide(diffLines(['x', 'a', 'b', 'c', 'y'], ['z', 'a', 'b', 'c', 'w'])), 2).length, 5);
});

test('bodies are laid out by type so that equal content gives equal lines', () => {
  assert.deepEqual(prettyBody('{"b":1,"a":{"d":[2,{"z":1,"y":2}],"c":null}}', 'application/json'), { format: 'json', text: '{\n  "a": {\n    "c": null,\n    "d": [\n      2,\n      {\n        "y": 2,\n        "z": 1\n      }\n    ]\n  },\n  "b": 1\n}' });
  assert.equal(prettyBody('{"a":1}', 'application/problem+json; charset=utf-8').format, 'json');
  // Not JSON after all: left as it is.
  assert.deepEqual(prettyBody('{"a":', 'application/json'), { format: 'text', text: '{"a":' });
  assert.equal(prettyBody('<?xml version="1.0"?><order id="7"><item>shoe</item><empty/><note>a &amp; b</note></order>', 'application/xml').text,
    '<?xml version="1.0"?>\n<order id="7">\n  <item>\n    shoe\n  </item>\n  <empty/>\n  <note>\n    a &amp; b\n  </note>\n</order>');
  assert.equal(prettyMarkup('<html><head><meta charset="utf-8"><script>if (a<b) { x() }</script></head><body><p>Hi <b>you</b></p><br><!-- c --></body></html>'),
    '<html>\n  <head>\n    <meta charset="utf-8">\n    <script>if (a<b) { x() }</script>\n  </head>\n  <body>\n    <p>\n      Hi\n      <b>\n        you\n      </b>\n    </p>\n    <br>\n    <!-- c -->\n  </body>\n</html>');
  assert.equal(prettyBody('<!doctype html><html></html>', '').format, 'markup');
  assert.equal(prettyBody('a=1&b=hello+world', 'application/x-www-form-urlencoded').text, 'a = 1\nb = hello world');
  assert.deepEqual(prettyBody('plain <text>', 'text/plain'), { format: 'text', text: 'plain <text>' });
});

test('heads are split and headers made comparable', () => {
  assert.deepEqual(splitHead('HTTP/1.1 200 OK\r\ncontent-type: text/html\r\nx-a: 1\r\n\r\n'), { first: 'HTTP/1.1 200 OK', headers: ['content-type: text/html', 'x-a: 1'] });
  assert.deepEqual(splitHead(':status: 200\ncontent-type: a/b\n'), { first: '', headers: [':status: 200', 'content-type: a/b'] });
  assert.deepEqual(splitHead(null), { first: '', headers: [] });
  assert.deepEqual(normalHeaders(['Set-Cookie: b=2', 'Content-Type:  text/html ', ':status: 200', 'Set-Cookie: a=1', 'X-Empty:']), ['content-type: text/html', 'set-cookie: b=2', 'set-cookie: a=1', 'x-empty: ']);
  assert.equal(volatileHeader('date: Tue, 10 Nov 2026 10:00:00 GMT'), true);
  assert.equal(volatileHeader('content-type: text/html'), false);
});

const recording = (fields: Partial<Recorded['response']> = {}): Recorded => ({
  version: 1, id: 'k1f3', request: { method: 'GET', url: 'https://shop.example.com/api/home', headers: ['Accept: application/json'], body: null },
  response: { status: 200, statusText: 'OK', headers: ['Content-Type: application/json', 'Date: Tue, 10 Nov 2026 10:00:00 GMT', 'X-Shop: 1'], body: { mimeType: 'application/json', size: 30, text: '{"user":"anna","items":[1,2]}' }, ...fields },
});
const head = (status: string, ...lines: string[]) => [`HTTP/1.1 ${status}`, ...lines, '', ''].join('\r\n');

test('a run that answers as recorded has no differences that count', () => {
  const diff = diffRecording(recording(), { status: 200, responseHeaders: head('200 OK', 'x-shop: 1', 'date: Wed, 11 Nov 2026 09:00:00 GMT', 'content-type: application/json'), responseBody: '{ "items": [1, 2], "user": "anna" }', decodedBytes: 34 });
  assert.deepEqual(diff.status, { recorded: '200 OK', executed: '200', same: true });
  // The date differs, as it always does: shown, not counted.
  assert.equal(changes(diff.headers), 2);
  assert.equal(diff.differences, 0);
  // Key order and white space are not differences in JSON.
  assert.equal(diff.body.same, true);
  assert.equal(diff.body.format, 'json');
});

test('status, header and body differences are found and counted', () => {
  const diff = diffRecording(recording(), { status: 500, responseHeaders: head('500 Internal Server Error', 'content-type: application/json', 'x-shop: 2'), responseBody: '{"user":"bob","items":[1,2]}', decodedBytes: 28 });
  assert.equal(diff.status.same, false);
  assert.deepEqual(diff.headers.filter((l) => l.op !== 'same').map((l) => `${l.op} ${l.text}`), ['removed date: Tue, 10 Nov 2026 10:00:00 GMT', 'removed x-shop: 1', 'added x-shop: 2']);
  assert.deepEqual(diff.body.lines!.filter((l) => l.op !== 'same').map((l) => `${l.op} ${l.text}`), ['removed   "user": "anna"', 'added   "user": "bob"']);
  // x-shop changed: one header; the date is expected to differ.
  assert.equal(diff.differences, 1 + 1 + 2);
});

test('a JSON recording answered with an HTML error page is compared as received', () => {
  const diff = diffRecording(recording(), { status: 200, responseHeaders: head('200 OK', 'content-type: text/html'), responseBody: '<html><body>Login</body></html>' });
  assert.equal(diff.body.format, 'text');
  assert.deepEqual(diff.body.lines!.map((l) => l.op), ['removed', 'added']);
});

test('binary, missing and long bodies are handled without a line diff', () => {
  const image = recording({ headers: ['Content-Type: image/png'], body: { mimeType: 'image/png', size: 2048, binary: true } });
  const same = diffRecording(image, { status: 200, responseHeaders: head('200 OK', 'content-type: image/png'), responseBody: '�PNG��', decodedBytes: 2048 });
  assert.equal(same.body.lines, null);
  assert.equal(same.body.same, null, 'equal size and type does not prove equal bytes');
  assert.match(same.body.notes[0], /Binary body.*recorded 2\.0 KiB of image\/png, this run 2\.0 KiB of image\/png/);
  assert.equal(same.differences, 0);
  const grown = diffRecording(image, { status: 200, responseHeaders: head('200 OK', 'content-type: image/png'), responseBody: '�PNG', decodedBytes: 4096 });
  assert.equal(grown.body.same, false);
  assert.equal(grown.differences, 1);

  const omitted = diffRecording(recording({ body: { mimeType: 'text/html', size: 9_000_000, omitted: 'larger than 8 MiB' } }), { status: 200, responseHeaders: head('200 OK'), responseBody: 'x' });
  assert.equal(omitted.body.same, null);
  assert.match(omitted.body.notes[0], /not in the store: larger than 8 MiB/);

  // The run keeps 64 KiB: that much of both is compared, without laying it out.
  const long = '{"rows":[' + '1,'.repeat(60_000) + '1]}';
  const cut = diffRecording(recording({ body: { mimeType: 'application/json', size: long.length, text: long } }), { status: 200, responseHeaders: head('200 OK', 'content-type: application/json'), responseBody: long.slice(0, 65536), decodedBytes: long.length });
  assert.equal(cut.body.same, true);
  assert.equal(cut.body.format, 'text');
  assert.match(cut.body.notes[0], /keeps the first 64\.0 KiB/);

  const none = diffRecording(recording({ status: 204, statusText: '', body: null }), { status: 204, responseHeaders: head('204 No Content'), responseBody: null });
  assert.equal(none.body.same, true);
  assert.deepEqual(none.status, { recorded: '204', executed: '204', same: true });

  // Very different long texts: no line-by-line comparison, but still a difference.
  const a = Array.from({ length: 41_000 }, (_, i) => `a${i}`).join('\n');
  const huge = diffRecording(recording({ headers: ['Content-Type: text/plain'], body: { mimeType: 'text/plain', size: a.length, text: a } }), { status: 200, responseHeaders: head('200 OK', 'content-type: text/plain'), responseBody: 'b' });
  assert.equal(huge.body.lines, null);
  assert.equal(huge.body.same, false);
});

const plan = `version: 3
name: Shop
flows:
  main:
    steps:
      - transaction:
          name: Open
          steps:
            # the home page
            - request:
                path: /home
                rec: k1f3 # recorded
                assert:
                  - status: 200
            - request: {path: /api, rec: m2a7}
      - request: {path: /last}
`;

test('a duplicated request does not share its recording, and a duplicated block drops them all', () => {
  const request = { kind: 'request', path: ['flows', 'main', 'steps', '0', 'transaction', 'steps', '0', 'request'] };
  assert.equal(canDuplicate(request), true);
  assert.equal(canDuplicate({ kind: 'flow', path: ['flows', 'main'] }), false);
  const copied = duplicateNode(plan, request);
  assert.deepEqual(copied.path, ['flows', 'main', 'steps', '0', 'transaction', 'steps', '1', 'request']);
  const steps = parse(copied.text).flows.main.steps[0].transaction.steps;
  assert.deepEqual(steps.map((s: any) => s.request), [{ path: '/home', rec: 'k1f3', assert: [{ status: 200 }] }, { path: '/home', assert: [{ status: 200 }] }, { path: '/api', rec: 'm2a7' }]);
  // The original keeps its id and its comments.
  assert.match(copied.text, /# the home page\n\s+- request:\n\s+path: \/home\n\s+rec: k1f3 # recorded/);
  assert.deepEqual(recIds(copied.text), ['k1f3', 'm2a7']);

  const block = duplicateNode(plan, { kind: 'transaction', path: ['flows', 'main', 'steps', '0', 'transaction'] });
  assert.deepEqual(block.path, ['flows', 'main', 'steps', '1', 'transaction']);
  const flow = parse(block.text).flows.main.steps;
  assert.equal(flow.length, 3);
  assert.deepEqual(flow[1].transaction.steps.map((s: any) => s.request.rec), [undefined, undefined]);
  assert.deepEqual(flow[1].transaction.steps.map((s: any) => s.request.path), ['/home', '/api']);
  assert.deepEqual(recIds(block.text), ['k1f3', 'm2a7']);
  assert.throws(() => duplicateNode(plan, { kind: 'flow', path: ['flows', 'main'] }));
});

test('the recordings of a removed item are known, and shared ids can be given up', () => {
  const transaction = { kind: 'transaction', path: ['flows', 'main', 'steps', '0', 'transaction'] };
  assert.deepEqual(recIds(plan, transaction.path), ['k1f3', 'm2a7']);
  assert.deepEqual(recIds(plan, ['flows', 'main', 'steps', '0', 'transaction', 'steps', '1', 'request']), ['m2a7']);
  assert.deepEqual(recIds(plan, ['flows', 'main', 'steps', '1', 'request']), []);
  assert.deepEqual(recIds(plan, ['flows', 'main']), ['k1f3', 'm2a7']);
  assert.deepEqual(recIds(removeNode(plan, transaction)), []);

  // Pasted text: two requests with one id. The first keeps it.
  const pasted = plan.replace('{path: /last}', '{path: /last, rec: k1f3}');
  assert.deepEqual(recIds(pasted), ['k1f3', 'm2a7', 'k1f3']);
  const kept = dropRecId(pasted, 'k1f3', true);
  assert.deepEqual(recIds(kept), ['k1f3', 'm2a7']);
  assert.equal(parse(kept).flows.main.steps[1].request.rec, undefined);
  assert.deepEqual(recIds(dropRecId(pasted, 'k1f3', false)), ['m2a7']);
  // Nothing to do: the text is handed back untouched.
  assert.equal(dropRecId(plan, 'k1f3', true), plan);
  assert.equal(dropRecId(plan, 'nope', false), plan);
});

test('JSON bodies keep their numbers and repeated keys when laid out', () => {
  const recorded = (text: string): Recorded => ({ version: 1, id: 'r', request: { method: 'GET', url: 'http://x/', headers: [], body: null }, response: { status: 200, headers: ['Content-Type: application/json'], body: { size: text.length, text } } });
  const run = (text: string) => ({ status: 200, responseHeaders: 'HTTP/1.1 200 OK\ncontent-type: application/json', responseBody: text });
  // Past 2^53 a parsed number rounds: 9007199254740993 would read as 9007199254740992.
  const big = diffRecording(recorded('{"id":9007199254740993}'), run('{"id":9007199254740992}'));
  assert.equal(big.body.same, false);
  assert.ok(big.body.lines!.some((line) => line.op === 'removed' && line.text.includes('9007199254740993')));
  // A repeated key is kept, in its order, after sorting.
  assert.equal(prettyBody('{"b":1,"a":1,"a":2}', 'application/json').text, '{\n  "a": 1,\n  "a": 2,\n  "b": 1\n}');
  assert.equal(diffRecording(recorded('{"a":1,"a":2}'), run('{"a":2}')).body.same, false);
  // The same content in another layout and key order is the same.
  assert.equal(diffRecording(recorded('{"b": [1, 2], "a": {"y": "\\u0041", "x": 1}}'), run('{\n  "a":{"x":1,"y":"A"},\n  "b":[1,2]\n}')).body.same, true);
  assert.equal(diffRecording(recorded('{"id":9007199254740993}'), run(' {"id": 9007199254740993} ')).body.same, true);
  // Laid out as JSON.stringify(value, null, 2) does with sorted keys.
  const sample = '{"z":[true,null,{"q":-1.5e3,"p":"\\"x\\""}],"e":{},"f":[],"a":"é"}';
  assert.equal(prettyBody(sample, 'application/json').text, JSON.stringify({ a: 'é', e: {}, f: [], z: [true, null, { p: '"x"', q: -1500 }] }, null, 2).replace('-1500', '-1.5e3'));
  // Text that is not JSON stays as it is.
  for (const bad of ['{"a":1,}', '{a:1}', '[1 2]', '{"a":01}', '"\u0001"', '{"a":1} x']) assert.equal(prettyBody(bad, 'application/json').format, 'text', bad);
});

test('removing a rec id keeps flow mappings as they were written', () => {
  const text = 'flows:\n  main:\n    steps:\n      - request: {path: /a, rec: r1}\n      - request: {path: /b, rec: r1}\n      - think: {min: 1s, max: 2s}\n';
  assert.equal(dropRecId(text, 'r1', true), 'flows:\n  main:\n    steps:\n      - request: {path: /a, rec: r1}\n      - request: {path: /b}\n      - think: {min: 1s, max: 2s}\n');
});

test('a duplicated step keeps flow mappings as they were written', () => {
  const text = 'flows:\n  main:\n    steps:\n      - request: {path: /a, rec: r1}\n      - think: {min: 1s, max: 2s}\n';
  const copied = duplicateNode(text, { kind: 'request', path: ['flows', 'main', 'steps', '0', 'request'] });
  assert.equal(copied.text, 'flows:\n  main:\n    steps:\n      - request: {path: /a, rec: r1}\n      - request: {path: /a}\n      - think: {min: 1s, max: 2s}\n');
});
