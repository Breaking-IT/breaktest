import { test } from "node:test";
import assert from "node:assert/strict";
import { parse } from "yaml";
import { typescriptOutline } from "../src/lib/typescript-plan.ts";
import { formModel, applyForm, jsonOfText } from "../src/lib/typescript-forms.ts";

const wrap = (call: string, extra = "") => `import { flow } from "breaktest";
${extra}export default flow({ name: "F" }, async (vu) => {
  ${call}
});`;
const all = (nodes: any[]): any[] => nodes.flatMap((n) => [n, ...all(n.children)]);
const request = (text: string) => all(typescriptOutline(text).outline).find((n) => n.kind === "request");
const body = (text: string) => parse(formModel(text, request(text))!.yaml).flows.flow.steps[0].request.body;
const edit = (text: string, change: (b: any, r: any) => void) => {
  const model = formModel(text, request(text))!, plan = parse(model.yaml), r = plan.flows.flow.steps[0].request;
  change(r.body, r);
  return applyForm(text, text, request(text), JSON.stringify(plan));
};
const JSON_TYPE = `headers: { "content-type": "application/json" }`;

test("a json option is a JSON body in the form and is written back as json", () => {
  const text = wrap(`await vu.post("/api/cart/quote", { ${JSON_TYPE}, json: { shippingMethod: "standard", items: [{ productId: 1, quantity: 1 }] } });`);
  assert.deepEqual(body(text), { json: { shippingMethod: "standard", items: [{ productId: 1, quantity: 1 }] } });
  const next = edit(text, (b) => { b.json.shippingMethod = "express"; });
  assert.ok(next.includes(`json: { shippingMethod: "express", items: [{ productId: 1, quantity: 1 }] }`) && !next.includes("body:"), next);
});

test("a text body of a JSON request is shown as JSON and stays text when it is edited", () => {
  const written = `{"shippingMethod":"standard","items":[{"productId":1,"quantity":1}]}`;
  const text = wrap(`await vu.post("/api/cart/quote", { ${JSON_TYPE}, body: ${JSON.stringify(written)} });`);
  assert.deepEqual(body(text), { json: JSON.parse(written) });
  // Nothing edited in the body: the source stays as it is, also when something else changes.
  assert.equal(edit(text, () => {}), text);
  assert.ok(edit(text, (_b, r) => { r.name = "Quote"; }).includes(`body: ${JSON.stringify(written)}`));
  // Edited JSON is text again, in the same layout.
  const next = edit(text, (b) => { b.json.items[0].quantity = 2; });
  assert.ok(next.includes(`body: ${JSON.stringify(written.replace('"quantity":1', '"quantity":2'))}`) && !next.includes("json:"), next);
  // Changing the type writes that type; Text writes text.
  const asText = edit(text, (_b, r) => { r.body = "plain"; });
  assert.ok(asText.includes(`body: "plain"`) && !asText.includes("json:"), asText);
});

test("an indented text body is edited as indented text", () => {
  const written = `{\n  "a": 1,\n  "b": 2\n}`;
  const text = wrap(`await vu.post("/x", { ${JSON_TYPE}, body: ${JSON.stringify(written)} });`);
  assert.deepEqual(body(text), { json: { a: 1, b: 2 } });
  assert.ok(edit(text, (b) => { b.json.a = 5; }).includes(`body: ${JSON.stringify(written.replace("1", "5"))}`));
});

test("the content type comes from the request or from a header set of the file", () => {
  const set = `const api = { "content-type": "application/vnd.api+json", accept: "*/*" };\nconst more = { ...api };\n`;
  const viaSet = wrap(`await vu.post("/x", { headers: { ...more }, body: "{\\"a\\":1}" });`, set);
  assert.deepEqual(body(viaSet), { json: { a: 1 } });
  const own = wrap(`await vu.post("/x", { headers: { ...more, "Content-Type": "text/plain" }, body: "{\\"a\\":1}" });`, set);
  assert.equal(body(own), `{"a":1}`);
  assert.equal(body(wrap(`await vu.post("/x", { headers: { "content-type": "application/json; charset=utf-8" }, body: "{\\"a\\":1}" });`)).json.a, 1);
});

test("only exact JSON of a JSON request is shown as JSON", () => {
  for (const [type, text] of [["text/plain", `{"a":1}`], ["application/x-www-form-urlencoded", `{"a":1}`], ["application/json", `{"a":1,}`], ["application/json", `{"a":1,"a":2}`],
    ["application/json", `{"n":12345678901234567890}`], ["application/json", `{"n":1.0}`], ["application/json", `"text"`], ["application/json", `{"a":1} trailing`]]) {
    const source = wrap(`await vu.post("/x", { headers: { "content-type": ${JSON.stringify(type)} }, body: ${JSON.stringify(text)} });`);
    assert.equal(body(source), text, `${type} ${text}`);
  }
  // No content type: the type stays Text, as it is sent.
  assert.equal(body(wrap(`await vu.post("/x", { body: "{\\"a\\":1}" });`)), `{"a":1}`);
  assert.equal(jsonOfText(`[1, 2]`) !== undefined, true);
  assert.equal(jsonOfText(`{"a" : "x y"}`) !== undefined, true);
});

test("variables inside a JSON text body are kept as written", () => {
  const text = wrap("await vu.post(\"/x\", { " + JSON_TYPE + ", body: `{\"token\":\"${vu.vars.token}\",\"n\":1}` });");
  assert.deepEqual(body(text), { json: { token: "${vu.vars.token}", n: 1 } });
  assert.equal(edit(text, () => {}), text);
});
