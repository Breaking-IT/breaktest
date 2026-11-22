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

test("body flags include nested JSON keys and expressions, excluding other request fields", () => {
  const text = `await vu.post("/ticket", {name: "ticket", headers: {ticket: "ticket"}, json: {
    tickets: [{ "ticketNumber": randomTicketNumber() }]
  }});
  await vu.request("POST", "/", {json: {tickets: []}});
  await vu.get("/ticket");`;
  const query: Parameters<typeof search>[1] = {scope:"bodies", term:"ticket", regex:false, word:false, exact:false};
  const matches = search(indexSource(text, "flow.ts", "flag"), query);
  assert.deepEqual(matches.map(m => m.value), ["ticket","ticket","Ticket","ticket"]);
  assert.equal(search(indexSource(text, "flow.ts"), query).length, 0);
});

test("searching headers and query parameters visits each value once in source order", () => {
  const text = 'await vu.post("/needle", {headers: {needle:"needle"}, query: {needle:"needle"}, json: {value:"needle"}});';
  const matches = search(indexSource(text,"flow.ts"), {scope:["headers","parameters"], term:"needle", word:false, exact:true, regex:false});
  assert.equal(replaceMatches(text,matches,"new",false),text.replaceAll('needle:"needle"','needle:"new"'));
});
