// The request option `id`: reading it in the outline, forms and
// recording lookups, the places that keep it in step, and the duplicate warning.
import { test } from "node:test";
import assert from "node:assert/strict";
import { typescriptOutline, duplicateTypeScriptStep, dropRequestId, requestIds } from "../src/lib/typescript-plan.ts";
import { formModel } from "../src/lib/typescript-forms.ts";
import { duplicateIds, withTypeScript } from "../src/lib/typescript-backend.ts";
import type { Backend } from "../src/lib/backend.ts";

test("TypeScript: id lists and drops leave other id keys alone", () => {
  const text = `import { flow } from "breaktest";
export const main = flow({ name: "Shop" }, async (vu) => {
    await vu.get("/token", { name: "Token", id: "api-token", extract: { id: { from: "body", jsonpath: "$.id" } }, json: { id: 7, other: "kept" } });
    await vu.post("/api/checkout", { name: "Pay", id: "post-api-checkout" });
    await vu.get("/old", { id: "old1", name: "Old" });
    const id = 5;
    await vu.get("/x", { id: "x" }); // recorded
});
`;
  assert.deepEqual(requestIds(text), ["api-token", "post-api-checkout", "old1", "x"]);
  const dropped = dropRequestId(text, "old1", false);
  assert.deepEqual(requestIds(dropped), ["api-token", "post-api-checkout", "x"]);
  const other = dropRequestId(text, "api-token", false);
  assert.match(other, /extract: \{ id: \{ from: "body", jsonpath: "\$\.id" \} \}, json: \{ id: 7, other: "kept" \}/, "an id inside an option is no request id");
  assert.match(dropRequestId(text, "x", false), /await vu\.get\("\/x", \{\s*\}\); \/\/ recorded/);
});

const TS = `import { flow } from "breaktest";
export default flow({ name: "Shop" }, async (vu) => {
    await vu.get("/new", { name: "New", id: "api-new" });
    await vu.post("/both", { name: "Both", id: "wins", json: { id: "body-id", rec: "body-rec" } });
    await vu.get("/none", { name: "None" });
});`;
const all = (nodes: any[]): any[] => nodes.flatMap((n) => [n, ...all(n.children)]);
const pick = (text: string, label: string) => all(typescriptOutline(text).outline).find((n) => n.label === label);

test("TypeScript: the outline node's rec is filled from id", () => {
  assert.deepEqual(["New", "Both", "None"].map((l) => pick(TS, l).rec), ["api-new", "wins", undefined]);
});

test("TypeScript: the form shows id as a field, in the recorder's place", () => {
  const fields = (label: string) => { const m = formModel(TS, pick(TS, label))!; return (m.data as any).request; };
  assert.equal(fields("New").id, "api-new");
});

test("TypeScript: a duplicate changes the id of the request, not ids inside its body", () => {
  const { text } = duplicateTypeScriptStep(TS, TS, pick(TS, "Both"));
  assert.equal(text.split('id: "wins"').length, 2);
  assert.equal(text.split('id: "body-id"').length, 3);
  assert.equal(typescriptOutline(text).diagnostics.length, 0);
});

test("TypeScript: two call sites with one id are a warning naming both places", async () => {
  const files: Record<string, string> = {
    "/p/flow.ts": `import {flow} from "breaktest"; import {home} from './home';\nexport default flow({name:'Shop'},async vu=>{\n  await home(vu); await home(vu);\n  for (let i=0;i<2;i++) await vu.get('/a',{id:'a'});\n  await vu.get('/b',{id:'home'});\n  await vu.post('/c',{json:{id:'home'}});\n});`,
    "/p/home.ts": `export async function home(vu) { await vu.get('/home',{id:'home'}); }`,
  };
  const checked = await withTypeScript({ readFile: async (p: string) => files[p] ?? Promise.reject(new Error("missing")) } as Backend).check("/p/flow.ts", {});
  const warnings = checked.diagnostics.filter((d) => d.code === "duplicate-id");
  assert.equal(warnings.length, 1, JSON.stringify(checked.diagnostics));
  assert.equal(warnings[0].severity, "warning");
  assert.deepEqual([warnings[0].file, warnings[0].line], ["/p/home.ts", 1]);
  assert.match(warnings[0].message, /`home` is also used at flow\.ts:5/);
  assert.deepEqual(duplicateIds([], "/p/flow.ts", "/p"), []);
});

test("a request copy avoids existing file and project ids, including copies of copies", () => {
  const first = duplicateTypeScriptStep(TS, TS, pick(TS, "Both"), ["wins-copy"]);
  const copy = all(typescriptOutline(first.text).outline).find(n => n.rec === "wins-copy-2");
  assert.ok(copy);
  const next = duplicateTypeScriptStep(first.text, first.text, copy, ["wins-copy"]);
  assert.deepEqual(requestIds(next.text), ["api-new", "wins", "wins-copy-2", "wins-copy-3"]);
});
