// Edits from a response and the request comparison: the cases a review found wrong.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { parse } from 'yaml';
import { assertionFor, bodySelection, buildRegex, engineHeaders, formatJsonPath, jsonPathExtractor, jsRegex, noContainsReason, regexExtractor, responseActionsFor, type RequestEdit, type ResponseSelection } from '../src/lib/response-actions.ts';
import { addTypeScriptResponseRule, locateTypeScriptCall, typescriptOutline, type TypeScriptNode } from '../src/lib/typescript-plan.ts';
import { prettyForm, prettyJson } from '../src/lib/format-body.ts';
import { compareDocuments } from '../src/lib/compare-document.ts';
import type { Recorded } from '../src/lib/recorded.ts';

// ---- 1. The request an edit from a validation run is for ------------------------------------

const FLOW = `import { flow } from "breaktest";
export const browse = flow({ name: "Browse" }, async (vu) => {
    await vu.get("/api/home", { name: "Home" });
    await vu.get("/cart", { name: "Cart", id: "c7d2" });
});
`;
/** Where the engine says a request ran: `@ts`, the module, its UTF-8 span and the file's SHA-256. */
async function ranAt(text: string, node: TypeScriptNode): Promise<string[]> {
  const bytes = (at: number) => new TextEncoder().encode(text.slice(0, at)).length;
  const digest = Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text))), (b) => b.toString(16).padStart(2, '0')).join('');
  return ['@ts', 'flows/browse.ts', String(bytes(node.source.start)), String(bytes(node.source.end)), digest];
}

test('the edit the response view sends names the request by where it ran, and lands on it', async () => {
  const cart = typescriptOutline(FLOW).outline[0].children[1] as TypeScriptNode;
  const sourcePath = await ranAt(FLOW, cart);
  const sent: RequestEdit[] = [];
  const actions = responseActionsFor({ kind: 'request', name: 'Cart', sourcePath, method: 'GET', url: 'http://shop.test/cart', rec: 'c7d2' }, async (edit) => { sent.push(edit); return { ok: true, message: '' }; })!;
  void actions.add({ kind: 'assert', value: { status: 200 }, label: '' });
  assert.deepEqual(sent[0].target, { sourcePath, name: 'Cart', method: 'GET', url: 'http://shop.test/cart', rec: 'c7d2' });
  // Located and applied: the assertion goes to the request that was validated.
  const found = await locateTypeScriptCall(FLOW, sourcePath);
  assert.equal(found?.label, 'Cart');
  const done = addTypeScriptResponseRule(FLOW, FLOW, found!, { kind: 'assert', value: { status: 200 }, label: '' });
  assert.match(done.text, /vu\.get\("\/cart", \{ name: "Cart", id: "c7d2"\s*,\s*check: \[\{"status":200\}\]/);
  assert.equal(typescriptOutline(done.text).diagnostics.length, 0);
  assert.match(done.text, /vu\.get\("\/api\/home", \{ name: "Home" \}\);/, 'the other request is left alone');
  // A file changed since the run: no edit lands on whatever is at that place now.
  assert.equal(await locateTypeScriptCall(FLOW.replace('"Home"', '"Start"'), sourcePath), null);
  // A sample without its place in the source has no edits.
  assert.equal(responseActionsFor({ kind: 'request', name: 'Cart', sourcePath: null }, async () => ({ ok: true, message: '' })), undefined);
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

// ---- 3. Response text with `$` in it -------------------------------------------------------

test('a contains check of selected text is written as the text, `$` and `${` included', () => {
  const body = 'total: price ${amount} or $$5 or $';
  const sel = (part: string): ResponseSelection => ({ part: 'body', body, start: body.indexOf(part), end: body.indexOf(part) + part.length, contentType: 'text/plain' });
  for (const part of ['price ${amount}', '$$5', 'or $', body]) {
    const value = assertionFor(sel(part), part)!.value as { contains: string };
    assert.equal(value.contains, part);
  }
  assert.deepEqual(assertionFor(sel('price ${amount}'), 'price ${amount}')!.value, { contains: 'price ${amount}' });
  const header = assertionFor({ part: 'header', name: 'X-Price', value: '${a}', start: 0, end: 4, lines: ['X-Price: ${a}'] }, '${a}')!.value as { header: { contains: string } };
  assert.equal(header.header.contains, '${a}');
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

test('a multipart boundary is normalised from the MIME type or the Content-Type header', () => {
  const body = (b: string) => `--${b}\r\nContent-Disposition: form-data; name="a"\r\n\r\n1\r\n--${b}--\r\n`;
  const same = (recordedType: string, recordedBoundaryType: string, text: string, runType: string, runText: string) => {
    const recorded: Recorded = { version: 1, id: 'm', request: { method: 'POST', url: '/up', headers: recordedBoundaryType ? [`Content-Type: ${recordedBoundaryType}`] : [], body: { mimeType: recordedType, size: 10, text } }, response: { status: 200, headers: [], body: null } };
    const { left, right } = compareDocuments(recorded, { url: '/up', method: 'POST', requestHeaders: `content-type: ${runType}`, requestBody: runText, status: 200, responseHeaders: null, responseBody: null }, 'request');
    return left.slice(left.indexOf('')).join('\n') === right.slice(right.indexOf('')).join('\n');
  };
  // The recorded MIME type has no boundary; the recorded header does.
  assert.equal(same('multipart/form-data', 'multipart/form-data; boundary=rec123', body('rec123'), 'multipart/form-data; boundary=run456', body('run456')), true);
  // Neither names it: the body's first line does.
  assert.equal(same('multipart/form-data', '', body('rec123'), 'multipart/form-data', body('run456')), true);
  assert.equal(same('multipart/form-data', '', body('rec123').replace('1\r\n', '2\r\n'), 'multipart/form-data; boundary="run456"', body('run456')), false);
});
