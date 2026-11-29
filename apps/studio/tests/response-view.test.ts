import assert from "node:assert/strict";
import test from "node:test";
import { cutText, looksBinary, responseViewFormat } from "../src/lib/response-view.ts";
import { BodyRows, lineStarts, rowParts, rowWindow, scrollFor, findInText, MAX_HEIGHT, BODY_HIT_CAP } from "../src/lib/body-lines.ts";
import { layOut, unpackPieces, packPieces, toRaw, prettyJson } from "../src/lib/format-body.ts";
import { BRIDGE_BODY, bridgeSample } from "../src/lib/bridge-sample.ts";
import type { Sample } from "../src/lib/backend.ts";

test("binary data decoded as text is recognised, text is not", () => {
  assert.equal(looksBinary("wOF2\u0000\u0001\u0000\u0000"), true); // a NUL
  assert.equal(looksBinary("�PNG��\u001a�".repeat(50)), true); // undecodable bytes
  assert.equal(looksBinary("\u0089\u0093\u0080 latin-1 decoded bytes \u0091".repeat(50)), true);
  assert.equal(looksBinary('{"ok":true,"name":"café ☕"}\r\n\tline two'), false);
  assert.equal(looksBinary("<html>\n" + "<p>text</p>\n".repeat(400)), false);
  // One stray character in a page of text is still text.
  assert.equal(looksBinary("plain text ".repeat(100) + "�"), false);
  assert.equal(looksBinary(""), false);
});

test("a body is rows of at most the view's width, which add up to it", () => {
  const text = "short\n" + "x".repeat(25) + "\r\n\nend";
  const rows = new BodyRows(text, 10);
  assert.equal(rows.lines, 4);
  // "short", three rows of the long line, the empty line, "end".
  assert.equal(rows.count, 6);
  const parts = Array.from({ length: rows.count }, (_, i) => rows.row(i));
  assert.deepEqual(parts.map((r) => text.slice(r.from, r.to)), ["short", "x".repeat(10), "x".repeat(10), "x".repeat(5), "", "end"]);
  assert.deepEqual(parts.map((r) => r.last), [true, false, false, true, true, true]);
  // Every place of the text is in the row that holds it.
  for (let at = 0; at <= text.length; at++) {
    const row = rows.row(rows.rowOf(at));
    const line = text.lastIndexOf("\n", at - 1) + 1;
    assert.ok(at >= row.from || at < line, `place ${at}`);
  }
  assert.equal(rows.rowOf(text.indexOf("x") + 12), 2);
  assert.equal(rows.rowOf(text.length), 5);
  // Another width keeps the lines it has read.
  assert.equal(new BodyRows(text, 100, rows.lineStarts).count, 4);
});

test("only the rows in view are drawn, at a scale when there are millions", () => {
  const near = rowWindow(1000, 19, 190, 1900, 2);
  assert.deepEqual([near.first, near.last, near.height, near.ratio], [98, 112, 19000, 1]);
  assert.equal(near.offset, 98 * 19);
  const many = rowWindow(5_000_000, 19, 500, 0, 0);
  assert.equal(many.height, MAX_HEIGHT);
  assert.ok(many.ratio > 1);
  // The end of the scrollbar is the last rows.
  const end = rowWindow(5_000_000, 19, 500, MAX_HEIGHT - 500, 0);
  assert.equal(end.last, 5_000_000);
  // Going to a row puts it in the middle.
  const top = scrollFor(2_500_000, 5_000_000, 19, 500);
  const middle = rowWindow(5_000_000, 19, 500, top, 0);
  assert.ok(middle.first <= 2_500_000 && 2_500_000 < middle.last);
});

test("a row's hits are marked, also a hit that runs on from the row before", () => {
  const text = "abcabcabc";
  assert.deepEqual(rowParts(text, 0, 9, [], 3, -1), [{ text, hit: false, current: false }]);
  assert.deepEqual(rowParts(text, 2, 7, [1, 4], 2, 1).map((p) => [p.text, p.hit, p.current]), [["c", true, false], ["a", false, false], ["bc", true, true], ["a", false, false]]);
});

test("a body's search finds every hit of the whole text, slice by slice", () => {
  const text = "x".repeat(3_000_000) + "Find" + "y".repeat(10) + "find";
  const queue: (() => void)[] = [];
  let last: number[] = [], done = false, updates = 0;
  findInText(text, { text: "find", caseSensitive: false }, (hits, finished) => { last = hits; done = finished; updates++; }, { pause: (go) => queue.push(go), budgetMs: 0 });
  while (queue.length) queue.shift()!();
  assert.ok(done && updates > 1, "it gives the window its turn");
  assert.deepEqual(last, [3_000_000, 3_000_014]);
  let exact: number[] = [];
  findInText(text, { text: "find", caseSensitive: true }, (hits) => { exact = hits; }, { pause: (go) => go() });
  assert.deepEqual(exact, [3_000_014]);
  let capped: number[] = [];
  findInText("a".repeat(BODY_HIT_CAP * 2), { text: "a", caseSensitive: false }, (hits) => { capped = hits; }, { pause: (go) => go() });
  assert.equal(capped.length, BODY_HIT_CAP);
});

test("a laid-out body crosses threads as one buffer and maps back to the raw body", async () => {
  const raw = '{"a":[1,2],"b":"x"}';
  const answer = await layOut({ body: raw, headers: "content-type: application/json", json: true });
  assert.ok(!("error" in answer) && answer.pieces instanceof Int32Array);
  const pieces = unpackPieces((answer as { pieces: Int32Array }).pieces);
  const laid = prettyJson(raw);
  assert.equal(pieces.length, laid.pieces.length);
  assert.deepEqual(pieces[3], laid.pieces[3]);
  const at = laid.text.indexOf('"x"');
  assert.deepEqual(toRaw({ text: laid.text, pieces }, at, at + 3), toRaw(laid, at, at + 3));
  assert.deepEqual(Array.from(packPieces(laid.pieces).slice(0, 4)), [laid.pieces[0].at, laid.pieces[0].length, laid.pieces[0].raw, laid.pieces[0].rawLength]);
  const bad = await layOut({ body: '{"a":', headers: "", json: true });
  assert.ok("error" in bad);
});

test("measured: a 20 MB body is indexed into rows and searched without long steps", () => {
  const pretty = ('{\n  "id": 12345,\n  "name": "product name",\n  "tags": ["a", "b"]\n},\n').repeat(300_000); // ~20 MB, 1.5 M lines
  const minified = '{"items":[' + '{"id":12345,"name":"product name","tags":["a","b"]},'.repeat(400_000) + ']}'; // ~20 MB on one line
  for (const [name, text] of [["pretty", pretty], ["minified", minified]] as const) {
    let t = performance.now();
    const starts = lineStarts(text);
    const indexMs = performance.now() - t;
    t = performance.now();
    const rows = new BodyRows(text, 160, starts);
    const rowsMs = performance.now() - t;
    t = performance.now();
    const again = new BodyRows(text, 90, starts);
    const resizeMs = performance.now() - t;
    t = performance.now();
    for (let i = 0; i < 1000; i++) rows.row(Math.floor(rows.count * i / 1000));
    const rowMs = (performance.now() - t) / 1000;
    const queue: (() => void)[] = [];
    let hits: number[] = [], longest = 0, slices = 0;
    t = performance.now();
    findInText(text, { text: "product", caseSensitive: false }, (found) => { hits = found; }, { pause: (go) => queue.push(go) });
    longest = performance.now() - t; slices = 1;
    while (queue.length) { const s = performance.now(); queue.shift()!(); longest = Math.max(longest, performance.now() - s); slices++; }
    const searchMs = performance.now() - t;
    // A text that is not there: the whole body is read.
    let absentLongest = 0, absentSlices = 0, absentDone = false;
    t = performance.now();
    findInText(text, { text: "nowhere", caseSensitive: false }, (_, done) => { absentDone = done; }, { pause: (go) => queue.push(go) });
    absentLongest = performance.now() - t; absentSlices = 1;
    while (queue.length) { const s = performance.now(); queue.shift()!(); absentLongest = Math.max(absentLongest, performance.now() - s); absentSlices++; }
    console.log(`# ${name}: no hit, the whole body read in ${(performance.now() - t).toFixed(0)} ms, ${absentSlices} slices, longest ${absentLongest.toFixed(1)} ms`);
    assert.ok(absentDone && absentLongest < 60);
    console.log(`# ${name} ${(text.length / 1e6).toFixed(1)} MB, ${starts.length.toLocaleString()} lines, ${rows.count.toLocaleString()} rows: lines ${indexMs.toFixed(0)} ms, rows ${rowsMs.toFixed(0)} ms, another width ${resizeMs.toFixed(0)} ms, a row ${(rowMs * 1000).toFixed(1)} µs; search ${hits.length.toLocaleString()} hits in ${searchMs.toFixed(0)} ms, ${slices} slices, longest ${longest.toFixed(1)} ms`);
    assert.equal(hits.length, BODY_HIT_CAP > (name === "pretty" ? 300_000 : 400_000) ? (name === "pretty" ? 300_000 : 400_000) : BODY_HIT_CAP);
    assert.ok(name === "pretty" ? again.count === rows.count : again.count > rows.count);
    assert.ok(longest < 60, `a search slice took ${longest} ms`);
  }
});

test("a large body is not parsed to choose its views", () => {
  const large = `[${'{"a":1},'.repeat(40_000)}`; // not valid JSON, and too large to find out
  assert.equal(responseViewFormat(large, "application/json"), "json");
  // Without a JSON type the start of it is enough to offer the view; a click finds out.
  assert.equal(responseViewFormat(large, "text/plain"), "json");
  assert.equal(responseViewFormat(large, ""), "json");
  assert.equal(responseViewFormat("plain ".repeat(50_000), "text/plain"), null);
  assert.equal(responseViewFormat('{"a":1}', "text/plain"), "json");
  assert.equal(responseViewFormat('{"a":', "application/json"), null);
});

const sample = (over: Partial<Sample>): Sample => ({
  type: "sample", kind: "request", name: "r", ok: true, status: 200, ms: 1, sent: 1, received: 1, transaction: null, error: null,
  url: null, requestHeaders: null, responseHeaders: null, responseBody: null, ...over,
});
/** What Rust's serde_json rejects: half a surrogate pair. */
const wellFormed = (text: string) => !/[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/.test(text);

test("a cut never leaves half a surrogate pair", () => {
  assert.equal(cutText("ab😀", 3), "ab");
  assert.equal(cutText("ab😀", 4), "ab😀");
  assert.equal(cutText("abc", 2), "ab");
  assert.equal(cutText("abc", 5), "abc");
});

test("the bridge gets the start of large bodies, whole characters only", () => {
  // The emoji starts on the last unit the cut would keep.
  const body = "x".repeat(BRIDGE_BODY - 1) + "😀" + "tail";
  const shown = bridgeSample(sample({ responseBody: body, requestBody: body }));
  for (const text of [shown.responseBody!, shown.requestBody!]) {
    assert.equal(text.length, BRIDGE_BODY - 1);
    assert.ok(wellFormed(text));
  }
  assert.equal(shown.responseBodyTruncated, true);
  assert.equal(shown.requestBodyTruncated, true);
  assert.ok(wellFormed(JSON.parse(JSON.stringify(shown)).responseBody));
  const small = sample({ responseBody: "ok", requestBody: "a=1" });
  assert.equal(bridgeSample(small), small);
});

test("the bridge gets no upload or image bytes, only what they were", () => {
  const shown = bridgeSample(sample({ requestBodyBase64: "AAAA".repeat(1000), requestBodySize: 3000, responseImage: { mimeType: "image/png", size: 9, base64: "iVBOR" } }));
  assert.equal("requestBodyBase64" in shown, false);
  assert.equal(shown.requestBodyBinaryOmitted, true);
  assert.equal(shown.requestBodySize, 3000);
  assert.deepEqual(shown.responseImage, { mimeType: "image/png", size: 9 });
});
