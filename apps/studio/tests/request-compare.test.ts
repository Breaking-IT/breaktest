import { test } from 'node:test';
import assert from 'node:assert/strict';
import { diffHeaders, parseSentHead, withHost } from '../src/lib/header-diff.ts';
import { diffRequest } from '../src/lib/request-compare.ts';
import { diffRecording, type Recorded } from '../src/lib/recorded.ts';

const rows = (diff: ReturnType<typeof diffHeaders>) => diff.rows.map((row) => `${row.state} ${row.key}${row.reordered ? ' (reordered)' : ''}`);

test('a head of HTTP/1.1 starts with the request line; of HTTP/2 with pseudo headers', () => {
  const one = parseSentHead('POST /api/login?next=%2F HTTP/1.1\r\nHost: shop.example\r\nContent-Type: application/json\r\n\r\n');
  assert.deepEqual([one.method, one.target, one.version], ['POST', '/api/login?next=%2F', 'HTTP/1.1']);
  assert.deepEqual(one.headers, ['Host: shop.example', 'Content-Type: application/json']);
  const two = parseSentHead(':method: GET\n:scheme: https\n:authority: shop.example\n:path: /api/home\naccept: */*\n');
  assert.deepEqual([two.method, two.target, two.authority, two.scheme], ['GET', '/api/home', 'shop.example', 'https']);
  assert.deepEqual(two.headers, ['accept: */*']);
  assert.equal(two.pseudo.length, 4);
  // A head without a request line is all headers.
  assert.deepEqual(parseSentHead('accept: a/b\nx-y: 1').headers, ['accept: a/b', 'x-y: 1']);
  assert.equal(parseSentHead(null).method, null);
  assert.deepEqual(withHost(two.headers, two.authority), ['host: shop.example', 'accept: */*']);
  assert.deepEqual(withHost(['Host: a'], 'b'), ['Host: a']);
});

test('headers line up by name in any case; order alone is no difference', () => {
  const diff = diffHeaders(
    ['Accept: application/json', 'X-Api: 1', 'Cookie: a=1', 'User-Agent: Chrome', ':authority: shop'],
    ['user-agent: BreakTest', 'accept: application/json', 'x-api: 1', 'cookie: a=2', 'x-new: yes'],
  );
  assert.deepEqual(rows(diff), ['same accept', 'same x-api', 'changed cookie', 'changed user-agent', 'added x-new']);
  assert.equal(diff.rows[0].name, 'Accept', 'the recorded spelling is shown');
  assert.equal(diff.orderDiffers, true);
  // The cookie is expected to change: shown, not counted.
  assert.equal(diff.counted, 2);
  assert.deepEqual(diff.rows.find((row) => row.key === 'cookie')!.run, ['a=2']);

  const removed = diffHeaders(['Accept: a', 'Referer: x'], ['accept: a']);
  assert.deepEqual(rows(removed), ['same accept', 'removed referer']);
  assert.equal(removed.orderDiffers, false);
});

test('a repeated header is compared by its values, in any order', () => {
  const same = diffHeaders(['Accept: a', 'Accept: b'], ['accept: b', 'accept: a']);
  assert.deepEqual(rows(same), ['same accept (reordered)']);
  assert.equal(same.counted, 0);
  const fewer = diffHeaders(['X-A: 1', 'X-A: 2'], ['x-a: 1']);
  assert.deepEqual(rows(fewer), ['changed x-a']);
  assert.deepEqual(fewer.rows[0].recorded, ['1', '2']);
});

const recording = (request: Partial<Recorded['request']> = {}): Recorded => ({
  version: 1, id: 'q1',
  request: { method: 'POST', url: 'https://shop.example.com/api/login?next=%2Fhome&lang=en', httpVersion: 'HTTP/2', headers: [':authority: shop.example.com', 'Content-Type: application/json', 'Accept: */*'], body: { mimeType: 'application/json', size: 38, text: '{"user":"anna","password":"secret"}' }, ...request },
  response: { status: 200, headers: [], body: null },
});

test('the request line: method, path and query parameters count; the host is shown only', () => {
  const diff = diffRequest(recording(), {
    method: 'POST', url: 'http://localhost:8080/api/login?lang=en&next=%2Fhome',
    requestHeaders: 'POST /api/login?lang=en&next=%2Fhome HTTP/1.1\r\nhost: localhost:8080\r\ncontent-type: application/json\r\naccept: */*\r\n\r\n',
    requestBody: '{ "password": "secret", "user": "anna" }', requestBodySize: 40,
  });
  assert.equal(diff.line.method.same, true);
  assert.equal(diff.line.origin.same, false);
  assert.equal(diff.line.path.same, true);
  assert.equal(diff.line.same, true);
  // Host differs with the origin: Host was taken from `:authority` of the recording.
  assert.deepEqual(rows(diff.headers), ['changed host', 'same content-type', 'same accept']);
  assert.equal(diff.body.same, true);
  assert.equal(diff.body.format, 'json');
  assert.equal(diff.headers.rows[0].volatile, true, 'Host follows the origin: shown, not counted');
  assert.equal(diff.differences, 0);

  const other = diffRequest(recording(), { method: 'PUT', url: 'https://shop.example.com/api/signin?next=%2Fhome&lang=de&x=1', requestHeaders: null, requestBody: '{"user":"bob","password":"secret"}' });
  assert.equal(other.line.method.same, false);
  assert.equal(other.line.path.same, false);
  assert.deepEqual(rows(other.line.query), ['same next', 'changed lang', 'added x']);
  assert.equal(other.body.same, false);
  assert.ok(other.differences >= 1 + 1 + 2 + 1);
});

test('the method and URL come from the head when the sample does not carry them', () => {
  const diff = diffRequest(recording({ method: 'GET', url: 'https://shop.example.com/api/home', body: null, headers: ['Host: shop.example.com'] }), {
    url: null, requestHeaders: ':method: GET\n:scheme: https\n:authority: shop.example.com\n:path: /api/home\n', requestBody: null,
  });
  assert.equal(diff.line.method.run, 'GET');
  assert.equal(diff.line.origin.same, true);
  assert.equal(diff.line.same, true);
  assert.deepEqual(rows(diff.headers), ['same host']);
  assert.equal(diff.body.same, true);
  assert.equal(diff.differences, 0);
});

test('request bodies: binary by size, truncated by their start, missing on one side', () => {
  const upload = recording({ headers: ['Content-Type: application/octet-stream'], body: { mimeType: 'application/octet-stream', size: 6, binary: true } });
  const binary = diffRequest(upload, { method: 'POST', url: 'https://shop.example.com/api/login?next=%2Fhome&lang=en', requestHeaders: 'content-type: application/octet-stream', requestBody: null, requestBodyBase64: 'AAECAwQFBgc=', requestBodySize: 8 });
  assert.equal(binary.body.same, false);
  assert.match(binary.body.notes[0], /Binary body.*recorded 6 B.*this run 8 B.*sizes differ/);

  const equalSize = diffRequest(upload, { method: 'POST', url: 'x', requestHeaders: 'content-type: application/octet-stream', requestBody: null, requestBodyBase64: 'AAECAwQF' });
  assert.equal(equalSize.body.same, null, 'same size is not proof of the same bytes');

  const long = 'a'.repeat(70 * 1024);
  const cut = diffRequest(recording({ headers: ['Content-Type: text/plain'], body: { mimeType: 'text/plain', size: long.length, text: long } }), { method: 'POST', url: null, requestHeaders: 'content-type: text/plain', requestBody: long.slice(0, 65536), requestBodySize: long.length, requestBodyTruncated: true });
  assert.equal(cut.body.same, true);
  assert.match(cut.body.notes.join(' '), /first 64\.0 KiB of a request body/);

  const missing = diffRequest(recording(), { method: 'POST', url: null, requestHeaders: '', requestBody: null });
  assert.equal(missing.body.same, false);
  const neither = diffRequest(recording({ body: null }), { method: 'POST', url: null, requestHeaders: '', requestBody: null });
  assert.equal(neither.body.same, true);
});

test('multipart bodies are compared without their boundary', () => {
  const body = (b: string) => `--${b}\r\nContent-Disposition: form-data; name="a"\r\n\r\n1\r\n--${b}--\r\n`;
  const diff = diffRequest(recording({ headers: ['Content-Type: multipart/form-data; boundary=----A1'], body: { mimeType: 'multipart/form-data; boundary=----A1', size: 80, text: body('----A1') } }), {
    method: 'POST', url: null, requestHeaders: 'content-type: multipart/form-data; boundary=xyz9', requestBody: body('xyz9'),
  });
  assert.equal(diff.body.same, true);
});

test('response headers are also lined up by name', () => {
  const recorded: Recorded = { version: 1, id: 'r', request: { method: 'GET', url: 'https://a/', headers: [], body: null }, response: { status: 200, headers: ['Content-Type: text/html', 'Date: x', 'X-Shop: 1'], body: null } };
  const diff = diffRecording(recorded, { status: 200, responseHeaders: 'HTTP/1.1 200 OK\r\nx-shop: 2\r\ncontent-type: text/html\r\ndate: y\r\n\r\n', responseBody: null });
  assert.deepEqual(rows(diff.headerTable), ['same content-type', 'changed date', 'changed x-shop']);
  assert.equal(diff.headerTable.orderDiffers, true);
  assert.equal(diff.differences, 1);
});
