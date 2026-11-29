import assert from "node:assert/strict";
import test from "node:test";
import { BODY_PAGE, bodyPage, looksBinary, responseViewFormat } from "../src/lib/response-view.ts";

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
  assert.equal(responseViewFormat(large, "text/plain"), null);
  assert.equal(responseViewFormat('{"a":1}', "text/plain"), "json");
  assert.equal(responseViewFormat('{"a":', "application/json"), null);
});
