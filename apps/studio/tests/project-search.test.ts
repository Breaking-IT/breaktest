import test from "node:test";
import assert from "node:assert/strict";
import {
  indexSource,
  replaceMatches,
  search,
  type Scope,
} from "../src/lib/project-search.ts";
const source =
  "export default flow({ name: 'token' }, async vu => { const token = 1; await vu.post(`/token/${token}/token`, {headers: {token:'token'},json:{token:'token'}}); });";
test("scoped replacements edit the literal text and leave template expressions and keys alone", () => {
  const index = indexSource(source, "f.ts");
  for (const [scope, count] of [
    ["urls", 2],
    ["headers", 1],
    ["bodies", 1],
    ["names", 1],
  ] as [Scope, number][]) {
    const matches = search(index, {
      scope,
      term: "(token)",
      regex: true,
      word: true,
      exact: true,
    });
    assert.equal(matches.length, count, scope);
    const after = replaceMatches(source, matches, "x-$1", true);
    assert.equal(after.split("x-token").length - 1, count);
    assert.ok(after.includes("${token}"));
  }
});
