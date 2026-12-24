import test from "node:test";
import assert from "node:assert/strict";
import { visit, type Navigation } from "../src/lib/editor-navigation.ts";
import { formatFile } from "../src/lib/format-file.ts";

test("navigation distinguishes steps in a file and trims forward history only for new destinations", () => {
  const file = "flows/main.ts";
  const first = { file, uid: 1 };
  let history: Navigation = { places: [], index: -1 };
  for (const place of [{ file: "" }, first, { file, uid: 2 }]) history = visit(history, place);
  assert.equal(history.index, 2);
  const back = { ...history, index: 1 };
  assert.equal(visit(back, first), back);
  const next = visit(back, { file: "data.csv" });
  assert.deepEqual(next.places, [{file:""}, first, { file:"data.csv" }]);
  assert.equal(next.index, 2);
});

test("formatting uses TypeScript syntax, maps the caret and rejects incomplete edits", async () => {
  const source = 'const item:{sku:string}={sku:"sample"}';
  const result = await formatFile(source, source.indexOf("sample"));
  assert.equal(result.formatted, 'const item: { sku: string } = { sku: "sample" };\n');
  assert.equal(result.cursorOffset, result.formatted.indexOf("sample"));
  await assert.rejects(formatFile("const missing = {", 0));
});
