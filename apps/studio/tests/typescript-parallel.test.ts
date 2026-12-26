import { test } from "node:test";
import assert from "node:assert/strict";
import { toggleTypeScriptStep, typescriptOutline, removeTypeScriptStep, duplicateTypeScriptStep, addTypeScriptStep, moveTypeScriptStep, extractTypeScriptTransaction, editTypeScriptProperty, nodeFrom } from "../src/lib/typescript-plan.ts";
import { formModel, applyForm } from "../src/lib/typescript-forms.ts";
import { createTsService, virtualName } from "../src/lib/ts-service.ts";
import { diskDeclarations } from "./support/declarations.ts";

// Both spellings of a branch of `vu.parallel`: a request written in the array, and a callback.
const source = `import { flow } from "breaktest";
const api = { accept: "*/*" };
export default flow({ name: "Shop" }, async (vu) => {
    await vu.get("/", { name: "Home", id: "home" });
    await vu.transaction("Open", async () => {
        await vu.parallel([
            vu.get("/api/config", { id: "api-config", headers: { ...api } }),
            vu.get("/api/menu", { name: "Menu", after(response, sample) { if (response.status !== 200) sample.fail("menu"); } }),
            () => vu.get("/old", { name: "Old" }),
            async () => {
                await vu.get("/first", { name: "First" });
                await vu.get("/second", { name: "Second" });
            },
        ], { concurrency: 2 });
    });
    await vu.get("/end", { name: "End" });
});`;
const all = (nodes: any[]): any[] => nodes.flatMap((n) => [n, ...all(n.children)]);
const nodes = (text: string) => all(typescriptOutline(text).outline);
const pick = (text: string, label: string) => nodes(text).find((n) => n.label === label);
const clean = (text: string) => assert.equal(typescriptOutline(text).diagnostics.length, 0, text);
const parallel = (text: string) => nodes(text).find((n) => n.kind === "parallel");
const branches = (text: string) => parallel(text).children.map((n: any) => n.kind === "group" ? n.children.map((c: any) => c.label) : n.label);

test("a request written in a parallel array is a step of the outline, beside callback branches", () => {
  clean(source);
  assert.deepEqual(branches(source), ["GET /api/config", "Menu", "Old", ["First", "Second"]]);
  const config = pick(source, "GET /api/config"), menu = pick(source, "Menu");
  assert.equal(config.kind, "request");
  assert.equal(config.rec, "api-config");
  assert.equal(source.slice(config.source.start, config.source.end), 'vu.get("/api/config", { id: "api-config", headers: { ...api } })');
  assert.equal(menu.children[0].label, "After response");
  assert.equal(pick(source, "Old").unit && source.slice(pick(source, "Old").unit.start, pick(source, "Old").unit.end), '() => vu.get("/old", { name: "Old" })');
});

test("forms read and edit a request written in the array as any request", () => {
  const model = formModel(source, pick(source, "GET /api/config"))!;
  assert.equal(model.kind, "request");
  const node = pick(source, "GET /api/config"), plan = structuredClone(model.data) as any, item = plan;
  assert.deepEqual(item.request, { path: "/api/config", id: "api-config", useHeaders: ["api"] });
  item.request.name = "Config";
  const renamed = applyForm(source, source, node, plan);
  clean(renamed);
  assert.equal(renamed, source.replace('vu.get("/api/config", { id: "api-config",', 'vu.get("/api/config", { name: "Config", id: "api-config",'));
  const property = editTypeScriptProperty(source, source, pick(source, "Menu"), "name", '"Navigation"');
  assert.ok(property.includes('            vu.get("/api/menu", { name: "Navigation", after('), property);
});

test("moving a request into a parallel writes it in the array; out of it, as a statement", () => {
  const into = moveTypeScriptStep(source, source, pick(source, "End"), pick(source, "Menu"), "after");
  clean(into.text);
  assert.deepEqual(branches(into.text), ["GET /api/config", "Menu", "End", "Old", ["First", "Second"]]);
  assert.ok(into.text.includes('\n            vu.get("/end", { name: "End" }),\n            () => vu.get("/old"'), into.text);
  assert.ok(!into.text.includes("() => vu.get(\"/end\""));
  assert.equal(nodeFrom(typescriptOutline(into.text).outline, "", into.at, "request")?.label, "End");
  const inside = moveTypeScriptStep(source, source, pick(source, "Home"), parallel(source), "inside");
  clean(inside.text);
  assert.ok(inside.text.includes('\n            vu.get("/", { name: "Home", id: "home" }),\n        ], { concurrency: 2 });'), inside.text);
  const out = moveTypeScriptStep(source, source, pick(source, "GET /api/config"), pick(source, "End"), "before");
  clean(out.text);
  assert.ok(out.text.includes('    });\n    await vu.get("/api/config", { id: "api-config", headers: { ...api } });\n    await vu.get("/end"'), out.text);
  assert.deepEqual(branches(out.text), ["Menu", "Old", ["First", "Second"]]);
  // And back: the same text as at the start.
  const back = moveTypeScriptStep(out.text, out.text, pick(out.text, "GET /api/config"), pick(out.text, "Menu"), "before");
  assert.equal(back.text, source);
  // A callback branch moved out is a statement too; a step of a branch of more is a request.
  const old = moveTypeScriptStep(source, source, pick(source, "Old"), pick(source, "End"), "after");
  clean(old.text);
  assert.ok(old.text.includes('await vu.get("/end", { name: "End" });\n    await vu.get("/old", { name: "Old" });'), old.text);
  const first = moveTypeScriptStep(source, source, pick(source, "First"), pick(source, "Menu"), "before");
  clean(first.text);
  // The branch left with one step shows as that step, and stays written as it was.
  assert.deepEqual(branches(first.text), ["GET /api/config", "First", "Menu", "Old", "Second"]);
  assert.ok(first.text.includes('async () => {\n                await vu.get("/second", { name: "Second" });\n            },'), first.text);
  assert.ok(first.text.includes('\n            vu.get("/first", { name: "First" }),\n            vu.get("/api/menu"'), first.text);
});

test("moving within the array keeps each branch as it is written", () => {
  const moved = moveTypeScriptStep(source, source, pick(source, "GET /api/config"), pick(source, "Old"), "after");
  clean(moved.text);
  assert.deepEqual(branches(moved.text), ["Menu", "Old", "GET /api/config", ["First", "Second"]]);
  assert.ok(moved.text.includes('() => vu.get("/old", { name: "Old" }),\n            vu.get("/api/config"'), moved.text);
  // Into the steps of a branch of more: a statement there.
  const group = parallel(source).children[3];
  const deeper = moveTypeScriptStep(source, source, pick(source, "Menu"), group, "inside");
  clean(deeper.text);
  assert.deepEqual(branches(deeper.text), ["GET /api/config", "Old", ["First", "Second", "Menu"]]);
  assert.ok(deeper.text.includes('                await vu.get("/api/menu", { name: "Menu"'), deeper.text);
});

test("adding in a parallel writes a request in the array and other steps as callbacks", () => {
  const request = addTypeScriptStep(source, source, pick(source, "Menu"), "request", "after");
  clean(request.text);
  assert.ok(request.text.includes('\n            vu.get("/", { name: "New request" }),\n            () => vu.get("/old"'), request.text);
  assert.equal(nodeFrom(typescriptOutline(request.text).outline, "", request.at, "request")?.label, "New request");
  const think = addTypeScriptStep(source, source, pick(source, "GET /api/config"), "think", "before");
  clean(think.text);
  assert.ok(think.text.includes('\n            () => vu.sleep("1s"),\n            vu.get("/api/config"'), think.text);
  const inside = addTypeScriptStep(source, source, parallel(source), "request", "inside");
  clean(inside.text);
  assert.deepEqual(branches(inside.text).at(-1), "New request");
  // A new parallel step starts with a request written in its array.
  const block = addTypeScriptStep(source, source, pick(source, "End"), "parallel", "before");
  clean(block.text);
  assert.match(block.text, /await vu\.parallel\(\[\n +vu\.get\("\/", \{ name: "New branch" \}\),\n +\n +\]\);/);
  assert.equal(nodes(block.text).find((n) => n.label === "New branch")?.kind, "request");
});

test("removing and duplicating a request written in the array", () => {
  const removed = removeTypeScriptStep(source, source, pick(source, "GET /api/config"));
  clean(removed.text);
  assert.deepEqual(branches(removed.text), ["Menu", "Old", ["First", "Second"]]);
  assert.ok(removed.text.includes("await vu.parallel([\n            vu.get(\"/api/menu\""), removed.text);
  const copy = duplicateTypeScriptStep(source, source, pick(source, "GET /api/config"));
  clean(copy.text);
  assert.deepEqual(branches(copy.text), ["GET /api/config", "GET /api/config", "Menu", "Old", ["First", "Second"]]);
  assert.ok(copy.text.includes('vu.get("/api/config", { id: "api-config", headers: { ...api } }),\n            vu.get("/api/config", { id: "api-config-copy", headers: { ...api } }),'), copy.text);
  // The last one, without a trailing comma.
  const last = `import { flow } from "breaktest";\nexport default flow({}, async (vu) => {\n    await vu.parallel([vu.get("/a"), vu.get("/b")]);\n});`;
  const gone = removeTypeScriptStep(last, last, pick(last, "GET /b"));
  assert.ok(gone.text.includes("await vu.parallel([vu.get(\"/a\")]);"), gone.text);
  const twice = duplicateTypeScriptStep(last, last, pick(last, "GET /b"));
  clean(twice.text);
  assert.deepEqual(branches(twice.text), ["GET /a", "GET /b", "GET /b"]);
});

test("a transaction with a parallel of requests is extracted whole; untouched thunks stay", () => {
  const { text } = extractTypeScriptTransaction(source, source, pick(source, "Open"));
  clean(text);
  assert.ok(text.includes('async function open(vu: VU) {\n    await vu.transaction("Open", async () => {\n        await vu.parallel([\n            vu.get("/api/config"'), text);
  assert.ok(text.includes('() => vu.get("/old", { name: "Old" }),'));
  assert.deepEqual(branches(text), ["GET /api/config", "Menu", "Old", ["First", "Second"]]);
});

test("the language service checks the options of a request written in the array, and types its result", () => {
  const service = createTsService(diskDeclarations()), file = virtualName("flow.ts");
  const flow = (code: string) => `import { flow } from "breaktest";\nexport const f = flow({ name: "F" }, async (vu) => {\n${code}\n});\n`;
  service.setFile(file, flow(`    const [a, b] = await vu.parallel([vu.get("/a", { extract: { id: { jsonpath: "$.id" } } }), () => vu.get("/b")]);
    const id: string | undefined = a.extracted.id;
    const status: number = b.status;
    void [id, status];`));
  assert.deepEqual(service.diagnostics(file), []);
  service.setFile(file, flow(`    await vu.parallel([vu.get("/a", { check: 5 })]);`));
  assert.equal(service.diagnostics(file).length, 1);
  service.setFile(file, flow(`    const [a] = await vu.parallel([vu.get("/a")]);\n    a.extracted.missing;`));
  assert.match(service.diagnostics(file)[0]?.message ?? "", /missing/);
  service.setFile(file, flow(`    await vu.parallel([vu.sleep("1s")]);`));
  assert.equal(service.diagnostics(file).length, 1, "a pause is written as a callback");
});

test("disable parallel requests without shifting results, then restore exact source", async () => {
  for (const label of ["GET /api/config", "Menu", "Old", "First"]) {
    const original = source.replaceAll("\n", "\r\n");
    const off = toggleTypeScriptStep(original, original, pick(original, label));
    clean(off.text);
    assert.deepEqual(branches(off.text), branches(original));
    const row = pick(off.text, label);
    assert.equal(row.disabled, "step");
    assert.equal(toggleTypeScriptStep(off.text, off.text, row).text, original);
  }
  const off = toggleTypeScriptStep(source, source, pick(source, "GET /api/config"));
  const calls: string[] = [];
  const vu = {
    get: (url: string) => { calls.push(url); return url; },
    transaction: (_: string, fn: Function) => fn(),
    parallel: async (items: any[]) => {
      const results = await Promise.all(items.map(item => typeof item === "function" ? item() : item));
      assert.deepEqual(results, [undefined, "/api/menu", "/old", undefined]);
    },
  };
  const flow = new Function("flow", off.text.slice(off.text.indexOf("const api")).replace("export default", "return"))((_: unknown, fn: Function) => fn);
  await flow(vu);
  assert.deepEqual(calls, ["/", "/api/menu", "/old", "/first", "/second", "/end"]);
});

test("duplicating a disabled parallel request gives the inactive copy its own id", () => {
  const off = toggleTypeScriptStep(source, source, pick(source, "GET /api/config")).text;
  const copied = duplicateTypeScriptStep(off, off, pick(off, "GET /api/config")).text;
  const [original, copy] = parallel(copied).children;
  assert.equal(original.rec, "api-config");
  assert.equal(copy.rec, "api-config-copy");
  assert.equal(copy.disabled, "step");
  const restored = toggleTypeScriptStep(copied, copied, copy).text;
  assert.equal(parallel(restored).children[0].disabled, "step");
  assert.equal(parallel(restored).children[1].rec, "api-config-copy");
});
