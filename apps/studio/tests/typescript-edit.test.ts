import { test } from "node:test";
import assert from "node:assert/strict";
import { typescriptOutline, removeTypeScriptStep, duplicateTypeScriptStep, addTypeScriptStep, nodeFrom, nodeNear } from "../src/lib/typescript-plan.ts";
import { canRemove, canDuplicate, canInsert, canDisable, toggleEnabled, TS_DISABLE } from "../src/lib/plan-edit.ts";

const source = `import { flow } from "breaktest";
export default flow({ name: "Shop" }, async (vu) => {
    // open the shop
    const home = await vu.get("/", { name: "Home", rec: "r1" }); // landing
    // wait a moment
    await vu.sleep("1s"); // think
    await vu.get("/x", {
        name: "X",
        rec: "r9", // recorded
        headers: { a: "b" },
    });
    await vu.transaction("Checkout", async () => {
        await vu.post("/cart", { json: { id: home.status } });
    });
    await vu.parallel([
        () => vu.get("/a"),
        () => vu.get("/b"),
    ]);
});`;
const all = (nodes: any[]): any[] => nodes.flatMap((n) => [n, ...all(n.children)]);
const nodes = (text: string) => all(typescriptOutline(text).outline);
const pick = (text: string, label: string) => nodes(text).find((n) => n.label === label);
const clean = (text: string) => assert.equal(typescriptOutline(text).diagnostics.length, 0, text);

test("removing a step takes its comments and keeps the neighbours' comments", () => {
  const { text, at } = removeTypeScriptStep(source, source, pick(source, "Sleep \"1s\""));
  clean(text);
  assert.ok(!text.includes("vu.sleep") && !text.includes("wait a moment") && !text.includes("// think"));
  assert.ok(text.includes("// landing") && text.includes("// open the shop") && text.includes("// recorded"));
  assert.equal(nodeNear(typescriptOutline(text).outline, "", at)?.label, "X");
});

test("removing the last step goes back to the step before it, and the only step to its container", () => {
  const branch = removeTypeScriptStep(source, source, pick(source, "GET /b"));
  clean(branch.text);
  assert.ok(!branch.text.includes('"/b"') && branch.text.includes('"/a"'));
  assert.equal(nodeNear(typescriptOutline(branch.text).outline, "", branch.at)?.label, "GET /a");
  const first = removeTypeScriptStep(source, source, pick(source, "GET /a"));
  clean(first.text);
  assert.ok(first.text.includes('"/b"') && !first.text.includes('"/a"'));
  const inner = removeTypeScriptStep(source, source, pick(source, "POST /cart"));
  clean(inner.text);
  assert.equal(nodeNear(typescriptOutline(inner.text).outline, "", inner.at)?.label, "Checkout");
});

test("removing a step that declares a variable used later is refused with its name", () => {
  assert.throws(() => removeTypeScriptStep(source, source, pick(source, "Home")), /`home`/);
  assert.throws(() => removeTypeScriptStep(source + "\n", source, pick(source, "X")), /changed/);
  assert.throws(() => removeTypeScriptStep(source, source, typescriptOutline(source).outline[0]), /Only steps/);
});

test("a duplicate follows the original, without its recording id, and keeps layout", () => {
  const { text, at } = duplicateTypeScriptStep(source, source, pick(source, "X"));
  clean(text);
  assert.equal(text.split('name: "X"').length, 3);
  assert.equal(text.split('rec: "r9"').length, 2, "only the original keeps its recording id");
  assert.ok(text.includes("// recorded"));
  const copy = nodeFrom(typescriptOutline(text).outline, "", at, "request")!;
  assert.equal(copy.label, "X");
  assert.ok((copy as any).source.start > pick(source, "X").source.end);
  const sleep = duplicateTypeScriptStep(source, source, pick(source, "Sleep \"1s\""));
  clean(sleep.text);
  assert.equal(sleep.text.split("vu.sleep").length, 3);
  const transaction = duplicateTypeScriptStep(source, source, pick(source, "Checkout"));
  clean(transaction.text);
  assert.equal(transaction.text.split('vu.post("/cart"').length, 3);
});

test("a duplicate of a parallel branch is another branch; a declaring step is refused", () => {
  const { text } = duplicateTypeScriptStep(source, source, pick(source, "GET /a"));
  clean(text);
  assert.equal(typescriptOutline(text).outline[0].children.at(-1)!.children.length, 3);
  const last = duplicateTypeScriptStep(source, source, pick(source, "GET /b"));
  clean(last.text);
  assert.equal(typescriptOutline(last.text).outline[0].children.at(-1)!.children.length, 3);
  assert.throws(() => duplicateTypeScriptStep(source, source, pick(source, "Home")), /`home`/);
});

test("steps are added before, after and inside, as statements or as branches", () => {
  for (const [kind, label] of [["request", "New request"], ["think", 'Sleep "1s"'], ["transaction", "New transaction"], ["parallel", "Parallel"]] as const) {
    const added = addTypeScriptStep(source, source, pick(source, "X"), kind, "before");
    clean(added.text);
    const tree = typescriptOutline(added.text).outline, outline = tree[0].children;
    const created = nodeFrom(tree, "", added.at, added.kind)!;
    assert.equal(outline.indexOf(created as any), outline.findIndex((n) => n.label === "X") - 1, kind);
    assert.ok(created.label === label || kind === "parallel" || kind === "think", `${kind} ${created.label}`);
  }
  const after = addTypeScriptStep(source, source, pick(source, "Home"), "request", "after");
  clean(after.text);
  assert.equal(typescriptOutline(after.text).outline[0].children[1].label, "New request");
  assert.ok(after.text.includes("// landing"), "the comment on the line before stays there");
  const inside = addTypeScriptStep(source, source, pick(source, "Checkout"), "think", "inside");
  clean(inside.text);
  assert.equal(pick(inside.text, "Checkout").children.length, 2);
  const last = addTypeScriptStep(source, source, typescriptOutline(source).outline[0], "request", "inside");
  clean(last.text);
  assert.equal(typescriptOutline(last.text).outline[0].children.at(-1)!.label, "New request");
});

test("in a parallel a new step is a branch, also in an empty one", () => {
  const branch = addTypeScriptStep(source, source, pick(source, "Parallel"), "request", "inside");
  clean(branch.text);
  assert.equal(typescriptOutline(branch.text).outline[0].children.at(-1)!.children.length, 3);
  assert.ok(branch.text.includes('() => vu.get("/", { name: "New request" })'));
  const between = addTypeScriptStep(source, source, pick(source, "GET /b"), "think", "before");
  clean(between.text);
  assert.equal(typescriptOutline(between.text).outline[0].children.at(-1)!.children.length, 3);
  const empty = `export default flow({}, async (vu) => {\n    await vu.transaction("T", async () => {});\n    await vu.parallel([]);\n});`;
  for (const label of ["T", "Parallel"]) {
    const filled = addTypeScriptStep(empty, empty, pick(empty, label), "request", "inside");
    clean(filled.text);
    assert.equal(pick(filled.text, label).children.length, 1);
  }
});

test("adding refuses what code cannot take, and a kind TypeScript has no step for", () => {
  assert.throws(() => addTypeScriptStep(source, source, pick(source, "Home"), "csv", "after"), /csv/);
  assert.throws(() => addTypeScriptStep(source, source, pick(source, "Home"), "request", "inside"), /inside/);
  assert.throws(() => addTypeScriptStep(source + "\n", source, pick(source, "Home"), "request", "after"), /changed/);
});

test("the explorer offers remove, duplicate and add for TypeScript steps, and no disable", () => {
  const step = { kind: "request", path: ["@ts", "1", "0"] }, flow = { kind: "flow", path: ["@ts", "1"] };
  assert.ok(canRemove(step) && canDuplicate(step) && canInsert(step));
  assert.ok(canInsert({ kind: "transaction", path: ["@ts", "1", "2"] }));
  assert.ok(!canRemove(flow) && !canDuplicate(flow));
  assert.ok(!canDisable(step));
  assert.throws(() => toggleEnabled(source, step), (e: Error) => e.message === TS_DISABLE && /Remove it, or comment it out/.test(e.message));
});
