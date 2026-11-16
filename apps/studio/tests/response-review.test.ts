// Edits from a response and the request comparison: the cases a review found wrong.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { parse } from 'yaml';
import { applyAddition, assertionFor, bodySelection, buildRegex, engineHeaders, formatJsonPath, jsonPathExtractor, jsRegex, locateRequest, noContainsReason, PLAN_CHANGED, regexExtractor, responseActionsFor, type RequestEdit, type ResponseSelection } from '../src/lib/response-actions.ts';
import { prettyForm, prettyJson } from '../src/lib/format-body.ts';
import { diffHeaders } from '../src/lib/header-diff.ts';
import { compareBodies } from '../src/lib/recorded.ts';

// ---- 1. The request an edit from a validation run is for ------------------------------------

const PLAN = `flows:
  browse:
    steps:
      - request: {name: Home, path: /api/home}
      - request: {name: Login, method: POST, path: /login}
      - request: {name: Login, method: POST, path: /login2}
      - request: {path: '/api/items/\${id}'}
      - request: {name: 'Item \${id}', path: '/api/items/\${id}'}
      - request: {name: Cart, path: /cart, rec: c7d2}
`;
const at = (i: number) => ['flows', 'browse', 'steps', String(i), 'request'];
const base = 'http://shop.test';
const HOME = { name: 'Home', method: 'GET', url: `${base}/api/home` };
const LOGIN = { name: 'Login', method: 'POST', url: `${base}/login` };
const UNNAMED = { name: '/api/items/${id}', method: 'GET', url: `${base}/api/items/42` };
const ITEM = { name: 'Item 42', method: 'GET', url: `${base}/api/items/42?x=1` };
const CART = { name: 'Cart', method: 'GET', url: `${base}/cart`, rec: 'c7d2' };
const lines = PLAN.split('\n');
const without = (i: number) => [...lines.slice(0, 3 + i), ...lines.slice(4 + i)].join('\n');
const inserted = (i: number, line: string) => [...lines.slice(0, 3 + i), line, ...lines.slice(3 + i)].join('\n');

test('a request of a validation run is found while the plan is as it ran', () => {
  assert.deepEqual(locateRequest(PLAN, at(0), HOME), { ok: true, path: at(0) });
  assert.deepEqual(locateRequest(PLAN, at(1), LOGIN), { ok: true, path: at(1) });
  // Unnamed: the name in the results is the path as written.
  assert.deepEqual(locateRequest(PLAN, at(3), UNNAMED), { ok: true, path: at(3) });
  // A name with a reference matches the name it gave.
  assert.deepEqual(locateRequest(PLAN, at(4), ITEM), { ok: true, path: at(4) });
  assert.deepEqual(locateRequest(PLAN, at(5), CART), { ok: true, path: at(5) });
});

test('a step deleted or inserted above the request: no edit lands on the request now at its place', () => {
  // Deleted: Login (the first) is now at 0.
  assert.deepEqual(locateRequest(without(0), at(0), HOME), { ok: false, message: PLAN_CHANGED });
  // Inserted: another request is at 0, Home at 1.
  assert.deepEqual(locateRequest(inserted(0, '      - request: {name: Search, path: /search}'), at(0), HOME), { ok: false, message: PLAN_CHANGED });
  // A request of the same name and method but another path: the duplicate is not taken.
  assert.deepEqual(locateRequest(without(0), at(1), LOGIN), { ok: false, message: PLAN_CHANGED });
  // Unnamed requests: another path at the place is another request.
  assert.deepEqual(locateRequest(inserted(3, "      - request: {path: '/api/other'}"), at(3), UNNAMED), { ok: false, message: PLAN_CHANGED });
  // Renamed, or another method: no longer certainly the same.
  assert.equal(locateRequest(PLAN.replace('name: Home', 'name: Start'), at(0), HOME).ok, false);
  assert.equal(locateRequest(PLAN.replace('{name: Home,', '{name: Home, method: DELETE,'), at(0), HOME).ok, false);
  // The request is gone.
  assert.equal(locateRequest(without(5), at(5), CART).ok, false);
});

test('a request with a rec id is found by it wherever it moved in its file', () => {
  const moved = [...lines.slice(0, 3), lines[8], ...lines.slice(3, 8), ...lines.slice(9)].join('\n');
  assert.equal(parse(moved).flows.browse.steps[0].request.rec, 'c7d2');
  assert.deepEqual(locateRequest(moved, at(5), CART), { ok: true, path: at(0) });
  // Renamed, it is still that request.
  assert.deepEqual(locateRequest(PLAN.replace('name: Cart', 'name: Basket'), at(5), CART), { ok: true, path: at(5) });
  // The id copied with a duplicate: the one at the place is taken when it is still the same…
  const copied = inserted(6, lines[8]);
  assert.deepEqual(locateRequest(copied, at(5), CART), { ok: true, path: at(5) });
  // …and nothing when neither copy is at the place.
  const twoElsewhere = [...lines.slice(0, 3), lines[8], lines[8], ...lines.slice(3, 8), ...lines.slice(9)].join('\n');
  assert.deepEqual(locateRequest(twoElsewhere, at(5), CART), { ok: false, message: PLAN_CHANGED });
  // A request without a rec id is not taken for one that had it, nor the reverse.
  assert.equal(locateRequest(PLAN.replace(', rec: c7d2', ''), at(5), CART).ok, false);
  assert.equal(locateRequest(PLAN.replace('{name: Home, path: /api/home}', '{name: Home, path: /api/home, rec: aa11}'), at(0), HOME).ok, false);
});

test('the edit the response view sends names the request by what it was', () => {
  const sent: RequestEdit[] = [];
  const actions = responseActionsFor({ kind: 'request', name: 'Cart', sourcePath: at(5), method: 'GET', url: `${base}/cart`, rec: 'c7d2' }, async (edit) => { sent.push(edit); return { ok: true, message: '' }; })!;
  void actions.add({ kind: 'assert', value: { status: 200 }, label: '' });
  assert.deepEqual(sent[0].target, { sourcePath: at(5), name: 'Cart', method: 'GET', url: `${base}/cart`, rec: 'c7d2' });
  // Located and applied: the assertion goes to the request that was validated, not to the one at its old place.
  const now = without(0);
  const found = locateRequest(now, at(5), CART);
  assert.ok(found.ok);
  const done = applyAddition(now, found.path, { kind: 'assert', value: { status: 200 }, label: '' });
  assert.deepEqual(parse(done.text).flows.browse.steps[4].request.assert, [{ status: 200 }]);
});

// ---- 2. JSONPath for keys that are not plain names -----------------------------------------

test('JSONPath: dot shorthand only for plain ASCII names, brackets with escapes otherwise', () => {
  assert.equal(formatJsonPath(['user', 'id_2', 0]), '$.user.id_2[0]');
  assert.equal(formatJsonPath(['$ref']), "$['$ref']");
  assert.equal(formatJsonPath(['a$b']), "$['a$b']");
  assert.equal(formatJsonPath(['it\'s']), "$['it\\'s']");
  assert.equal(formatJsonPath(['back\\slash']), "$['back\\\\slash']");
  assert.equal(formatJsonPath(['a"b']), "$['a\"b']");
  assert.equal(formatJsonPath(['line\nbreak\t']), "$['line\\nbreak\\t']");
  assert.equal(formatJsonPath(['\u0001']), "$['\\u0001']");
  assert.equal(formatJsonPath(['café', '2', 'a-b', '']), "$['café']['2']['a-b']['']");
  const body = '{"$ref":"#/x"}';
  const sel: ResponseSelection = { part: 'body', body, start: body.indexOf('#'), end: body.indexOf('#') + 3, contentType: 'application/json' };
  assert.equal(jsonPathExtractor(sel)!.path, "$['$ref']");
});

// ---- 3. Response text in templated fields --------------------------------------------------

/** The engine's template language, for text without references: `$$` is `$`. */
const literal = (template: string) => { assert.ok(!/\$\{/.test(template.replace(/\$\$/g, '')), `no reference in ${template}`); return template.replace(/\$\$/g, '$'); };

test('a contains check of selected text is written for the template language', () => {
  const body = 'total: price ${amount} or $$5 or $';
  const sel = (part: string): ResponseSelection => ({ part: 'body', body, start: body.indexOf(part), end: body.indexOf(part) + part.length, contentType: 'text/plain' });
  for (const part of ['price ${amount}', '$$5', 'or $', body]) {
    const value = assertionFor(sel(part), part)!.value as { contains: string };
    assert.equal(literal(value.contains), part);
  }
  assert.deepEqual(assertionFor(sel('price ${amount}'), 'price ${amount}')!.value, { contains: 'price $${amount}' });
  const header = assertionFor({ part: 'header', name: 'X-Price', value: '${a}', start: 0, end: 4, lines: ['X-Price: ${a}'] }, '${a}')!.value as { header: { contains: string } };
  assert.equal(header.header.contains, '$${a}');
});

test('a regex extractor never holds `${` or `$$`, which would make it a template', () => {
  const body = '{"a":"${x}","b":"$$y","c":"${","d":"$"}';
  for (const part of ['${x}', 'x}', '$$y', '$y', '${', '$']) {
    let from = 0;
    for (let start = body.indexOf(part); start >= 0; start = body.indexOf(part, start + 1), from++) {
      const proposal = buildRegex(body, start, start + part.length);
      assert.ok(!proposal.regex.includes('${') && !proposal.regex.includes('$$'), proposal.regex);
      assert.equal(jsRegex(proposal.regex).exec(body)?.[1], part);
    }
    assert.ok(from > 0);
  }
});

// ---- 4. A selection in the pretty-printed body ---------------------------------------------

test('the JSON layout keeps the raw order and spelling, and maps a value to its JSON path', () => {
  const raw = '{"10":{"id":"7"},"2":{"id":"7"}}';
  const laid = prettyJson(raw);
  // JSON.stringify would put "2" before "10".
  assert.equal(laid.text, '{\n  "10": {\n    "id": "7"\n  },\n  "2": {\n    "id": "7"\n  }\n}');
  const seven = laid.text.indexOf('7', laid.text.indexOf('"2"'));
  const selection = bodySelection(laid.text, raw, laid, seven, seven + 1, 'application/json')!;
  assert.equal(jsonPathExtractor(selection)!.path, "$['2'].id");
  const regex = regexExtractor(selection)!;
  assert.equal(regex.regex.exact, true);
  assert.equal(regex.regex.unique, true);
  assert.equal(jsRegex(regex.value.regex as string).exec(raw)!.index > raw.indexOf('"2"') - 10, true);
  // The same layout as before for plain JSON.
  assert.equal(prettyJson('{"a":[1,{"b":null}],"c":{},"d":[]}').text, JSON.stringify(JSON.parse('{"a":[1,{"b":null}],"c":{},"d":[]}'), null, 2));
  assert.throws(() => prettyJson('{"a":'));
});

test('a contains check from the pretty view takes the raw spelling', () => {
  const raw = '{"name":"caf\\u00e9","n":1.50}';
  const laid = prettyJson(raw);
  assert.match(laid.text, /"caf\\u00e9"/);
  assert.match(laid.text, /"n": 1\.50/);
  const part = '"n": 1.50';
  const start = laid.text.indexOf(part);
  const selection = bodySelection(laid.text, raw, laid, start, start + part.length, 'application/json')!;
  assert.deepEqual(assertionFor(selection, part)!.value, { contains: '"n":1.50' });
  assert.ok(raw.includes('"n":1.50'));
});

test('text only the pretty layout has offers no contains check and says why', () => {
  const raw = "<div class='a'><p>Hi</p></div>";
  const shown = '<div class="a"><p>Hi</p></div>\n';
  const selection = bodySelection(shown, raw, null, 0, 14, 'text/html')!;
  assert.equal(assertionFor(selection, shown.slice(0, 14)), null);
  assert.match(noContainsReason(selection, shown.slice(0, 14))!, /not in the body as received/);
  assert.equal(regexExtractor(selection), null);
  // Text that is in the raw body, at an uncertain place: a check, no extractor.
  const raw2 = 'a{color:red}b{color:red}', shown2 = 'a {\n  color:red;\n}\nb {\n  color:red;\n}\nc{color:red}';
  const s2 = bodySelection(shown2, raw2, null, 6, 15, 'text/css')!;
  assert.deepEqual(assertionFor(s2, 'color:red')!.value, { contains: 'color:red' });
  assert.equal(regexExtractor(s2), null);
});

test('form data: the decoded view maps to the encoded body', () => {
  const raw = 'q=a+b&&name=caf%C3%A9&flag';
  const laid = prettyForm(raw);
  assert.equal(laid.text, Array.from(new URLSearchParams(raw), ([k, v]) => `${k} = ${v}`).join('\n'));
  const pick = (part: string) => { const s = laid.text.indexOf(part); return bodySelection(laid.text, raw, laid, s, s + part.length, 'application/x-www-form-urlencoded')!; };
  assert.deepEqual(assertionFor(pick('a b'), 'a b')!.value, { contains: 'a+b' });
  assert.deepEqual(assertionFor(pick('é'), 'é')!.value, { contains: '%C3%A9' });
  const regex = regexExtractor(pick('café'))!;
  assert.equal(jsRegex(regex.value.regex as string).exec(raw)?.[1], 'caf%C3%A9');
});

// ---- 5. Whole characters in a regex --------------------------------------------------------

const wellFormed = (text: string) => !/[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/.test(text);

test('a selection before or after an emoji gives a regex of whole characters', () => {
  const body = '{"t":"abc😀def","u":"😀x😀"}';
  for (const part of ['abc', 'def', 'x']) {
    for (let start = body.indexOf(part); start >= 0; start = body.indexOf(part, start + 1)) {
      const proposal = buildRegex(body, start, start + part.length);
      assert.ok(wellFormed(proposal.regex), JSON.stringify(proposal.regex));
      assert.equal(jsRegex(proposal.regex).exec(body)?.[1], part);
    }
  }
  // The class after `abc` is the whole emoji.
  assert.match(buildRegex(body, body.indexOf('abc'), body.indexOf('abc') + 3).regex, /\[\^😀\\r\\n\]/u);
});

// ---- 6. Header regexes start at a line ------------------------------------------------------

test('a header regex is anchored to its line, on text shaped as the engine has it', () => {
  const lines = ['X-Location: /a/41', 'Location: /a/42'];
  const value = '/a/42';
  const proposal = regexExtractor({ part: 'header', name: 'Location', value, start: 3, end: 5, lines })!;
  assert.match(proposal.value.regex as string, /^\(\?m\)\^location: /);
  assert.equal(jsRegex(proposal.value.regex as string).exec(engineHeaders(lines))?.[1], '42');
  // A value that is not visible ASCII is not in the engine's text.
  assert.equal(engineHeaders(['X-Name: café', 'X-Tab: a\tb', 'Location: /a']), 'x-tab: a\tb\r\nlocation: /a\r\n');
  assert.equal(regexExtractor({ part: 'header', name: 'X-Name', value: 'café', start: 0, end: 3, lines: ['X-Name: café'] }), null);
});

// ---- 7. Comparison noise ---------------------------------------------------------------------

test('list headers compare by their members; headers with commas in their data do not', () => {
  const row = (recorded: string[], run: string[]) => diffHeaders(recorded, run).rows[0].state;
  assert.equal(row(['Accept: text/html, application/json'], ['accept: text/html', 'accept: application/json']), 'same');
  assert.equal(row(['Cache-Control: no-cache,no-store'], ['cache-control: no-cache, no-store']), 'same');
  assert.equal(row(['Accept: a, b'], ['accept: a']), 'changed');
  assert.equal(row(['Set-Cookie: a=1; Expires=Wed, 21 Oct 2026 07:28:00 GMT'], ['set-cookie: a=1; Expires=Wed', 'set-cookie: 21 Oct 2026 07:28:00 GMT']), 'changed');
  assert.equal(row(['If-Match: "a,b"'], ['if-match: "a"', 'if-match: "b"']), 'changed');
  assert.equal(row(['Sec-CH-UA: "A, B";v="1", "C";v="2"'], ['sec-ch-ua: "C";v="2"', 'sec-ch-ua: "A, B";v="1"']), 'same');
});

test('a multipart boundary is normalised from the MIME type or the Content-Type header', () => {
  const body = (b: string) => `--${b}\r\nContent-Disposition: form-data; name="a"\r\n\r\n1\r\n--${b}--\r\n`;
  // The recorded MIME type has no boundary; the recorded header does.
  const recorded = { mimeType: 'multipart/form-data', size: 10, text: body('rec123') };
  assert.equal(compareBodies(recorded, 'multipart/form-data; boundary=rec123', { text: body('run456'), size: null, type: 'multipart/form-data; boundary=run456' }).same, true);
  // Neither names it: the body's first line does.
  assert.equal(compareBodies({ mimeType: 'multipart/form-data', size: 10, text: body('rec123') }, '', { text: body('run456'), size: null, type: 'multipart/form-data' }).same, true);
  assert.equal(compareBodies({ mimeType: 'multipart/form-data', size: 10, text: body('rec123').replace('1\r\n', '2\r\n') }, '', { text: body('run456'), size: null, type: 'multipart/form-data; boundary="run456"' }).same, false);
});
