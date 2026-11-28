import { test } from "node:test";
import assert from "node:assert/strict";
import { addFunctionCall, functionCall, moduleSpecifier } from "../src/lib/function-call.ts";
import { typescriptOutline } from "../src/lib/typescript-plan.ts";

const pets = `import { type VU } from "breaktest";

/** GET /pets */
export async function listPets(vu: VU) {
    await vu.get("/pets");
}

export async function login(vu: VU, user: string, attempts: number, remember: boolean, tags: string[], extra: Options, note = "x") {
    await vu.post("/login", { json: { user, attempts, remember, tags, extra, note } });
}

async function hidden(vu: VU) {
    await vu.get("/hidden");
}
`;
const flow = `import { flow } from "breaktest";

export default flow({ name: "Main" }, async (vu) => {
    await vu.get("/");
});
`;
const outlineOf = (text: string, file: string) => typescriptOutline(text, file).outline;
const flowNode = (text: string) => outlineOf(text, "flows/main.ts").find((n) => n.kind === "flow")!;

test("a call names the virtual user and a place for each value the function needs", () => {
  assert.equal(functionCall(pets, "listPets"), "listPets(vu)");
  // A value per parameter, by its type; what has a default is left out.
  assert.equal(functionCall(pets, "login"), 'login(vu, /* user */ "", /* attempts */ 0, /* remember */ false, /* tags */ [], /* extra */ undefined)');
  assert.throws(() => functionCall(pets, "gone"), /not a function of its file/);
});

test("a module is named from the file that imports it", () => {
  assert.equal(moduleSpecifier("flows/main.ts", "api/shop/pets.ts"), "../api/shop/pets");
  assert.equal(moduleSpecifier("flows/shop/buy.ts", "flows/shop/shared.ts"), "./shared");
  assert.equal(moduleSpecifier("flows/main.ts", "flows/shared/functions.ts"), "./shared/functions");
  assert.equal(moduleSpecifier("main.ts", "api/pets.ts"), "./api/pets");
});

test("a function is called at the end of a flow and imported where it is called", () => {
  const added = addFunctionCall(flow, flow, flowNode(flow), "inside", { name: "listPets", file: "api/shop/pets.ts", source: pets }, "flows/main.ts");
  assert.equal(added.text, `import { flow } from "breaktest";
import { listPets } from "../api/shop/pets";

export default flow({ name: "Main" }, async (vu) => {
    await vu.get("/");
    await listPets(vu);
});
`);
  assert.equal(added.text.slice(added.at, added.at + 21), "await listPets(vu);\n}");
  assert.equal(added.kind, "call");
  // A second function of the same module joins its import; one imported already is left.
  const again = addFunctionCall(added.text, added.text, flowNode(added.text), "inside", { name: "login", file: "api/shop/pets.ts", source: pets }, "flows/main.ts");
  assert.ok(again.text.includes('import { listPets, login } from "../api/shop/pets";'), again.text);
  assert.ok(again.text.includes('    await login(vu, /* user */ "", /* attempts */ 0, /* remember */ false, /* tags */ [], /* extra */ undefined);\n});'), again.text);
  assert.ok(again.text.slice(again.at).startsWith("await login(vu"), again.text.slice(again.at, again.at + 20));
  const twice = addFunctionCall(again.text, again.text, flowNode(again.text), "inside", { name: "listPets", file: "api/shop/pets.ts", source: pets }, "flows/main.ts");
  assert.equal(twice.text.match(/listPets/g)!.length, 3);
});

test("a call is placed after the step it was asked from", () => {
  const two = flow.replace('await vu.get("/");', 'await vu.get("/");\n    await vu.get("/b");');
  const first = flowNode(two).children[0];
  const added = addFunctionCall(two, two, first, "after", { name: "listPets", file: "api/shop/pets.ts", source: pets }, "flows/main.ts");
  assert.ok(added.text.includes('    await vu.get("/");\n    await listPets(vu);\n    await vu.get("/b");'), added.text);
});

test("a function of the same file needs no import; one that cannot be imported says why", () => {
  const own = `import { flow, type VU } from "breaktest";

async function warm(vu: VU) {
    await vu.get("/warm");
}

export default flow({ name: "Main" }, async (vu) => {
    await vu.get("/");
});
`;
  const added = addFunctionCall(own, own, flowNode(own), "inside", { name: "warm", file: "flows/main.ts", source: own }, "flows/main.ts");
  assert.equal(added.text.match(/^import /gm)!.length, 1);
  assert.ok(added.text.includes("    await warm(vu);\n});"), added.text);
  assert.throws(() => addFunctionCall(flow, flow, flowNode(flow), "inside", { name: "hidden", file: "api/shop/pets.ts", source: pets }, "flows/main.ts"), /not exported from api\/shop\/pets\.ts/);
  assert.throws(() => addFunctionCall(flow, flow, flowNode(flow), "inside", { name: "helper", file: "", source: "export async function helper(vu) {}" }, "flows/main.ts"), /project configuration/);
  // A name that already means something else in the flow's file is not shadowed.
  const clash = flow.replace('import { flow } from "breaktest";', 'import { flow } from "breaktest";\nimport { listPets } from "./other";');
  assert.throws(() => addFunctionCall(clash, clash, flowNode(clash), "inside", { name: "listPets", file: "api/shop/pets.ts", source: pets }, "flows/main.ts"), /already names something else/);
});

test("calls use the enclosing flow or shared function's virtual user", () => {
  const source = flow.replace("async (vu)", "async (client)").replace('await vu.get("/");',
    'await client.transaction("pets", async () => {\n        await client.get("/");\n    });');
  const fn = { name: "listPets", file: "api/pets.ts", source: pets };
  const root = flowNode(source);
  for (const target of [root, root.children[0]]) {
    const added = addFunctionCall(source, source, target, "inside", fn, "flows/main.ts");
    assert.ok(added.text.slice(added.at).startsWith("await listPets(client);"));
  }
  const helper = "export async function warm(actor: VU) {}";
  const fragment = outlineOf(helper, "warm.ts")[0];
  assert.match(addFunctionCall(helper, helper, fragment, "inside", fn, "warm.ts").text, /await listPets\(actor\)/);
});

test("a default-exported function gets a reusable default import", () => {
  const fn = { name: "listPets", file: "api/pets.ts", source: pets.replace("export async", "export default async") };
  const withNamed = flow.replace('import { flow }', 'import { login } from "../api/pets";\nimport { flow }');
  const add = (source: string) => addFunctionCall(source, source, flowNode(source), "inside", fn, "flows/main.ts").text;
  const twice = add(add(withNamed));
  assert.equal(twice.match(/import listPets from "\.\.\/api\/pets";/g)?.length, 1);
  assert.equal(twice.match(/await listPets\(vu\);/g)?.length, 2);
});
