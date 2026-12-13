import test from "node:test";
import assert from "node:assert/strict";
import { elementReference } from "../src/lib/element-agent.ts";
import { sourceRevision, type TypeScriptNode } from "../src/lib/typescript-plan.ts";

const text = '// 漢字\r\nawait vu.get("/cart", {\r\n  name: "Cart"\r\n});\r\n// next';
const start = text.indexOf("await"), end = text.indexOf(";") + 1;
const node: TypeScriptNode = {
  kind: "request", label: "Cart", line: 2, detail: "", path: [], children: [],
  source: { start, end, revision: sourceRevision(text) },
};
const file = "flows/browse.ts";
const bytes = (at: number) => String(Buffer.byteLength(text.slice(0, at)));
const sample = { kind: "request", status: 403, ms: 14, responseBody: "private", sourcePath: ["@ts", file, bytes(start), bytes(end)] };

test("UI questions include the element, field, parent, exact source and matching validation summary", () => {
  const ref = elementReference(node, file, text, "Browse", "Path = /cart", [
    sample, {...sample, status: 200, sourcePath: ["@ts", "other.ts", bytes(start), bytes(end)]},
  ]);
  assert.equal(ref.location, "flows/browse.ts:2-4");
  assert.match(ref.context, /Element: request · Cart\nParent: Browse\nField: Path = \/cart/);
  assert.match(ref.context, /HTTP 403 · 14 ms/);
  assert.ok(ref.context.endsWith(text.slice(start, end)));
  assert.doesNotMatch(ref.context, /private|next/);
});

test("stale elements cannot send the wrong code", () => {
  assert.throws(() => elementReference(node, file, "// moved\n" + text, "", "", []), /changed/);
});

test("large UI context leaves room for a 2000 character question", () => {
  const long = "界".repeat(30000);
  const large = {...node, label:long, source:{start:0, end:long.length, revision:sourceRevision(long)}};
  const {context} = elementReference(large, long, long, long, long, []);
  assert.ok(Buffer.byteLength(context) + 6002 <= 32768);
  assert.doesNotMatch(context, /validation/);
});
