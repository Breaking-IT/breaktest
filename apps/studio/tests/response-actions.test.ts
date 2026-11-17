import { test } from 'node:test';
import assert from 'node:assert/strict';
import { applyAddition, assertionFor, bodySelection, jsRegex, buildRegex, engineHeaders, escapeRegex, jsonPathAt, jsonPathExtractor, regexExtractor, selectionInHead, suggestName, uniqueName, variableName, type ResponseSelection } from '../src/lib/response-actions.ts';
import { prettyJson } from '../src/lib/format-body.ts';

/** The text a proposal captures, read the way the engine reads it: first match, group 1. */
const captured = (text: string, regex: string) => jsRegex(regex).exec(text)?.[1];
const count = (text: string, regex: string) => [...text.matchAll(new RegExp(regex, 'gu'))].length;
const select = (text: string, part: string, from = 0) => { const start = text.indexOf(part, from); assert.ok(start >= 0, `${part} in text`); return [start, start + part.length] as const; };

test('literal text is escaped for both regex dialects', () => {
  const special = 'a.b*c+d?(e)[f]{g}|h^i$j\\k';
  assert.equal(new RegExp(`^${escapeRegex(special)}$`, 'u').test(special), true);
  assert.equal(escapeRegex('a\r\n\tb'), 'a\\r\\n\\tb');
  // Characters that need no escape stay as they are (an escaped `-` or `/` is not valid everywhere).
  assert.equal(escapeRegex('a-b/c "d" \'e\' #f'), 'a-b/c "d" \'e\' #f');
});

test('the context grows until the expression matches once and captures the selection', () => {
  const body = '{"user":{"id":"u-1","name":"anna"},"csrf":"t-91f2","other":"t-91f2x","id":"u-2"}';
  const [start, end] = select(body, 't-91f2');
  const proposal = buildRegex(body, start, end);
  assert.equal(proposal.unique, true);
  assert.equal(proposal.exact, true);
  assert.equal(count(body, proposal.regex), 1);
  assert.equal(captured(body, proposal.regex), 't-91f2');
  // The context reads from a token start: the key is in it.
  assert.match(proposal.regex, /csrf/);
  assert.equal(proposal.regex, '"csrf":"([^"\\r\\n]+)"');

  // The same value twice: the context has to reach the second key.
  const [s2, e2] = select(body, 'u-2');
  const second = buildRegex(body, s2, e2);
  assert.equal(captured(body, second.regex), 'u-2');
  assert.equal(count(body, second.regex), 1);
});

test('a selection that holds the next character falls back to a lazy group with right context', () => {
  const body = 'name=a"b" x name=c';
  const [start, end] = select(body, 'a"b');
  const proposal = buildRegex(body, start, end);
  assert.equal(captured(body, proposal.regex), 'a"b');
  assert.equal(proposal.unique, true);
});

test('a selection at the start or the end of the body', () => {
  const body = 'abc123 middle abc123';
  const first = buildRegex(body, 0, 3);
  assert.ok(first.regex.startsWith('^'), first.regex);
  assert.equal(captured(body, first.regex), 'abc');
  assert.equal(first.unique, true);
  const [start, end] = [body.length - 3, body.length];
  const last = buildRegex(body, start, end);
  assert.equal(captured(body, last.regex), '123');
  assert.equal(count(body, last.regex), 1);
});

test('multi-line selections and unicode', () => {
  const body = '<p>\nline one\nline two\n</p><p>\nline one\nother\n</p>';
  const [start, end] = select(body, 'line one\nline two');
  const proposal = buildRegex(body, start, end);
  assert.equal(captured(body, proposal.regex), 'line one\nline two');
  assert.match(proposal.regex, /\\n/);

  const text = '{"emoji":"😀 ok","name":"Zoë 😀"}';
  const [s2, e2] = select(text, 'Zoë 😀');
  const uni = buildRegex(text, s2, e2);
  assert.equal(captured(text, uni.regex), 'Zoë 😀');
  // A context is never cut in the middle of a character.
  const [s3, e3] = select(text, 'ok');
  const cut = buildRegex(text, s3, e3);
  assert.equal(captured(text, cut.regex), 'ok');
  assert.doesNotThrow(() => new RegExp(cut.regex, 'u'));
});

test('when nothing makes it unique the first match is proposed, with a note', () => {
  // A repeating body: no context within reach tells the copies apart.
  const body = 'x=1;'.repeat(60);
  const [start, end] = select(body, '1', 120);
  const proposal = buildRegex(body, start, end);
  assert.equal(proposal.unique, false);
  assert.ok(proposal.matches >= 1);
  const extractor = regexExtractor({ part: 'body', body, start, end, contentType: 'text/plain' })!;
  assert.match(extractor.note, /first match is taken|does not capture exactly/);
});

test('a header value: the expression starts at the header name, in lower case, as the engine reads headers', () => {
  const lines = ['Content-Type: text/html', 'Set-Cookie: session=abc123; Path=/', 'Set-Cookie: theme=dark; Path=/'];
  const value = 'session=abc123; Path=/';
  const [start, end] = select(value, 'abc123');
  const proposal = regexExtractor({ part: 'header', name: 'Set-Cookie', value, start, end, lines })!;
  assert.deepEqual(proposal.value, { from: 'headers', regex: '(?m)^set-cookie: session=([^;\\r\\n]+);' });
  const text = engineHeaders(lines);
  assert.equal(captured(text, proposal.value.regex as string), 'abc123');
  assert.equal(proposal.name, 'session');
  // The whole value: the group ends at the line end, which `.` in the engine would cross.
  const whole = regexExtractor({ part: 'header', name: 'Content-Type', value: 'text/html', start: 0, end: 9, lines })!;
  assert.equal(whole.value.regex, '(?m)^content-type: ([^\\r\\n]+)');
  assert.equal(captured(text, whole.value.regex as string), 'text/html');
});

test('variable names come from what stands before the selection', () => {
  const name = (text: string, part: string, header?: string) => suggestName(text, text.indexOf(part), header);
  assert.equal(name('{"csrf_token": "abc"}', 'abc'), 'csrf_token');
  assert.equal(name('{"order-id":12}', '12'), 'orderId');
  assert.equal(name('<input type="hidden" name="__VIEWSTATE" value="xyz">', 'xyz'), 'VIEWSTATE');
  assert.equal(name('<a href="/p?id=5&session=s9">', 's9'), 'session');
  assert.equal(name('<a data-token="tk">', 'tk'), 'dataToken');
  assert.equal(name('<orderId>778</orderId>', '778'), 'orderId');
  assert.equal(name('<ns:token>778</ns:token>', '778'), 'token');
  assert.equal(name('plain abc', 'abc', 'X-Request-Id'), 'xRequestId');
  assert.equal(name('???', '?'), 'value');
  assert.equal(variableName('2fa code'), '_2faCode');
  assert.equal(variableName('naïve-name'), 'naiveName');
  assert.equal(variableName('!!!'), '');
  assert.equal(uniqueName('token', ['token', 'token2']), 'token3');
  assert.equal(uniqueName('token', []), 'token');
});

test('the JSONPath of a selected string or number value', () => {
  const body = '{"user":{"id":7,"name":"anna"},"items":[{"sku":"A1"},{"sku":"B 2"}],"odd key":"x","ok":true}';
  const at = (part: string, quotes = false) => { const [s, e] = select(body, part); return jsonPathAt(body, quotes ? s - 1 : s, quotes ? e + 1 : e); };
  assert.equal(at('anna'), '$.user.name');
  assert.equal(at('anna', true), '$.user.name');
  assert.equal(at('7'), '$.user.id');
  assert.equal(at('B 2'), '$.items[1].sku');
  assert.equal(at('"x"'.slice(1, 2)), "$['odd key']");
  // Part of a value, a key, a literal or text that is not JSON: no path.
  assert.equal(at('ann'), null);
  assert.equal(at('user'), null);
  assert.equal(at('true'), null);
  assert.equal(jsonPathAt('not json', 0, 3), null);
  const [s, e] = select(body, 'A1');
  assert.deepEqual(jsonPathExtractor({ part: 'body', body, start: s, end: e, contentType: 'application/json' }), { value: { jsonpath: '$.items[0].sku' }, name: 'sku', path: '$.items[0].sku' });
});

test('assertions as the Assertions tab writes them', () => {
  assert.deepEqual(assertionFor({ part: 'status', status: 201 }, '201')!.value, { status: 201 });
  assert.deepEqual(assertionFor({ part: 'body', body: 'Welcome anna', start: 0, end: 7, contentType: '' }, 'Welcome')!.value, { contains: 'Welcome' });
  assert.deepEqual(assertionFor({ part: 'header', name: 'Content-Type', value: 'text/html', start: 0, end: 4, lines: [] }, 'text')!.value, { header: { name: 'Content-Type', contains: 'text' } });
  assert.equal(assertionFor({ part: 'body', body: '  ', start: 0, end: 2, contentType: '' }, '  '), null);
});

// A request's form model (typescript-forms.ts), as the Assertions and Extractors tabs edit it.
const PLAN: any = {
  version: 3,
  flows: { browse: { steps: [
    { request: { name: 'Home', path: '/api/home', assert: [{ status: 200 }] } },
    { request: { path: '/api/other' } },
  ] } },
};

test('an addition goes into the request in a plan, keeping the rest of the model as it was', () => {
  const before = structuredClone(PLAN);
  const path = ['flows', 'browse', 'steps', '0', 'request'];
  const one = applyAddition(PLAN, path, { kind: 'assert', value: { contains: 'Welcome' }, label: '' });
  // Only the new assertion is new; the model it was made from is not changed.
  const expected = structuredClone(PLAN); expected.flows.browse.steps[0].request.assert.push({ contains: 'Welcome' });
  assert.deepEqual(one.data, expected);
  assert.deepEqual(PLAN, before);
  // What did not change is shared with the model it was made from.
  assert.equal((one.data as any).flows.browse.steps[1], PLAN.flows.browse.steps[1]);
  // The same assertion again is not added twice.
  const again = applyAddition(one.data, path, { kind: 'assert', value: { contains: 'Welcome' }, label: '' });
  assert.equal(again.message, 'That assertion is already there.');
  assert.equal(again.data, one.data);

  const two = applyAddition(one.data, path, { kind: 'extract', name: 'csrf', value: { regex: '"csrf":"([^"]+)"' }, label: '' });
  assert.equal(two.name, 'csrf');
  assert.deepEqual((two.data as any).flows.browse.steps[0].request.extract, { csrf: { regex: '"csrf":"([^"]+)"' } });
  assert.deepEqual(Object.keys((two.data as any).flows.browse.steps[0].request), ['name', 'path', 'assert', 'extract']);
  // A name that is taken gets a number.
  const three = applyAddition(two.data, path, { kind: 'extract', name: 'csrf', value: { from: 'headers', regex: 'x: (.+)' }, label: '' });
  assert.equal(three.name, 'csrf2');
  assert.deepEqual(Object.keys((three.data as any).flows.browse.steps[0].request.extract), ['csrf', 'csrf2']);

  // A request without assertions gets its first.
  const first = applyAddition(PLAN, ['flows', 'browse', 'steps', '1', 'request'], { kind: 'assert', value: { status: 200 }, label: '' });
  assert.deepEqual((first.data as any).flows.browse.steps[1].request, { path: '/api/other', assert: [{ status: 200 }] });
});

test('an addition goes in at the request\'s path wherever its steps start', () => {
  const flow: any = { name: 'Browse', steps: [{ request: { name: 'Homepage', path: '/api/home' } }, { think: '2s' }] };
  const edited = applyAddition(flow, ['steps', '0', 'request'], { kind: 'extract', name: 'userId', value: { jsonpath: '$.user.id' }, label: '' });
  assert.deepEqual((edited.data as any).steps[0].request.extract, { userId: { jsonpath: '$.user.id' } });
  assert.deepEqual(Object.keys(edited.data as any), ['name', 'steps']);
  const shared: any = { steps: [{ transaction: { name: 'Open', steps: [{ request: { path: '/a' } }] } }] };
  const sharedEdit = applyAddition(shared, ['steps', '0', 'transaction', 'steps', '0', 'request'], { kind: 'assert', value: { header: { name: 'Content-Type', contains: 'json' } }, label: '' });
  assert.deepEqual((sharedEdit.data as any).steps[0].transaction.steps[0].request.assert, [{ header: { name: 'Content-Type', contains: 'json' } }]);
  assert.throws(() => applyAddition(flow, ['steps', '5', 'request'], { kind: 'assert', value: { status: 200 }, label: '' }), /no longer/);
  assert.throws(() => applyAddition({ a: [] }, ['a'], { kind: 'assert', value: { status: 200 }, label: '' }), /no longer/);
});

test('a selection in a head is the status, a header value or a header name', () => {
  const head = 'HTTP/1.1 201 Created\r\nContent-Type:  application/json\r\nSet-Cookie: s=1\r\n';
  const at = (part: string, from = 0) => { const s = head.indexOf(part, from); return selectionInHead(head, s, s + part.length); };
  assert.deepEqual(at('201'), { part: 'status', status: 201 });
  assert.deepEqual(at('Created'), { part: 'status', status: 201 });
  const value = at('json');
  assert.equal(value!.part, 'header');
  if (value!.part === 'header') {
    assert.equal(value.name, 'Content-Type');
    assert.equal(value.value, 'application/json');
    assert.equal(value.value.slice(value.start, value.end), 'json');
    assert.deepEqual(value.lines, ['Content-Type:  application/json', 'Set-Cookie: s=1']);
  }
  assert.deepEqual(at('Set-Cookie'), { part: 'headerName', name: 'Set-Cookie' });
  assert.equal(at('json\r\nSet'), null, 'across lines');
  assert.deepEqual(selectionInHead(':status: 404\naccept: a', 9, 12), { part: 'status', status: 404 });
  assert.deepEqual(assertionFor({ part: 'headerName', name: 'ETag' }, 'ETag')!.value, { header: { name: 'ETag' } });
});

test('a selection in a body laid out for reading maps back to the body as received', () => {
  const raw = '{"a":"x","b":"x","c":"y"}';
  const shown = '{\n  "a": "x",\n  "b": "x",\n  "c": "y"\n}';
  const second = shown.indexOf('"x"', shown.indexOf('"b"')) + 1;
  const inRaw = raw.indexOf('x', raw.indexOf('"b"'));
  const at = (s: ResponseSelection | null) => s && s.part === 'body' ? { start: s.start, end: s.end } : null;
  // A layout without a map (Prettier's): the same occurrence, as often in both.
  assert.deepEqual(at(bodySelection(shown, raw, null, second, second + 1, '')), { start: inRaw, end: inRaw + 1 });
  assert.deepEqual(at(bodySelection(raw, raw, null, 2, 4, '')), { start: 2, end: 4 });
  assert.equal(bodySelection(shown, raw, null, 1, 4, ''), null, 'white space the layout added');
  // With the map of the JSON layout.
  assert.deepEqual(at(bodySelection(shown, raw, prettyJson(raw), second, second + 1, '')), { start: inRaw, end: inRaw + 1 });
});
