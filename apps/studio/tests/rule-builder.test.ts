import { test } from 'node:test';
import assert from 'node:assert/strict';
import { allMatches, engineRegex } from '../src/lib/engine-regex.ts';
import { jsonText, numberText, parseJson, queryJson } from '../src/lib/json-path.ts';
import { defaultStatusProblem, describeCheck, describeExtractor, headersText, lastSampleFor, listUse, previewCheck, previewExtractor, responseFromRecorded, responseFromSample, type PreviewResponse } from '../src/lib/rule-preview.ts';
import { assertionFromDraft, boundaryFor, draftFromAssertion, draftFromExtractor, emptyAssertDraft, expressionFor, extractorFromDraft, fixDraft, proposeAssertion, proposeExtractor, type PickedPart } from '../src/lib/rule-builder.ts';
import { literalAccess, tsLiteralMatches, tsLiteralUses, tsUseVariable } from '../src/lib/literal-use.ts';
import { clickInHead, clickInJson, headText, marksFor, segments, toShown } from '../src/lib/pick-view.ts';
import { bodySelection, menuHeadSelection } from '../src/lib/response-actions.ts';
import { prettyJson } from '../src/lib/format-body.ts';
import { typescriptOutline } from '../src/lib/typescript-plan.ts';
import type { OutlineNode } from '../src/lib/backend.ts';
import type { Recorded } from '../src/lib/recorded.ts';

const JSON_BODY = '{"user":{"id":7,"name":"anna"},"items":[{"sku":"A1","price":5},{"sku":"B2","price":12.5}],"csrf":"t-0a11","ok":true,"total":1e3}';
const HTML_BODY = '<html><body><form><input type="hidden" name="token" value="abc123"><input name="other" value="x"></form><a href="/next?id=42">next</a><a href="/next?id=43">more</a></body></html>';
const recording = (body: string, contentType: string, headers: string[] = []): Recorded => ({
  version: 1, id: 'r1',
  request: { method: 'GET', url: 'http://localhost/api', headers: ['Host: localhost', 'Cookie: s=1'], body: null },
  response: { status: 200, statusText: 'OK', httpVersion: 'HTTP/1.1', headers: [`Content-Type: ${contentType}`, 'Location: /api/orders/ORD-77', 'X-Trace: a1 b2', 'Set-Cookie: a=1', 'Set-Cookie: b=2', ...headers], body: { size: body.length, text: body, mimeType: contentType } },
  timings: { total: 48.2 },
});
const json = responseFromRecorded(recording(JSON_BODY, 'application/json'));
const html = responseFromRecorded(recording(HTML_BODY, 'text/html'));

// ---- Regular expressions as the engine reads them ------------------------------------------

test('engine regex: inline flags, anchors, dot and Unicode classes read as Rust reads them', () => {
  const find = (pattern: string, text: string) => { const rx = engineRegex(pattern, text); assert.ok(rx.regex, `${pattern}: ${rx.error ?? rx.unsupported}`); return allMatches(rx.regex!, text).map((m) => m[1] ?? m[0]); };
  assert.deepEqual(find('(?i)TOKEN=(\\w+)', 'token=abc'), ['abc']);
  // Multi-line `$` stops before `\n` only and `.` takes `\r`, as in Rust: the value keeps its `\r`
  // (JavaScript's own reading would give `1`).
  assert.deepEqual(find('(?m)^a: (.*)$', 'a: 1\r\nb: 2\r\n'), ['1\r']);
  assert.deepEqual(find('(?m)^a: ([^\\r]*)\\r$', 'a: 1\r\nb: 2\r\n'), ['1']);
  // `.` takes `\r` (Rust), not `\n`.
  assert.deepEqual(find('x(.)y', 'x\ry x\ny'), ['\r']);
  // `\d` and `\w` are Unicode in the engine.
  assert.deepEqual(find('(\\d+)', 'n=١٢٣'), ['١٢٣']);
  assert.deepEqual(find('(\\w+)', 'café'), ['café']);
  // A `{` that is not a repetition is literal, as the engine escapes it.
  assert.deepEqual(find('"data":{"id":(\\d+)', '"data":{"id":12}'), ['12']);
  assert.deepEqual(find('\\Q1+1\\E=(\\d)', '1+1=2'), ['2']);
  assert.deepEqual(find('(?P<v>\\d+)-(?P=v)', '12-12'), ['12']);
  assert.deepEqual(find('\\Aab', 'ab ab'), ['ab']);
  assert.equal(engineRegex('a(?>b)').unsupported?.includes('Atomic'), true);
  assert.equal(engineRegex('a++').unsupported?.includes('Possessive'), true);
  assert.equal(engineRegex('id=${id}').dynamic, true);
  assert.ok(engineRegex('(unclosed').error);
  assert.equal(engineRegex('(\\d)(\\d)?').groups, 2);
});

// ---- JSONPath ------------------------------------------------------------------------------

test('JSONPath: names, indexes, wildcards, descendants, slices and filters, values as the engine writes them', () => {
  const root = parseJson(JSON_BODY)!;
  const values = (path: string) => queryJson(path, root).map(({ node }) => jsonText(node));
  assert.deepEqual(values('$.user.name'), ['anna']);
  assert.deepEqual(values("$['user']['id']"), ['7']);
  assert.deepEqual(values('$.items[-1].sku'), ['B2']);
  assert.deepEqual(values('$.items[*].price'), ['5', '12.5']);
  assert.deepEqual(values('$..sku'), ['A1', 'B2']);
  assert.deepEqual(values('$.items[0:1].sku'), ['A1']);
  assert.deepEqual(values('$.items[?@.price > 10].sku'), ['B2']);
  assert.deepEqual(values("$.items[?@.sku == 'A1'].price"), ['5']);
  assert.deepEqual(values('$.user'), ['{"id":7,"name":"anna"}']);
  assert.deepEqual(values('$.ok'), ['true']);
  // serde_json writes a float with a decimal.
  assert.deepEqual(values('$.total'), ['1000.0']);
  assert.equal(numberText('12'), '12');
  assert.equal(numberText('12.50'), '12.5');
  assert.throws(() => values('$.$ref'));
  assert.equal(parseJson('{"a":'), null);
});

// ---- Extractors against a recorded response ------------------------------------------------

test('extractor preview: regex groups, match numbers, all, template, defaults and required', () => {
  const regex = previewExtractor('id', { regex: 'id=(\\d+)' }, html);
  assert.deepEqual(regex.found.map((f) => f.value), ['42', '43']);
  assert.equal(regex.value, '42');
  assert.deepEqual(regex.found[0].place, { in: 'body', start: HTML_BODY.indexOf('42'), end: HTML_BODY.indexOf('42') + 2 });
  assert.equal(previewExtractor('id', { regex: 'id=(\\d+)', which: 2 }, html).value, '43');
  assert.equal(previewExtractor('id', { regex: 'id=(\\d+)', which: 2 }, html).chosen, 1);
  assert.equal(previewExtractor('id', { regex: 'id=(\\d+)', which: 'all' }, html).value, '42\n43');
  // Match 3 does not exist: the default is taken; without one the request fails.
  const third = previewExtractor('id', { regex: 'id=(\\d+)', which: 3, default: 'none' }, html);
  assert.equal(third.value, 'none'); assert.equal(third.usedDefault, true); assert.equal(third.problem, null);
  assert.match(previewExtractor('id', { regex: 'id=(\\d+)', which: 3 }, html).problem!, /extractor `id` found nothing: regex `id=\(\\d\+\)` in the body/);
  assert.equal(previewExtractor('id', { regex: 'nope(\\d)', required: false }, html).problem, null);
  // A group the pattern does not have is the whole match.
  assert.equal(previewExtractor('id', { regex: 'id=\\d+', group: 1 }, html).value, 'id=42');
  assert.equal(previewExtractor('id', { regex: 'id=(\\d)(\\d)', template: '$2$-$1$' }, html).value, '2-4');
  // A default is text: `$` stays `$`; an unknown variable is left as a reference.
  assert.equal(previewExtractor('x', { regex: 'zz(z)', default: 'a$$b' }, html).value, 'a$$b');
  assert.equal(previewExtractor('x', { regex: 'zz(z)', default: '${other}' }, html).value, '${other}');
  assert.match(previewExtractor('x', { regex: '(' }, html).error!, /not a valid regular expression/);
});

test('extractor preview: JSONPath, header, boundary, whole input, headers text and DOM kinds', () => {
  const path = previewExtractor('csrf', { jsonpath: '$.csrf' }, json);
  assert.equal(path.value, 't-0a11');
  assert.deepEqual(path.found[0].place, { in: 'body', start: JSON_BODY.indexOf('"t-0a11"'), end: JSON_BODY.indexOf('"t-0a11"') + 8 });
  assert.equal(previewExtractor('p', { jsonpath: '$.items[*].price', which: 2 }, json).value, '12.5');
  assert.equal(previewExtractor('loc', { header: 'location' }, json).value, '/api/orders/ORD-77');
  assert.equal(previewExtractor('c', { header: 'set-cookie', which: 2 }, json).value, 'b=2');
  assert.equal(previewExtractor('cookie', { header: 'cookie', from: 'requestHeaders' }, json).value, 's=1');
  assert.equal(previewExtractor('token', { boundary: { left: 'name="token" value="', right: '"' } }, html).value, 'abc123');
  assert.equal(previewExtractor('status', { from: 'status' }, json).value, '200');
  assert.equal(previewExtractor('url', { from: 'url' }, json).value, 'http://localhost/api');
  // `from: headers` reads `name: value` lines with names in lower case; the match is placed on its header line.
  assert.equal(headersText(json).text.split('\r\n')[1], 'location: /api/orders/ORD-77');
  const order = previewExtractor('order', { from: 'headers', regex: '(?m)^location: /api/orders/([^\\r\\n]+)' }, json);
  assert.equal(order.value, 'ORD-77');
  assert.deepEqual(order.found[0].place, { in: 'header', line: 1, start: 12, end: 18 });
  assert.equal(previewExtractor('a', { jsonpath: '$.a' }, html).value, null);
  assert.ok(previewExtractor('a', { css: 'input' }, html).unavailable);
  assert.ok(previewExtractor('a', { xpath: '//input' }, html).unavailable);
  assert.equal(previewExtractor('v', { from: { variable: 'nope' } }, json).unavailable, 'The value of variable nope is not known here.');
});

// ---- Checks against a recorded response ----------------------------------------------------

test('check preview: every kind, with the engine messages and the actual value', () => {
  const pass = (a: object, r: PreviewResponse = json) => previewCheck(a, r).pass;
  assert.equal(pass({ status: 200 }), true);
  assert.equal(pass({ status: '2xx' }), true);
  assert.equal(pass({ status: [201, 204] }), false);
  assert.equal(previewCheck({ status: [201, 204] }, json).conds[0].message, 'status 200, expected 201 or 204');
  assert.equal(pass({ not: { status: 500 } }), true);
  assert.equal(pass({ header: { name: 'Content-Type' } }), true);
  assert.equal(pass({ header: { name: 'x-missing' } }), false);
  assert.equal(previewCheck({ header: { name: 'x-missing' } }, json).conds[0].message, 'header `x-missing` is missing');
  assert.equal(pass({ header: { name: 'content-type', contains: 'json' } }), true);
  assert.equal(pass({ header: { name: 'set-cookie', equals: 'b=2' } }), true);
  assert.equal(pass({ header: { name: 'x-trace', regex: '^a\\d b\\d$' } }), true);
  assert.equal(previewCheck({ header: { name: 'content-type', equals: 'text/html' } }, json).conds[0].message, 'header `content-type` is `application/json`, expected it to be `text/html`');
  assert.equal(pass({ contains: 'anna' }), true);
  assert.equal(pass({ notContains: 'error' }), true);
  assert.equal(previewCheck({ contains: 'nope' }, json).conds[0].message, 'the body does not contain `nope`');
  assert.equal(pass({ contains: 'location: /api', in: 'headers' }), true);
  assert.equal(pass({ regex: '"id":\\d+' }), true);
  assert.equal(pass({ equals: '200', in: 'status' }), true);
  assert.equal(pass({ jsonpath: '$.user.name' }), true);
  assert.equal(pass({ jsonpath: '$.user.name', equals: 'anna' }), true);
  assert.equal(pass({ jsonpath: '$.ok', equals: true }), true);
  assert.equal(previewCheck({ jsonpath: '$.user.name', equals: 'bob' }, json).conds[0].message, '`$.user.name` is `anna`, expected `bob`');
  assert.equal(previewCheck({ jsonpath: '$.nope' }, json).conds[0].message, '`$.nope` selects nothing');
  assert.equal(pass({ jsonpath: '$.a' }, html), false);
  assert.equal(pass({ size: { max: '1KB' } }), true);
  assert.equal(pass({ size: { min: 1000 } }), false);
  assert.equal(pass({ duration: { max: '1s' } }), true);
  assert.equal(pass({ maxDuration: '10ms' }), false);
  // A value is text: `$` is a `$`; a variable not known here cannot be told.
  assert.equal(pass({ contains: 'a$b' }, responseFromRecorded(recording('a$b', 'text/plain'))), true);
  assert.equal(pass({ contains: 'a$$b' }, responseFromRecorded(recording('a$b', 'text/plain'))), false);
  assert.equal(pass({ contains: '${token}' }), null);
  // Several conditions: all must hold.
  const both = previewCheck({ status: 200, contains: 'nope' }, json);
  assert.deepEqual(both.conds.map((c) => c.pass), [true, false]);
  assert.equal(both.pass, false);
  // A 4xx fails unless a check accepts a status.
  const notFound = { ...json, status: 404 };
  assert.equal(defaultStatusProblem([{ contains: 'x' }], notFound), 'status 404');
  assert.equal(defaultStatusProblem([{ status: 404 }], notFound), null);
});

test('a validation sample is a response too, found by id or place', () => {
  const sample = { kind: 'request', status: 201, ms: 12, received: 30, url: 'http://h/x', requestHeaders: 'POST http://h/x\r\n', responseHeaders: 'HTTP/1.1 201 Created\r\nLocation: /o/9\r\n', responseBody: '{"id":9}', rec: 'c7d2', sourcePath: ['@ts', 'flows/a.ts', '10', '40', 'abc'], variables: [{ name: 'id', value: '9', changed: true }] };
  const r = responseFromSample(sample);
  assert.equal(r.statusText, 'Created');
  assert.deepEqual(r.headers, ['Location: /o/9']);
  assert.equal(previewExtractor('id', { jsonpath: '$.id' }, r).value, '9');
  assert.equal(previewCheck({ contains: '${id}' }, r).pass, true);
  assert.equal(lastSampleFor([sample], { id: 'c7d2' }), sample);
  assert.equal(lastSampleFor([sample], { id: 'other' }), null);
  assert.equal(lastSampleFor([sample], { span: { start: 10, end: 40 } }), sample);
  assert.equal(lastSampleFor([{ flow: 'x' }, sample, { ...sample, status: 500 }], { id: 'c7d2' })!.status, 500);
});

// ---- Plain words ---------------------------------------------------------------------------

test('checks and extractors in plain words', () => {
  assert.equal(describeCheck({ status: 200 }), 'status is 200');
  assert.equal(describeCheck({ status: [200, '3xx'] }), 'status is 200 or 3xx');
  assert.equal(describeCheck({ header: { name: 'content-type', contains: 'json' } }), 'header content-type contains “json”');
  assert.equal(describeCheck({ header: { name: 'x-a' } }), 'header x-a is present');
  assert.equal(describeCheck({ jsonpath: '$.ok', equals: true }), 'body $.ok equals “true”');
  assert.equal(describeCheck({ jsonpath: '$.ok' }), 'body $.ok exists');
  assert.equal(describeCheck({ notContains: 'Error' }), 'body does not contain “Error”');
  assert.equal(describeCheck({ not: { status: 500 } }), 'status is not 500');
  assert.equal(describeCheck({ regex: 'a+', in: 'headers' }), 'headers match /a+/');
  assert.equal(describeCheck({ duration: { max: '2s' } }), 'response time is at most 2s');
  assert.equal(describeCheck({ size: { min: 100, max: '2MB' } }), 'size is between 100 B and 2 MB');
  assert.equal(describeCheck({ status: 200, contains: 'ok' }), 'status is 200 and body contains “ok”');
  assert.equal(describeExtractor('csrf', { jsonpath: '$.csrf' }), 'csrf ← body $.csrf');
  assert.equal(describeExtractor('id', { regex: 'id=(\\d+)', which: 2, default: 'x' }), 'id ← body regex /id=(\\d+)/, match 2, default “x”');
  assert.equal(describeExtractor('loc', { header: 'location' }), 'loc ← header location');
  assert.equal(describeExtractor('all', { from: 'headers', boundary: { left: 'a', right: 'b' }, which: 'all', required: false }), 'all ← headers between “a” and “b”, all matches, optional');
});

// ---- Drafts --------------------------------------------------------------------------------

test('assertion drafts write the engine model and read it back; several conditions are left to the form', () => {
  for (const a of [{ status: 200 }, { status: [200, '2xx'] }, { header: { name: 'x', contains: 'y' } }, { header: { name: 'x' } }, { contains: 'a' }, { notContains: 'a' }, { regex: 'a', in: 'headers' }, { jsonpath: '$.a', equals: 1 }, { jsonpath: '$.a' }, { equals: 'x', in: { variable: 'v' } }, { not: { header: { name: 'x', equals: 'y' } } }, { duration: { max: '2s' } }, { size: { min: 1, max: '2MB' } }]) {
    const draft = draftFromAssertion(a);
    assert.ok(draft, JSON.stringify(a));
    assert.deepEqual(assertionFromDraft(draft!), a);
  }
  assert.equal(draftFromAssertion({ status: 200, contains: 'x' }), null);
  assert.equal(draftFromAssertion({ not: { not: { status: 1 } } }), null);
  // A JSONPath only on JSON texts; the condition follows what is checked.
  const d = fixDraft({ ...emptyAssertDraft('body'), source: 'jsonpath', op: 'matches' });
  assert.equal(d.op, 'exists');
  assert.equal(fixDraft({ ...d, target: 'headers' }).source, 'whole');
});

test('extractor drafts keep options the builder does not show', () => {
  const written = { from: 'headers', regex: 'a(b)', which: 2, default: '', required: false, compat: 'jmeterNames' };
  assert.deepEqual(extractorFromDraft(draftFromExtractor('x', written)), written);
  assert.deepEqual(extractorFromDraft(draftFromExtractor('x', { jsonpath: '$.a', from: 'body' })), { jsonpath: '$.a' });
  assert.deepEqual(extractorFromDraft(draftFromExtractor('x', { css: 'a', group: 'href' })), { css: 'a', group: 'href' });
  assert.deepEqual(extractorFromDraft(draftFromExtractor('x', { regex: '(a)(b)', template: '$1$$2$' })), { regex: '(a)(b)', template: '$1$$2$' });
});

// ---- Picking from a response ---------------------------------------------------------------

const headOf = (r: PreviewResponse) => headText(r).text;
const pickHead = (r: PreviewResponse, piece: string): PickedPart => { const head = headOf(r), at = head.indexOf(piece); return { selection: menuHeadSelection(head, at, at + piece.length)!, text: piece }; };
const pickBody = (body: string, piece: string, type: string): PickedPart => { const at = body.indexOf(piece); return { selection: bodySelection(body, body, null, at, at + piece.length, type)!, text: piece }; };

test('a pick proposes: header vs body, the header name, JSONPath for a JSON value, a regex for HTML', () => {
  // A whole header value: equals, and an extractor by the header's name.
  const location = pickHead(json, '/api/orders/ORD-77');
  assert.equal(location.selection.part, 'header');
  assert.deepEqual(assertionFromDraft(proposeAssertion(location)!), { header: { name: 'location', equals: '/api/orders/ORD-77' } });
  assert.deepEqual({ name: proposeExtractor(location)!.name, e: extractorFromDraft(proposeExtractor(location)!) }, { name: 'location', e: { header: 'location' } });
  // Part of a header value: contains, and a regex on the headers.
  const part = pickHead(json, 'ORD-77');
  assert.deepEqual(assertionFromDraft(proposeAssertion(part)!), { header: { name: 'location', contains: 'ORD-77' } });
  const partX = extractorFromDraft(proposeExtractor(part)!);
  assert.equal(partX.from, 'headers');
  assert.equal(previewExtractor('x', partX, json).value, 'ORD-77');
  // A header name: present.
  const head = headOf(json), at = head.indexOf('X-Trace');
  assert.deepEqual(assertionFromDraft(proposeAssertion({ selection: menuHeadSelection(head, at, at + 8)!, text: 'X-Trace:' })!), { header: { name: 'x-trace' } });
  // The status line.
  assert.deepEqual(assertionFromDraft(proposeAssertion(pickHead(json, '200'))!), { status: 200 });
  // A JSON value: its path, equals its value; an extractor named after its key.
  const csrf = pickBody(JSON_BODY, 't-0a11', 'application/json');
  assert.deepEqual(assertionFromDraft(proposeAssertion(csrf)!), { jsonpath: '$.csrf', equals: 't-0a11' });
  const csrfX = proposeExtractor(csrf, ['csrf'])!;
  assert.deepEqual({ name: csrfX.name, e: extractorFromDraft(csrfX) }, { name: 'csrf2', e: { jsonpath: '$.csrf' } });
  // HTML: a regex that captures exactly the selection, named after the field; contains for a check.
  const token = pickBody(HTML_BODY, 'abc123', 'text/html');
  const tokenX = proposeExtractor(token)!;
  assert.equal(tokenX.name, 'token');
  assert.equal(tokenX.kind, 'regex');
  assert.equal(previewExtractor('token', extractorFromDraft(tokenX), html).value, 'abc123');
  assert.deepEqual(assertionFromDraft(proposeAssertion(token)!), { contains: 'abc123' });
  // Switching the kind after a pick fills in that kind's expression.
  const boundary = expressionFor('boundary', token)!;
  assert.equal(previewExtractor('t', { boundary: { left: boundary.left!, right: boundary.right! } }, html).value, 'abc123');
  // `$` is written as it is.
  const dollar = pickBody('price $5 now', '$5', 'text/plain');
  assert.deepEqual(assertionFromDraft(proposeAssertion(dollar)!), { contains: '$5' });
});

test('boundaries are as short as they can be while the first value between them is the selection', () => {
  const text = 'a=1;b=22;c=333;';
  const b = boundaryFor(text, text.indexOf('22'), text.indexOf('22') + 2)!;
  assert.deepEqual(b, { left: 'b=', right: ';', matches: 1 });
});

test('clicks pick a header line, a header name or a JSON value; marks are placed on screen', () => {
  const head = headOf(json);
  const line = clickInHead(head, head.indexOf('ORD'))!;
  assert.equal(line.selection.part, 'header');
  assert.equal((line.selection as { value: string }).value, '/api/orders/ORD-77');
  assert.deepEqual(clickInHead(head, head.indexOf('Location') + 2)!.selection, { part: 'headerName', name: 'Location' });
  assert.equal(clickInHead(head, 3)!.selection.part, 'status');
  const value = clickInJson(JSON_BODY, JSON_BODY.indexOf('anna') + 1, 'application/json')!;
  assert.equal(value.text, 'anna');
  const ok = clickInJson(JSON_BODY, JSON_BODY.indexOf('true') + 1, 'application/json')!;
  assert.equal(ok.text, 'true');
  assert.deepEqual(assertionFromDraft(proposeAssertion(ok)!), { jsonpath: '$.ok', equals: true });
  // Raw places on the laid-out JSON.
  const laid = prettyJson(JSON_BODY);
  const raw = JSON_BODY.indexOf('t-0a11');
  const shown = toShown(laid, raw, raw + 6)!;
  assert.equal(laid.text.slice(shown.start, shown.end), 't-0a11');
  const marks = marksFor([{ place: { in: 'header', line: 1, start: 12, end: 18 }, cls: 'chosen' }], json, null);
  assert.equal(head.slice(marks.head[0].start, marks.head[0].end), 'ORD-77');
  assert.deepEqual(segments('abcdef', [{ start: 1, end: 3, cls: 'm' }]), [{ text: 'a', cls: null }, { text: 'bc', cls: 'm' }, { text: 'def', cls: null }]);
});

// ---- The right-click menu on headers -------------------------------------------------------

test('the menu reads header selections as the user makes them: lines with their break, name and value, a name', () => {
  const head = 'HTTP/1.1 200 OK\nContent-Type: text/html; charset=utf-8\nX-Trace: a1';
  const line = 'Content-Type: text/html; charset=utf-8';
  const at = head.indexOf(line);
  // A triple-click takes the line and its break; name and value were not offered before.
  const whole = menuHeadSelection(head, at, at + line.length + 1);
  assert.deepEqual(whole && whole.part === 'header' ? [whole.name, whole.value.slice(whole.start, whole.end)] : null, ['Content-Type', 'text/html; charset=utf-8']);
  const valueOnly = menuHeadSelection(head, head.indexOf('text/html'), head.indexOf('text/html') + 9);
  assert.deepEqual(valueOnly && valueOnly.part === 'header' ? valueOnly.value.slice(valueOnly.start, valueOnly.end) : null, 'text/html');
  assert.deepEqual(menuHeadSelection(head, at, at + 13), { part: 'headerName', name: 'Content-Type' });
  assert.equal(menuHeadSelection(head, 0, 3)!.part, 'status');
  // Over two lines there is nothing to propose (the menu still opens, with Copy and a hint).
  assert.equal(menuHeadSelection(head, at, head.indexOf('a1')), null);
  assert.equal(menuHeadSelection(head, at - 1, at), null);
});

// ---- Later requests that send the value ----------------------------------------------------

const FLOW = `import { flow } from "breaktest";

export const shop = flow({ name: "Shop" }, async (vu) => {
    await vu.post("/login", { id: "a1", extract: { token: { jsonpath: "$.token" } } });
    await vu.get("/cart/t-0a11", { name: "Cart t-0a11", headers: { "X-Token": "t-0a11" } });
    await vu.transaction("Buy", async () => {
        await vu.post(\`/buy/\${vu.id}/t-0a11\`, { json: { token: 't-0a11', n: 1 }, check: { contains: "t-0a11" } });
    });
});
`;
function requestNode(text: string, index: number): OutlineNode {
  const all: OutlineNode[] = [];
  const visit = (nodes: OutlineNode[]) => { for (const n of nodes) { if (n.kind === 'request') all.push(n); visit(n.children); } };
  visit(typescriptOutline(text).outline);
  return all[index];
}

test('one edit sends the variable instead, and one undo step takes it back', () => {
  const login = requestNode(FLOW, 0);
  let text = FLOW;
  const access = literalAccess(() => text, (next) => { text = next; }, (t, l) => tsLiteralUses(t, login, l), (t, l, n) => tsUseVariable(t, FLOW, login, l, n));
  assert.deepEqual(access.find('t-0a11').map((u) => u.count), [2, 2]);
  assert.equal(access.replace('t-0a11', 'token').ok, true);
  assert.equal(text, tsUseVariable(FLOW, FLOW, login, 't-0a11', 'token').text);
  assert.equal(access.undo().ok, true);
  assert.equal(text, FLOW);
  assert.equal(access.undo().ok, false);
});

test('TypeScript: later requests that send the value, and one edit to vu.vars', () => {
  const login = requestNode(FLOW, 0);
  const uses = tsLiteralUses(FLOW, login, 't-0a11');
  assert.deepEqual(uses.map((u) => [u.label, u.count]), [['Cart t-0a11', 2], ['POST /buy/${vu.id}/t-0a11', 2]]);
  const done = tsUseVariable(FLOW, FLOW, login, 't-0a11', 'token');
  assert.equal(done.replaced, 4);
  assert.match(done.text, /vu\.get\(`\/cart\/\$\{vu\.vars\.token\}`, \{ name: "Cart t-0a11", headers: \{ "X-Token": vu\.vars\.token \} \}\)/);
  assert.match(done.text, /vu\.post\(`\/buy\/\$\{vu\.id\}\/\$\{vu\.vars\.token\}`, \{ json: \{ token: vu\.vars\.token, n: 1 \}, check: \{ contains: "t-0a11" \} \}\)/);
  assert.equal(typescriptOutline(done.text).diagnostics.length, 0);
  assert.throws(() => tsUseVariable(FLOW, 'other', login, 't-0a11', 'token'), /changed/);
  // A request after which nothing sends it.
  assert.deepEqual(tsLiteralUses(FLOW, requestNode(FLOW, 2), 't-0a11'), []);
});

test('extractor preview: all matches are a list, as code indexes it', () => {
  const all = previewExtractor('items', { jsonpath: '$.items[*].sku', which: 'all' }, json);
  assert.deepEqual(all.list, ['A1', 'B2']);
  assert.equal(all.problem, null);
  // `match: "all"` is the same; nothing found gives [default] or [].
  assert.deepEqual(previewExtractor('items', { jsonpath: '$.items[*].sku', match: 'all' }, json).list, ['A1', 'B2']);
  assert.deepEqual(previewExtractor('items', { jsonpath: '$.none[*]', which: 'all', default: 'none' }, json).list, ['none']);
  const empty = previewExtractor('items', { jsonpath: '$.none[*]', which: 'all', required: false }, json);
  assert.deepEqual(empty.list, []); assert.equal(empty.problem, null);
  assert.match(previewExtractor('items', { jsonpath: '$.none[*]', which: 'all' }, json).problem!, /found nothing/);
  // Shown one value per line; other extractors have no list.
  assert.equal(previewExtractor('items', { jsonpath: '$.items[*].sku', which: 'all' }, json).value, 'A1\nB2');
  assert.equal(previewExtractor('sku', { jsonpath: '$.items[*].sku' }, json).list, null);
  const use = listUse('items');
  assert.equal(use.element(0), 'vu.vars.items[0]');
  assert.equal(use.element(9), 'vu.vars.items[9]');
  assert.match(use.hint, /vu\.vars\.items\[0\] is the first match, vu\.vars\.items\.length the count; for \(const value of vu\.vars\.items\)/);
  assert.equal(listUse('my-items').element(1), 'vu.vars["my-items"][1]');
});

test('the builder keeps which: all, also written as match: all', () => {
  for (const e of [{ jsonpath: '$.a[*]', which: 'all' }, { jsonpath: '$.a[*]', match: 'all' }]) {
    const draft = draftFromExtractor('items', e);
    assert.equal(draft.which, 'all');
    assert.equal(extractorFromDraft(draft).which, 'all');
  }
  assert.match(describeExtractor('items', { jsonpath: '$.a[*]', which: 'all' }), /all matches/);
});

test('extractor replacement matches escaped values only in subsequent sampler inputs', () => {
  const text = `export const main = flow({}, async vu => {
    await vu.get("/before", {headers: {x: "a'b"}});
    await vu.get("/source", {query: {x: "a'b"}});
    await vu.wsSend({socketId: "a'b", payload: "prefix a'b suffix", match: "a'b"});
    await vu.post("/after", {json: {value: 'a\\'b'}, check: {contains: "a'b"}});
  });
  export const other = flow({}, async vu => { await vu.get("a'b"); });`;
  const node = requestNode(text, 1);
  assert.deepEqual(tsLiteralUses(text, node, "a'b").map(x => x.count), [1, 1]);
  const result = tsUseVariable(text, text, node, "a'b", "items", 1);
  assert.equal(result.replaced, 2);
  assert.ok(result.text.includes('payload: `prefix ${vu.vars.items[1]} suffix`'));
  assert.ok(result.text.includes('value: vu.vars.items[1]'));
  assert.deepEqual(tsLiteralUses(result.text, node, "a'b"), []);
});

test('review targets a single occurrence within a sampler and selects the inserted reference', () => {
  const text = 'export const main = flow({}, async vu => { await vu.get("/source"); await vu.get("/token/token"); });';
  const source = requestNode(text, 0);
  const matches = tsLiteralMatches(text, source, 'token');
  assert.deepEqual(matches.map(m => text.slice(m.from, m.to)), ['token', 'token']);
  const update = tsUseVariable(text, text, source, 'token', 'id', undefined, 1);
  assert.ok(update.text.includes('`/token/${vu.vars.id}`'));
  assert.equal(update.text.slice(update.selection!.from, update.selection!.to), 'vu.vars.id');
  assert.equal(tsLiteralMatches(update.text, source, 'token').length, 1);
});

test('later authentication fields can use the extracted value', () => {
  const text = 'export const main = flow({}, async vu => { await vu.get("/source"); await vu.get("/", {auth:[{password:"ticket"}]}); });';
  const edit = tsUseVariable(text, text, requestNode(text, 0), 'ticket', 'password');
  assert.ok(edit.text.includes('password:vu.vars.password'));
});

import { batchTimeUs, extractionLabel, extractionProblem, slowExtraction, timedExtractor } from '../src/lib/extractor-timing.ts';
import { problemKey } from '../src/lib/problems.ts';

test('a clock stepping in 2 ms ticks does not make fast extractors look slow', () => {
  let micros = 0;
  const us = batchTimeUs(() => { micros += 10; }, () => Math.floor(micros / 2000) * 2);
  assert.equal(us, 10);
  assert.equal(slowExtraction({us:1000}), false);
  assert.equal(slowExtraction({us:1000.001}), true);
  assert.equal(extractionLabel({us:0.416}), 'Preview · 0.42 µs');
  assert.equal(timedExtractor('x', {regex: '('}, json).measure, undefined);
});

test('time the local match and the edited pattern on the same recorded body', () => {
  const token = 'CfDJ8' + 'a_b-9'.repeat(30);
  const response = {...json,body:JSON.stringify(token)};
  const saved = timedExtractor('token', {regex:'CfDJ8[A-Za-z0-9_-]+'}, response);
  assert.equal(saved.value, token);
  assert.ok(saved.measure!() > 0);
  const draft = timedExtractor('token', {regex:'CfDJ8([a-z]+)'}, response);
  assert.equal(draft.value, 'a');
  assert.ok(draft.measure!() > 0);
  assert.equal(saved.value, token);
  const missing = timedExtractor('token', {regex:'absent'}, response);
  assert.ok(missing.problem);
  assert.ok(missing.measure!() > 0);
  assert.equal(timedExtractor('token', {regex:'token'}, {...response,body:null}).measure, undefined);
});

test('a validation response is timed locally even with old engine timing data', () => {
  const sample = {status:200, ms:77, received:100, url:null, requestHeaders:null, responseHeaders:null,
    responseBody: JSON_BODY, extractorUs: { csrf: 1600 }};
  const response = responseFromSample(sample);
  const preview = timedExtractor('csrf', {jsonpath: '$.csrf'}, response);
  assert.equal(preview.value, 't-0a11');
  assert.ok(preview.measure!() > 0);
  assert.ok(!('extractorUs' in response));
  const item = {...sample,kind:'request', sourcePath:['@ts','first.ts','1','8']};
  assert.equal(lastSampleFor([item], {span:{file:'second.ts',start:1,end:8}}),null);
});

test('reviewing a slow extractor survives timing changes and is scoped to the request and variable', () => {
  const request = {path:['flow','1'], line:2, kind:'request', label:'Example', detail:'', children:[]};
  const key = (us:number, name='csrf', node=request) =>
    problemKey(extractionProblem(node, 'flow.ts', name, {us}));
  assert.equal(key(1200), key(2800));
  assert.notEqual(key(1200), key(1200,'id'));
  assert.notEqual(key(1200), key(1200,'csrf',{...request,path:['flow','2']}));
});
