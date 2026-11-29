import assert from "node:assert/strict";
import test from "node:test";
import { BODY_PAGE, bodyPage, cutText, looksBinary, responseViewFormat } from "../src/lib/response-view.ts";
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

test("a large body is cut into parts that add up to it", () => {
  const small = "x".repeat(BODY_PAGE);
  assert.deepEqual(bodyPage(small, 0), { text: small, from: 0, pages: 1 });
  const body = "a".repeat(BODY_PAGE) + "b".repeat(BODY_PAGE) + "c".repeat(10);
  assert.equal(bodyPage(body, 0).pages, 3);
  assert.equal([0, 1, 2].map((page) => bodyPage(body, page).text).join(""), body);
  assert.deepEqual(bodyPage(body, 2), { text: "c".repeat(10), from: 2 * BODY_PAGE, pages: 3 });
  // A page past the end (the body got shorter: another view of it) is the last one.
  assert.equal(bodyPage(body, 9).from, 2 * BODY_PAGE);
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
