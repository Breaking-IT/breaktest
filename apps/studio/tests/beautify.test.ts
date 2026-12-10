import { test } from "node:test";
import assert from "node:assert/strict";
import ts from "typescript";
import { beautify, layoutJson, layoutXml, type Beautified } from "../src/lib/beautify.ts";

/** `doc` after Beautify on `selected` (its first occurrence; a number is a cursor). */
const run = (doc: string, selected: string | number, code = true) => {
  const from = typeof selected === "number" ? selected : doc.indexOf(selected);
  assert.ok(from >= 0, `${selected} is in the document`);
  const to = typeof selected === "number" ? selected : from + selected.length;
  return beautify(doc, from, to, code);
};
const apply = (doc: string, result: ReturnType<typeof beautify>) => {
  assert.ok("insert" in result, "reason" in result ? result.reason : "");
  const { from, to, insert } = result as Beautified;
  return doc.slice(0, from) + insert + doc.slice(to);
};
const flow = (line: string) => `import { flow } from "breaktest";
export default flow({ name: "Checkout" }, async (vu) => {
  const id = vu.var("id");
  ${line}
});`;
/** The value a string or template literal in `code` evaluates to, `${…}` as written. */
const stringValue = (code: string) => {
  const file = ts.createSourceFile("x.ts", code, ts.ScriptTarget.Latest, true);
  let value: string | undefined;
  file.forEachChild(function visit(node) {
    if (value === undefined && (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) && node.parent && ts.isPropertyAssignment(node.parent) && node.parent.name.getText(file) === "body") value = node.text;
    else if (value === undefined && ts.isTemplateExpression(node) && node.parent && ts.isPropertyAssignment(node.parent)) value = node.head.text + node.templateSpans.map((s) => `\${${s.expression.getText(file)}}${s.literal.text}`).join("");
    else node.forEachChild(visit);
  });
  return value;
};

test("one-line JSON is indented by two spaces, from the indentation of its line", () => {
  const doc = `{\n  "cart": {"items":[{"sku":"A-1","qty":2}],"total":12.50,"note":null,"empty":{}}\n}`;
  const result = run(doc, `{"items":[{"sku":"A-1","qty":2}],"total":12.50,"note":null,"empty":{}}`, false);
  assert.equal(apply(doc, result), `{
  "cart": {
    "items": [
      {
        "sku": "A-1",
        "qty": 2
      }
    ],
    "total": 12.50,
    "note": null,
    "empty": {}
  }
}`);
  assert.equal((result as Beautified).what, "JSON");
});

test("JSON keeps the order of its keys, the spelling of its numbers and its escapes", () => {
  assert.equal(layoutJson(`{"2":1,"1":1e3,"s":"a\\u0041\\n"}`), `{\n  "2": 1,\n  "1": 1e3,\n  "s": "a\\u0041\\n"\n}`);
  assert.equal(layoutJson(`{"a":1,}`), null);
  assert.equal(layoutJson(`"just a string"`), null);
});

test("with nothing selected, a JSON file is laid out whole", () => {
  const doc = `{"name":"shop","tags":["a","b"]}\n`;
  assert.equal(apply(doc, beautify(doc, 5, 5, false)), `{\n  "name": "shop",\n  "tags": [\n    "a",\n    "b"\n  ]\n}\n`);
});

test("an object literal of a flow gets a property per line and keeps what it means", () => {
  const literal = "{ name: 'shop', items: [1, 2, { label: `item ${id}` },], ...defaults, total: price * 2 }";
  const doc = flow(`await vu.post("/api/cart", { json: ${literal} });`);
  const result = run(doc, literal);
  assert.equal(apply(doc, result), flow(`await vu.post("/api/cart", { json: {
    name: 'shop',
    items: [
      1,
      2,
      {
        label: \`item \${id}\`
      },
    ],
    ...defaults,
    total: price * 2
  } });`));
  assert.equal((result as Beautified).what, "object");
});

test("with the cursor in an object literal, the innermost one that changes is laid out", () => {
  const doc = flow(`await vu.post("/api/cart", { headers: { accept: "application/json" }, json: { sku: "A-1", qty: 2 } });`);
  assert.equal(apply(doc, run(doc, doc.indexOf("qty"))), flow(`await vu.post("/api/cart", { headers: { accept: "application/json" }, json: {
    sku: "A-1",
    qty: 2
  } });`));
  // Outside any object, array or string, there is nothing to lay out.
  assert.ok("reason" in run(doc, doc.indexOf("const id")));
});

test("JSON in a string becomes a template literal with the same JSON laid out", () => {
  const body = JSON.stringify(JSON.stringify({ items: [{ sku: "A-1", qty: 2 }], note: 'say "hi" `now` ${not a part}\\' }));
  const doc = flow(`await vu.post("/api/cart", { headers: { "content-type": "application/json" }, body: ${body} });`);
  // Selecting the string, its text, or just putting the cursor in it does the same.
  for (const selected of [body, body.slice(1, -1), doc.indexOf("qty")]) {
    const next = apply(doc, run(doc, selected));
    assert.match(next, /body: `\{\n    "items": \[/);
    const value = stringValue(next)!;
    assert.deepEqual(JSON.parse(value), JSON.parse(JSON.parse(body)), next);
    assert.equal(value.replace(/\s+/g, ""), JSON.parse(body).replace(/\s+/g, ""));
  }
  // Part of the string is not enough: the result would not be a string any more.
  assert.match((run(doc, `items\\"`) as { reason: string }).reason, /whole string/);
});

test("a template literal keeps its ${} parts where they were", () => {
  const doc = flow("await vu.post(\"/api/cart\", { body: `{\"id\":${id},\"name\":\"${vu.var(\"name\")}\",\"tags\":[\"a\"]}` });");
  assert.equal(apply(doc, run(doc, doc.indexOf("tags"))), flow(`await vu.post("/api/cart", { body: \`{
    "id": \${id},
    "name": "\${vu.var("name")}",
    "tags": [
      "a"
    ]
  }\` });`));
});

test("XML is laid out an element per line; elements with text stay as they are", () => {
  assert.equal(layoutXml(`<?xml version="1.0"?><s:Envelope xmlns:s="urn:x"><s:Body><m>hi <i>you</i></m><n/><o a="1>2"></o></s:Body></s:Envelope>`), `<?xml version="1.0"?>
<s:Envelope xmlns:s="urn:x">
  <s:Body>
    <m>hi <i>you</i></m>
    <n/>
    <o a="1>2"></o>
  </s:Body>
</s:Envelope>`);
  assert.equal(layoutXml(`<a><b></a>`), null);
  const doc = flow(`await vu.post("/soap", { body: '<a><b>1</b></a>' });`);
  assert.equal(apply(doc, run(doc, doc.indexOf("<b>"))), flow("await vu.post(\"/soap\", { body: `<a>\n    <b>1</b>\n  </a>` });"));
});

test("what cannot be laid out safely is not offered, with the reason", () => {
  const doc = flow(`await vu.post("/api/cart", { json: { sku: "A-1", /* keep */ qty: 2 }, body: "plain text" });`);
  assert.match((run(doc, `{ sku: "A-1", /* keep */ qty: 2 }`) as { reason: string }).reason, /comments/);
  assert.ok("reason" in run(doc, `vu.post("/api/cart"`));
  assert.ok("reason" in run(doc, `"plain text"`));
  assert.ok("reason" in run(doc, `{ sku: "A-1"`));
  const holes = flow(`const list = [1, , 2];`);
  assert.match((run(holes, `[1, , 2]`) as { reason: string }).reason, /empty slots/);
  assert.ok("reason" in run("a,b,c\n1,2,3", 0, false));
  assert.match((run(`{\n  "a": 1\n}`, 0, false) as { reason: string }).reason, /Already/);
  // A tagged template is left alone: its tag sees the text as written.
  const tagged = flow("const q = String.raw`{\"a\":1}`;");
  assert.match((run(tagged, tagged.indexOf('"a"')) as { reason: string }).reason, /tagged/);
});
