import { test } from "node:test";
import assert from "node:assert/strict";
import { controlFields, editControlField, toggleTypeScriptStep, typescriptOutline, removeTypeScriptStep, duplicateTypeScriptStep, addTypeScriptStep, moveTypeScriptStep, extractTypeScriptTransaction, nodeFrom, nodeNear } from "../src/lib/typescript-plan.ts";
import { accepts, canRemove, canDuplicate, canInsert, movable } from "../src/lib/outline-rules.ts";

const source = `import { flow } from "breaktest";
export default flow({ name: "Shop" }, async (vu) => {
    // open the shop
    const home = await vu.get("/", { name: "Home", id: "r1" }); // landing
    // wait a moment
    await vu.sleep("1s"); // think
    await vu.get("/x", {
        name: "X",
        id: "r9", // recorded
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
  const { text, at } = removeTypeScriptStep(source, source, pick(source, "Sleep"));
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
  assert.equal(text.split('id: "r9"').length, 2, "only the original keeps its recording id");
  assert.ok(text.includes("// recorded"));
  const copy = nodeFrom(typescriptOutline(text).outline, "", at, "request")!;
  assert.equal(copy.label, "X");
  assert.ok((copy as any).source.start > pick(source, "X").source.end);
  const sleep = duplicateTypeScriptStep(source, source, pick(source, "Sleep"));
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
  for (const [kind, label] of [["request", "New request"], ["think", "Sleep"], ["transaction", "New transaction"], ["parallel", "Parallel"]] as const) {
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
  assert.ok(branch.text.includes('\n        vu.get("/", { name: "New request" }),') && !branch.text.includes("() => vu.get(\"/\""), branch.text);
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

test("the explorer offers remove, duplicate and add for TypeScript steps", () => {
  const step = { kind: "request", path: ["@ts", "1", "0"] }, flow = { kind: "flow", path: ["@ts", "1"] };
  assert.ok(canRemove(step) && canDuplicate(step) && canInsert(step));
  assert.ok(canInsert({ kind: "transaction", path: ["@ts", "1", "2"] }));
  assert.ok(!canRemove(flow) && !canDuplicate(flow));
  assert.ok(movable(step) && !movable(flow));
  // A file in the tree or a node outside a TypeScript file takes none of these edits.
  for (const other of [{ kind: "file", path: ["@file"] }, { kind: "request", path: ["flows", "f", "steps", "0", "request"] }]) assert.ok(!canRemove(other) && !canDuplicate(other) && !canInsert(other) && !movable(other));
  assert.ok(!accepts(step, { kind: "transaction", path: ["flows", "f"] }, "inside"));
  // Disable has no TypeScript form: what Studio says instead.
});

const branchy = `import { flow } from "breaktest";
export default flow({ name: "Branchy" }, async (vu) => {
    const user = "a";
    if (user) {
        await vu.get("/then", { name: "T1" }); // first
        await vu.get("/then2", { name: "T2" });
    } else {
        await vu.get("/else", { name: "E1" });
    }
    if (user) await vu.get("/bare", { name: "Bare" });
    await vu.get("/end", { name: "End" });
});`;
const order = (text: string, ...parts: string[]) => parts.map((p) => text.indexOf(p)).every((at, i, all) => at >= 0 && (i === 0 || at > all[i - 1]));
/** The labels of the steps in the Then and Else groups of the first `if`. */
const branches = (text: string) => { const found = nodes(text).find((n) => n.kind === "if"); return found.children.map((g: any) => g.children.map((c: any) => c.label)); };

test("steps are added before, after and inside steps of an if and an else", () => {
  const before = addTypeScriptStep(branchy, branchy, pick(branchy, "T1"), "request", "before");
  clean(before.text);
  assert.deepEqual(branches(before.text), [["New request", "T1", "T2"], ["E1"]]);
  assert.equal(nodeFrom(typescriptOutline(before.text).outline, "", before.at, "request")?.label, "New request");
  const after = addTypeScriptStep(branchy, branchy, pick(branchy, "T1"), "think", "after");
  clean(after.text);
  assert.ok(order(after.text, "// first", 'vu.sleep("1s")', "T2") && after.text.includes("// first\n        await vu.sleep"));
  const inElse = addTypeScriptStep(branchy, branchy, pick(branchy, "E1"), "transaction", "after");
  clean(inElse.text);
  assert.deepEqual(branches(inElse.text)[1], ["E1", "New transaction"]);
  const last = addTypeScriptStep(branchy, branchy, pick(branchy, "T2"), "request", "after");
  clean(last.text);
  assert.deepEqual(branches(last.text)[0], ["T1", "T2", "New request"]);
  assert.ok(last.text.includes('        await vu.get("/", { name: "New request" });\n    } else {'));
});

test("inside an if adds to its then-block, inside Else to the else-block", () => {
  const node = nodes(branchy).find((n) => n.kind === "if");
  const added = addTypeScriptStep(branchy, branchy, node, "request", "inside");
  clean(added.text);
  assert.deepEqual(branches(added.text), [["T1", "T2", "New request"], ["E1"]]);
  const elseGroup = node.children[1];
  const inElse = addTypeScriptStep(branchy, branchy, elseGroup, "think", "inside");
  clean(inElse.text);
  assert.deepEqual(branches(inElse.text), [["T1", "T2"], ["E1", "Sleep"]]);
  assert.ok(canInsert(node) && accepts(pick(branchy, "T1"), node, "inside") && accepts(pick(branchy, "End"), node, "inside"));
});

test("a branch of an if without braces cannot take steps, and says why", () => {
  const bare = pick(branchy, "Bare");
  for (const placement of ["before", "after"] as const) assert.throws(() => addTypeScriptStep(branchy, branchy, bare, "request", placement), /without braces/);
  const second = nodes(branchy).filter((n) => n.kind === "if")[1];
  assert.throws(() => addTypeScriptStep(branchy, branchy, second, "request", "inside"), /without braces/);
  assert.throws(() => removeTypeScriptStep(branchy, branchy, bare), /without braces/);
  assert.throws(() => duplicateTypeScriptStep(branchy, branchy, bare), /without braces/);
});

test("steps of an if can be removed, duplicated and moved", () => {
  const removed = removeTypeScriptStep(branchy, branchy, pick(branchy, "T1"));
  clean(removed.text);
  assert.deepEqual(branches(removed.text), [["T2"], ["E1"]]);
  assert.ok(!removed.text.includes("// first"));
  assert.equal(nodeNear(typescriptOutline(removed.text).outline, "", removed.at)?.label, "T2");
  const only = removeTypeScriptStep(branchy, branchy, pick(branchy, "E1"));
  clean(only.text);
  assert.deepEqual(branches(only.text), [["T1", "T2"], []]);
  const copied = duplicateTypeScriptStep(branchy, branchy, pick(branchy, "T2"));
  clean(copied.text);
  assert.deepEqual(branches(copied.text)[0], ["T1", "T2", "T2"]);
  assert.ok(copied.text.includes('        await vu.get("/then2", { name: "T2" });\n        await vu.get("/then2", { name: "T2" });\n    } else {'));
  // Out of the then-block to after the if, then into the else-block.
  const out = moveTypeScriptStep(branchy, branchy, pick(branchy, "T2"), pick(branchy, "End"), "before");
  clean(out.text);
  assert.deepEqual(branches(out.text)[0], ["T1"]);
  assert.ok(order(out.text, '"/else"', '"/then2"', '"/end"'));
  const across = moveTypeScriptStep(branchy, branchy, pick(branchy, "T1"), pick(branchy, "E1"), "after");
  clean(across.text);
  assert.deepEqual(branches(across.text), [["T2"], ["E1", "T1"]]);
  const into = moveTypeScriptStep(branchy, branchy, pick(branchy, "End"), nodes(branchy).find((n) => n.kind === "if"), "inside");
  clean(into.text);
  assert.deepEqual(branches(into.text)[0], ["T1", "T2", "End"]);
  assert.throws(() => moveTypeScriptStep(branchy, branchy, nodes(branchy).find((n) => n.kind === "if"), pick(branchy, "T1"), "after"), /into itself/);
});

const shop = `import { defineProject, flow } from "breaktest";
const common = { accept: "*/*" };

// Buys things.
export const buy = flow({ name: "buy" }, async (vu) => {
    await vu.get("/", { name: "Home" });
    // sign in
    await vu.transaction("Log in", async () => {
        await vu.get("/login", { name: "Login page", headers: common });
        for (const n of [1, 2]) { if (n) continue; else break; }
        await vu.post("/login", { json: { user: "a" } });
    }); // done
    await vu.get("/shop");
});

export default defineProject({ tests: {} });`;
const requests = (text: string) => nodes(text).filter((n) => n.kind === "request").length;

test("a transaction becomes a function written as the recorder writes a shared one", () => {
  const { text, at } = extractTypeScriptTransaction(shop, shop, pick(shop, "Log in"));
  const outline = typescriptOutline(text);
  assert.equal(outline.diagnostics.length, 0);
  assert.equal(requests(text), requests(shop));
  assert.ok(text.startsWith('import { defineProject, flow, type VU } from "breaktest";\nconst common = { accept: "*/*" };\n\nasync function logIn(vu: VU) {\n    await vu.transaction("Log in", async () => {\n        await vu.get("/login", { name: "Login page", headers: common });\n'));
  assert.ok(text.includes('    });\n}\n\n// Buys things.\nexport const buy = flow('));
  assert.ok(text.includes("    // sign in\n    await logIn(vu); // done\n    await vu.get(\"/shop\");"));
  assert.equal(text.slice(at, at + 15), "await logIn(vu)");
  assert.equal(nodeFrom(outline.outline, "", at, "call")?.label, "logIn");
  // The outline still shows the transaction's steps, now in the shared function.
  const fragment = outline.outline.find((n) => n.kind === "fragment");
  assert.equal(fragment?.label, "logIn");
  assert.deepEqual(all(fragment!.children).filter((n) => n.kind === "request").map((n) => n.label), ["Login page", "POST /login"]);
});

test("the function name is unique among the file's names, the type comes from the existing import", () => {
  const destination = "export async function logIn() {}\nexport const logIn2 = 2;";
  const extracted = extractTypeScriptTransaction(shop, shop, pick(shop, "Log in"), destination);
  assert.equal(extracted.name, "logIn3");
  const taken = shop.replace('import { defineProject, flow }', 'import { defineProject, flow, type VU }').replace("const common", "async function logIn(vu: VU) {}\nconst logIn2 = 1;\nconst common");
  const { text } = extractTypeScriptTransaction(taken, taken, pick(taken, "Log in"));
  assert.equal(typescriptOutline(text).diagnostics.length, 0);
  assert.ok(text.includes("async function logIn3(vu: VU) {") && text.includes("await logIn3(vu);"));
  assert.equal(text.match(/type VU/g)!.length, 1);
  // A multi-line import with a trailing comma, a type-only import, and no import of breaktest at all.
  const multi = shop.replace('import { defineProject, flow } from "breaktest";', 'import {\n    defineProject,\n    flow,\n} from "breaktest";');
  assert.ok(extractTypeScriptTransaction(multi, multi, pick(multi, "Log in")).text.startsWith('import {\n    defineProject,\n    flow,\n    type VU,\n} from "breaktest";'));
  const typeOnly = shop.replace('import { defineProject, flow } from "breaktest";', 'import { defineProject, flow } from "breaktest";\nimport type { Other } from "breaktest";');
  assert.ok(extractTypeScriptTransaction(typeOnly, typeOnly, pick(typeOnly, "Log in")).text.startsWith('import { defineProject, flow, type VU } from "breaktest";'));
  const none = shop.replace('import { defineProject, flow } from "breaktest";\n', "");
  const added = extractTypeScriptTransaction(none, none, pick(none, "Log in")).text;
  assert.ok(added.startsWith('import type { VU } from "breaktest";\n'));
  assert.equal(typescriptOutline(added).diagnostics.length, 0);
});

test("the flow's own name for its parameter is used in the function and the call", () => {
  const renamed = shop.replaceAll("vu", "v").replace("export const buy = flow({ name: \"buy\" }, async (v)", "export const buy = flow({ name: \"buy\" }, async (v)");
  const start = renamed.indexOf("await v.transaction"), end = renamed.indexOf("}); // done") + 3;
  const node = { kind: "transaction", label: "Log in", detail: "", path: ["@ts", "2", "1"], line: 1, children: [], source: { start, end, revision: "" } };
  const { text } = extractTypeScriptTransaction(renamed, renamed, node);
  assert.equal(typescriptOutline(text).diagnostics.length, 0);
  assert.ok(text.includes("async function logIn(v: VU) {\n    await v.transaction(") && text.includes("await logIn(v); // done"));
});

test("a transaction that uses a variable of the flow is refused, naming it; so are other shapes", () => {
  const uses = shop.replace('    await vu.get("/", { name: "Home" });', '    const token = "t";\n    await vu.get("/", { name: "Home" });').replace('{ user: "a" }', "{ user: token }");
  assert.throws(() => extractTypeScriptTransaction(uses, uses, pick(uses, "Log in")), /uses `token`/);
  const nested = `import { flow } from "breaktest";\nexport default flow({ name: "N" }, async (vu) => {\n    for (const page of [1, 2]) {\n        await vu.transaction("Page", async () => { await vu.get(\`/p/\${page}\`); });\n    }\n});`;
  assert.throws(() => extractTypeScriptTransaction(nested, nested, pick(nested, "Page")), /uses `page`/);
  const inFragment = `import { flow, type VU } from "breaktest";\nasync function f(vu: VU) {\n    await vu.transaction("T", async () => { await vu.get("/"); });\n}\nexport default flow({ name: "N" }, async (vu) => { await f(vu); });`;
  assert.throws(() => extractTypeScriptTransaction(inFragment, inFragment, pick(inFragment, "T")), /inside a flow/);
  const parallel = `import { flow } from "breaktest";\nexport default flow({ name: "N" }, async (vu) => {\n    await vu.parallel([() => vu.transaction("T", async () => { await vu.get("/"); })]);\n});`;
  assert.throws(() => extractTypeScriptTransaction(parallel, parallel, pick(parallel, "T")), /parallel branch|part of other code/);
  assert.throws(() => extractTypeScriptTransaction(shop, "other", pick(shop, "Log in")), /changed since/);
  assert.throws(() => extractTypeScriptTransaction(shop, shop, pick(shop, "Home")), /Only a transaction/);
});

test("a return, break or continue inside the transaction's own callback stays inside it", () => {
  const early = shop.replace('        await vu.post("/login", { json: { user: "a" } });', '        if (Math.random() > 2) return;\n        for (;;) { break; }\n        await vu.post("/login", { json: { user: "a" } });');
  const { text } = extractTypeScriptTransaction(early, early, pick(early, "Log in"));
  assert.equal(typescriptOutline(text).diagnostics.length, 0);
  assert.equal(requests(text), requests(early));
});

test("a transaction in an if is extracted from its place", () => {
  const inIf = `import { flow } from "breaktest";\nexport default flow({ name: "N" }, async (vu) => {\n    if (vu.state.x) {\n        await vu.transaction("Pay now", async () => {\n            await vu.get("/pay");\n        });\n    }\n});`;
  const { text } = extractTypeScriptTransaction(inIf, inIf, pick(inIf, "Pay now"));
  assert.equal(typescriptOutline(text).diagnostics.length, 0);
  assert.ok(text.includes("async function payNow(vu: VU) {\n    await vu.transaction(\"Pay now\", async () => {\n        await vu.get(\"/pay\");\n    });\n}") && text.includes("        await payNow(vu);\n"));
});

test("disabled containers retain their children and enable byte-for-byte", () => {
  const original = source.replace('await vu.post', '// keep this comment\n        /* inner block */ await vu.post').replaceAll('\n', '\r\n');
  const disabled = toggleTypeScriptStep(original, original, pick(original, "Checkout")).text;
  const row = pick(disabled, "Checkout");
  assert.equal(row.disabled, "step");
  assert.equal(row.children[0].disabled, "child");
  clean(disabled);
  assert.equal(toggleTypeScriptStep(disabled, disabled, row).text, original);
  assert.throws(() => toggleTypeScriptStep(source, source, pick(source, "Home")), /later step uses/);
  assert.throws(() => toggleTypeScriptStep(source, source, pick(source, "GET \/a")), /expression/);
});

test("controller fields preserve code outside the header, validation rules use the request's quote and options",async()=>{
 const {controlFields,editControlField,addTypeScriptResponseRule}=await import("../src/lib/typescript-plan.ts");
 let code="export default flow({},async vu=>{if (true) {await vu.get('/x')} await vu.retry({times:2},async()=>{});});";
 let row=nodes(code).find(n=>n.kind==="if");
 assert.equal(controlFields(code,row)[0].value,"true");
 code=editControlField(code,row,"Condition","vu.iteration > 0");
 assert.match(code,/if \(vu.iteration > 0\)/);
 row=nodes(code).find(n=>n.kind==="retry");
 code=editControlField(code,row,"backoff","2");
 assert.match(code,/times:2, backoff: 2/);
 for(const options of ["",", { ...defaults }",", { ...defaults, check: { status: 200 } }"]){
   const src="export default flow({},async vu=>{await vu.get('/x'"+options+")});";
   const result=addTypeScriptResponseRule(src,src,pick(src,"GET /x"),{kind:"assert",value:{contains:"it's here"},label:"Body"}).text;
   assert.ok(result.includes("contains: 'it\\'s here'"));clean(result);
   if(options.includes("check:"))assert.match(result,/check: \[\{ status: 200 \},/);
 }
});

test("explorer sampler and controller actions insert selectable steps in flows and parallel branches", () => {
  for (const container of ["Shop", "Parallel"]) {
    for (const kind of ["udpSend", "udpReceive", "custom", "repeat", "while", "forEach", "if", "retry", "background", "log", "set", "chance", "try", "stop"]) {
      const edit = addTypeScriptStep(source, source, pick(source, container), kind, "inside");
      clean(edit.text);
      assert.ok(nodeFrom(typescriptOutline(edit.text).outline, "", edit.at, edit.kind), container + ": " + kind);
    }
  }
});

test("controllers put the cursor on an indented line in their body", () => {
  for (const [container, start] of [["Shop", "await "], ["Parallel", "() => "]]) {
    const edit = addTypeScriptStep(source, source, pick(source, container), "background", "inside");
    const indent = edit.text.slice(edit.text.lastIndexOf("\n", edit.at) + 1, edit.at);
    assert.match(indent, /^ +$/);
    assert.equal(edit.text.slice(edit.at, edit.cursor), `${start}vu.background({ key: "poll", onIterationEnd: "stop" }, async (vu) => {\n${indent}    `);
    assert.ok(edit.text.slice(edit.cursor).startsWith(`\n${indent}})`));
    clean(edit.text);
    for (const kind of ["transaction", "repeat", "while", "forEach", "if", "chance", "parallel", "retry", "try"]) {
      const controller = addTypeScriptStep(source, source, pick(source, container), kind, "inside");
      assert.match(controller.text.slice(controller.text.lastIndexOf("\n", controller.cursor - 1) + 1, controller.cursor), /^ +$/, kind);
      assert.equal(controller.text[controller.cursor], "\n", kind);
    }
  }
});

test("a custom metric supports a zero duration and an optional completion timestamp", () => {
  let {text} = addTypeScriptStep(source, source, pick(source, "Checkout"), "custom", "inside");
  const edit = (name:string, value:string) => { text = editControlField(text, pick(text, "Custom sampler"), name, value); };
  edit("Response time (ms)", "2.75");
  edit("Timestamp (Unix ms)", "0");
  assert.ok(text.includes('vu.sample("Custom sampler", 2.75, { timestamp: 0 })'));
  edit("Timestamp (Unix ms)", "");
  edit("Response time (ms)", "0");
  edit("Name", "Parse cart");
  assert.ok(text.includes('vu.sample("Parse cart", 0, { timestamp: undefined })'));
  clean(text);
});

test("custom metric fields preserve options when setting and clearing positional success", () => {
  let {text} = addTypeScriptStep(source, source, pick(source, "Checkout"), "custom", "inside");
  const edit = (key:string, value:string) => { text = editControlField(text, pick(text, "Custom sampler"), key, value); };
  edit("Timestamp (Unix ms)", "100");
  edit("Successful", "false");
  edit("Status code", "503");
  edit("Error message", "Unavailable");
  assert.match(text, /0, false, \{ timestamp: 100, status: 503, error: "Unavailable"/);
  edit("Successful", "");
  assert.match(text, /0, undefined, \{ timestamp: 100/);
  assert.throws(() => edit("Sent bytes", "0.5"));
  clean(text);
});

test("counted loops edit the bound and rename only references to their index", () => {
  let code = `export default flow({}, async vu => {
    for (let i = 0; i < 100; i++) {
      const entry = {i}; await vu.get(String(i) + entry.i);
      { const i = 9; log.info(i); }
    }
  });`;
  const loop = () => nodes(code).find(n => n.kind === "repeat");
  const edit = (field:string, value:string) => { code = editControlField(code,loop(),field,value); };
  assert.deepEqual(controlFields(code,loop()).map(f=>f.name), ["Repetition","Loop count","Index variable"]);
  edit("Loop count","0");
  assert.throws(() => edit("Loop count","2.5"));
  assert.throws(() => edit("Index variable","entry"));
  edit("Index variable","index");
  assert.match(code,/let index = 0; index < 0; index\+\+/);
  assert.match(code,/\{i: index\}/);
  assert.match(code,/String\(index\) \+ entry\.i/);
  assert.ok(code.includes("{ const i = 9; log.info(i); }"));
  edit("Repetition","Unlimited");
  assert.ok(!controlFields(code,loop()).some(f=>f.name==="Loop count"));
  assert.match(code,/let index = 0;\s*; index\+\+/);
  edit("Repetition","Counted");
  edit("Loop count","15");
  assert.match(code,/index < 15/);
  clean(code);
});

test("custom for loops stay in the code editor", () => {
  for (const header of ["let i=1;i<3;i++","let i=0;i<limit;i++","let i=0;i<3;i+=2","let i=0,j=0;i<3;i++","const item of items"]) {
    const code = `export default flow({},async vu=>{for (${header}) { await vu.get("/"); }});`;
    assert.deepEqual(controlFields(code,nodes(code).find(n=>n.kind==="repeat")),[]);
  }
});

test("background lifecycle fields edit their own arguments", () => {
  let code = 'export default flow({},async vu=>{await vu.background({key:"poll"},async vu=>{});});';
  const row = (kind:string) => nodes(code).find(n=>n.kind===kind);
  code = editControlField(code,row("background"),"onTestEnd","cancel");
  code = editControlField(code,row("background"),"onError","stop");
  assert.ok(code.includes('{key:"poll", onTestEnd: "cancel", onError: "stop"}'));
  clean(code);
});

test("drops into for and while bodies preserve local bindings and the moved step's comments", () => {
  const flow = `export default flow({}, async vu => {
    const host = vu.vars.server;
    // DNS lookup
    const reply = await vu.udpSend({ name: "Lookup", host, payload: "" });
    for (let i = 0; i < 3; i++) {}
    while (vu.vars.active) {}
});`;
  const move = (src: string, to: string) => moveTypeScriptStep(src, src, pick(src, "Lookup"), pick(src, to), "inside").text;
  const inside = move(flow, "For");
  assert.deepEqual(pick(inside, "For").children.map((n: any) => n.label), ["Lookup"]);
  assert.match(inside, /for [^\n]+\{\n\s+\/\/ DNS lookup\n\s+const reply/);
  assert.equal(pick(move(inside, "While"), "While").children[0].label, "Lookup");
  const shadow = flow.replace("i = 0; i < 3; i++", "host = 0; host < 3; host++");
  assert.throws(() => move(shadow, "For"), /host/);
  const used = flow.replace("    while", "    vu.log.info(reply);\n    while");
  assert.throws(() => move(used, "For"), /reply/);
  const bare = flow.replace("while (vu.vars.active) {}", 'while (vu.vars.active) await vu.sleep("1s");');
  assert.equal(accepts(pick(bare, "Lookup"), pick(bare, "While"), "inside"), false);
});

test("a function and a call of it show as the transaction or request they consist of, else as code", async () => {
  const { lookOf } = await import("../src/lib/outline-rules.ts");
  const step = (kind: string, disabled?: "step") => ({ kind, children: [], disabled });
  assert.equal(lookOf({ kind: "fragment", children: [step("transaction")] }), "transaction");
  assert.equal(lookOf({ kind: "fragment", children: [step("request")] }), "request");
  // A step that is switched off does not count; several steps, other steps or none are code.
  assert.equal(lookOf({ kind: "call", children: [step("request", "step"), step("transaction")] }), "transaction");
  assert.equal(lookOf({ kind: "fragment", children: [step("request"), step("request")] }), "code");
  assert.equal(lookOf({ kind: "fragment", children: [step("think")] }), "code");
  assert.equal(lookOf({ kind: "call", children: [] }), "code");
  assert.equal(lookOf({ kind: "flow", children: [step("request")] }), "flow");
});

test("toggle flow leaves requests and function exports intact", () => {
  for (const original of [source, source.replace("export default flow", "export const shop = flow")]) {
    const off = toggleTypeScriptStep(original, original, pick(original, "Shop")).text;
    assert.equal(pick(off, "Shop").disabled, "step");
    assert.equal(toggleTypeScriptStep(off, off, pick(off,"Shop")).text, original);
  }
  const off = toggleTypeScriptStep(source, source, pick(source, "X")).text;
  assert.equal(toggleTypeScriptStep(off, off, pick(off, "X")).text, source);
});
