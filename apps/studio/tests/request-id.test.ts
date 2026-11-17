// The request option `id` (the old `rec` stays readable): hiding it in YAML, reading it in the
// outline, forms, recording lookups and the places that keep it in step, and the duplicate warning.
import { test } from "node:test";
import assert from "node:assert/strict";
import { parse, parseDocument } from "yaml";
import { hiddenSpans, withoutRecordingIds } from "../src/lib/yaml-rec.ts";
import { dropRec, dropRecId, recIds } from "../src/lib/recorded.ts";
import { typescriptOutline, duplicateTypeScriptStep } from "../src/lib/typescript-plan.ts";
import { formModel } from "../src/lib/typescript-forms.ts";
import { duplicateIds, withTypeScript } from "../src/lib/typescript-backend.ts";
import { locateRequest } from "../src/lib/response-actions.ts";
import { searchPlan, type SearchOptions } from "../src/lib/search-plan.ts";
import type { Backend } from "../src/lib/backend.ts";

const YAML = `name: Shop
variables:
  id: not-an-id
flows:
  main:
    steps:
      - request:
          name: Token
          useHeaders: [common]
          id: api-token
          extract:
            token: {json: $.token}
            id: {json: $.id}
          body:
            json: {id: 7, rec: "kept"}
      - request: {name: Pay, method: POST, path: /api/checkout, id: post-api-checkout, useHeaders: [client]}
      - request: {rec: old1, name: Old}
      - set: {id: 5}
      - request:
          path: /x
          id: x # recorded
`;

test("YAML: id lines of requests are hidden like rec ones, other id keys are not", () => {
  const out = withoutRecordingIds(YAML, hiddenSpans(YAML));
  assert.ok(!/id: (api-token|post-api-checkout)|rec: old1|id: x/.test(out), out);
  assert.match(out, /variables:\n  id: not-an-id/);
  assert.match(out, /id: \{json: \$\.id\}/);
  assert.match(out, /json: \{id: 7, rec: "kept"\}/);
  assert.match(out, /- set: \{id: 5\}/);
  assert.match(out, /\{name: Pay, method: POST, path: \/api\/checkout, useHeaders: \[client\]\}/);
  assert.match(out, /\{name: Old\}/);
  assert.match(out, /path: \/x\n$/);
  // The same plan without the ids.
  const strip = (v: unknown): unknown => Array.isArray(v) ? v.map(strip) : v && typeof v === "object" ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, strip(x)])) : v;
  assert.equal(parse(out).flows.main.steps[0].request.id, undefined);
  assert.equal(parse(out).variables.id, "not-an-id");
  assert.ok(strip(parse(out)));
});

test("YAML: search does not find a hidden id, but finds other id keys", () => {
  const options: SearchOptions = { query: "api-token", regex: false, caseSensitive: false, scope: [], areas: [], rowField: "both", types: [], byType: false };
  assert.equal(searchPlan(YAML, [], options).length, 1);
  assert.equal(searchPlan(YAML, [], { ...options, hideRecordingIds: true }).length, 0);
  assert.equal(searchPlan(YAML, [], { ...options, query: "not-an-id", hideRecordingIds: true }).length, 1);
});

test("YAML: id lists and drops read both spellings and leave other keys alone", () => {
  assert.deepEqual(recIds(YAML), ["api-token", "post-api-checkout", "old1", "x"]);
  const dropped = dropRecId(YAML, "old1", false);
  assert.ok(!dropped.includes("old1") && dropped.includes("api-token"));
  const other = dropRecId(YAML, "api-token", false);
  assert.ok(!other.includes("api-token") && other.includes("id: not-an-id") && other.includes("json: {id: 7"));
  const doc = parseDocument("a:\n  - request: {path: /a, id: a-1}\n  - request: {path: /b, rec: b-1, body: {json: {id: 1}}}\n");
  dropRec(doc.contents);
  assert.deepEqual((doc.toJS() as any).a.map((s: any) => s.request), [{ path: "/a" }, { path: "/b", body: { json: { id: 1 } } }]);
});

const TS = `import { flow } from "breaktest";
export default flow({ name: "Shop" }, async (vu) => {
    await vu.get("/new", { name: "New", id: "api-new" });
    await vu.get("/old", { name: "Old", rec: "old-id" });
    await vu.post("/both", { name: "Both", id: "wins", rec: "loses", json: { id: "body-id", rec: "body-rec" } });
    await vu.get("/none", { name: "None" });
});`;
const all = (nodes: any[]): any[] => nodes.flatMap((n) => [n, ...all(n.children)]);
const pick = (text: string, label: string) => all(typescriptOutline(text).outline).find((n) => n.label === label);

test("TypeScript: the outline node's rec is filled from id or from the old rec", () => {
  assert.deepEqual(["New", "Old", "Both", "None"].map((l) => pick(TS, l).rec), ["api-new", "old-id", "wins", undefined]);
});

test("TypeScript: the form shows id and rec as fields, in the recorder's place", () => {
  const fields = (label: string) => { const m = formModel(TS, pick(TS, label))!; return parse(m.yaml).flows.flow.steps[0].request; };
  assert.equal(fields("New").id, "api-new");
  assert.equal(fields("Old").rec, "old-id");
});

test("TypeScript: a duplicate drops id and rec of the request, not ids inside its body", () => {
  const { text } = duplicateTypeScriptStep(TS, TS, pick(TS, "Both"));
  assert.equal(text.split('id: "wins"').length, 2);
  assert.equal(text.split('rec: "loses"').length, 2);
  assert.equal(text.split('id: "body-id"').length, 3);
  assert.equal(typescriptOutline(text).diagnostics.length, 0);
});

test("TypeScript: two call sites with one id are a warning naming both places", async () => {
  const files: Record<string, string> = {
    "/p/flow.ts": `import {flow} from "breaktest"; import {home} from './home';\nexport default flow({name:'Shop'},async vu=>{\n  await home(vu); await home(vu);\n  for (let i=0;i<2;i++) await vu.get('/a',{id:'a'});\n  await vu.get('/b',{rec:'home'});\n  await vu.post('/c',{json:{id:'home'}});\n});`,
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

test("a sample's request is found by its id or old rec in a YAML plan", () => {
  const plan = `flows:\n  f:\n    steps:\n      - request: {name: A, path: /a, id: a-1}\n      - request: {name: B, path: /b, rec: b-1}\n`;
  const at = (i: number) => ["flows", "f", "steps", String(i), "request"];
  assert.deepEqual(locateRequest(plan, at(1), { name: "Q", rec: "a-1" }), { ok: true, path: at(0) });
  assert.deepEqual(locateRequest(plan, at(0), { name: "Q", rec: "b-1" }), { ok: true, path: at(1) });
});
