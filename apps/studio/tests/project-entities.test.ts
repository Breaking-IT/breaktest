import test from "node:test";
import assert from "node:assert/strict";
import { moveFunctionFile, nextEntityName, createEntity, deleteEntity, duplicateEntity, renameTest, planFlowDeletion } from "../src/lib/project-entities.ts";
import { newTypeScriptProject, starterFlow } from "../src/lib/new-project.ts";
import { typescriptOutline } from "../src/lib/typescript-plan.ts";
test("add project entities, refuse deleting a used flow and remove only the selected profile", () => {
  const config = newTypeScriptProject("Shop"),
    sources = { "": config, "flows/main.ts": starterFlow };
  const flow = {
    ...typescriptOutline(starterFlow).outline[0],
    file: "flows/main.ts",
    detail: "flows/main.ts#default",
  };
  for (const section of ["flows", "headers", "transactions"] as const) {
    const patches = createEntity(sources, [flow], section, "Checkout");
    assert.equal(patches.length, 2);
    assert.match(patches[0].after!, /checkout/i);
    if (section === "headers") {
      assert.match(patches[0].after!, /"Accept": "\*\/\*"/);
    } else {
      const { after, cursor } = patches[0];
      assert.match(after!.slice(0, cursor), /\{\n {4}$/);
      assert.equal(after![cursor!], "\n");
    }
  }
  assert.throws(
    () => deleteEntity(sources, flow),
    /Still used at breaktest.config.ts/,
  );
  const added = createEntity(sources, [flow], "tests", "load")[0].after!;
  assert.match(added, /\n        load: \{\n            duration: "1m",\n            flows: \[\n                \{\n                    flow: main,/);
  const next = createEntity(sources, [flow], "profiles", "staging")[0].after!;
  const profile = typescriptOutline(next).outline.find(
    (n) => n.label === "staging",
  )!;
  const result = deleteEntity({ ...sources, "": next }, profile)[0].after!;
  assert.ok(result.includes("default: true") && !result.includes("staging"));
});

test("deleting a generated flow cleans up its module and permits recreating it", () => {
  const config = newTypeScriptProject("Shop");
  const [module, manifest] = createEntity({"":config}, [], "flows", "Checkout");
  const sources = {"":manifest.after!, [module.file]:module.after!};
  const node = {...typescriptOutline(module.after!,module.file).outline[0], file:module.file};
  const patches = deleteEntity(sources,node);
  assert.deepEqual(patches.map(p => [p.file,p.after]), [["",config],[module.file,null]]);
  assert.deepEqual(createEntity({"":patches[0].after!}, [], "flows", "Checkout"),[module,manifest]);
});

test("deleting Main unlinks its alias and removes only workloads that use it", () => {
  const config = `import primary from "./flows/main";
import "./flows/main";
import other from "./flows/other";
export default defineProject({ tests: {
  smoke: {flows:[{flow:primary}]},
  both: {flows:[{flow:primary}, {flow:other}, {flow:primary}]},
  untouched: {flows:[{flow:other}]}
} });`;
  const sources = {"":config,"flows/main.ts":starterFlow};
  const flow = {...typescriptOutline(starterFlow).outline[0],file:"flows/main.ts",detail:"flows/main.ts#default"};
  const result = planFlowDeletion(sources,flow);
  assert.deepEqual(result.removedTests,["smoke"]);
  assert.deepEqual(result.updatedTests,["both"]);
  const manifest = result.patches.find(p=>p.file==="")!;
  assert.equal(manifest.before,config);
  assert.doesNotMatch(manifest.after!,/primary|flows\/main|smoke/);
  assert.match(manifest.after!,/untouched/);
  assert.equal(manifest.after!.match(/flow:other/g)?.length,2);
  assert.equal(result.patches.find(p=>p.file===flow.file)?.after,null);
  assert.throws(()=>planFlowDeletion({...sources,"":config+"\nconsume(primary);"},flow),/custom reference to primary/);
});

test('renaming a profile updates test and flow references without changing request data', async () => {
  const {renameProfile} = await import('../src/lib/project-entities.ts');
  const edits = renameProfile({
    '': 'export default defineProject({profiles:{local:{}},tests:{demo:{profile:"local"}}});',
    'flows/a.ts': 'export default flow({profile:"local"},async vu=>{await vu.post("/",{json:{profile:"local"}})});',
  }, 'local', 'staging');
  assert.match(edits[0].after!, /profiles:\{staging:\{\}\}/);
  assert.match(edits[0].after!, /profile:"staging"/);
  assert.match(edits[1].after!, /flow\(\{profile:"staging"/);
  assert.match(edits[1].after!, /json:\{profile:"local"/);
});

test('renaming a profile updates the profile named by a test flow entry', async () => {
  const {renameProfile} = await import('../src/lib/project-entities.ts');
  const [edit] = renameProfile({
    '': 'export default defineProject({profiles:{web:{},sip:{}},tests:{call:{profile:"web",flows:[{flow:caller,profile:"sip"},{flow:callee,profile:"web",vus:2}]}}});',
  }, 'sip', 'voip');
  assert.match(edit.after!, /profiles:\{web:\{\},voip:\{\}\}/);
  assert.match(edit.after!, /\{flow:caller,profile:"voip"\}/);
  assert.match(edit.after!, /tests:\{call:\{profile:"web",/);
  assert.match(edit.after!, /\{flow:callee,profile:"web",vus:2\}/);
});

test("test renames and copies preserve expressions, flow copies keep helpers and get independent requests", () => {
  const config = 'export default defineProject({tests:{smoke:{duration:time, flows:[{flow:main}]}}});';
  const original = typescriptOutline(config).outline.find(n => n.kind === "test")!;
  const copied = duplicateEntity({"":config}, [original], original).patches[0].after!;
  assert.match(copied, /"smoke copy": \{duration:time, flows:\[\{flow:main/);
  assert.throws(() => renameTest({"":copied}, "smoke", "smoke copy"), /already exists/);
  assert.match(renameTest({"":copied}, "smoke", "Stress test")[0].after!, /"Stress test":\{duration:time/);
  const file = "flows/main.ts";
  const source = 'import {helper} from "./helpers";\nexport default flow({name:"Main"}, async vu=>{await vu.get(helper(), {id:"recorded"})});';
  const node = {...typescriptOutline(source,file).outline.find(n => n.kind === "flow")!, file};
  const next = duplicateEntity({[file]:source}, [node], node).patches[0].after!;
  assert.deepEqual(typescriptOutline(next,file).outline.filter(n=>n.kind==="flow").map(n=>n.label), ["Main","Main copy"]);
  assert.equal(next.match(/id:"recorded"/g)?.length, 1);
  assert.equal(next.match(/vu.get\(helper\(\)/g)?.length, 2);
});

test("moving a function into the shared module rewrites its dependencies and callers",()=>{
  const file="flows/shop.ts";
  const code='import {flow,type VU} from "breaktest";\nimport {endpoint} from "./urls";\nasync function cart(vu:VU){await vu.get(endpoint); }\nexport default flow({},async vu=>{await cart(vu)});';
  const sources={"":"import './flows/shop';",[file]:code,"flows/urls.ts":"export const endpoint='/cart';"};
  const fn=typescriptOutline(code,file).outline.find(n=>n.kind==="fragment")!;
  const changes=moveFunctionFile(sources,file,fn,"breaktest.config.ts");
  assert.match(changes.find(p=>p.file===file)!.after!,/from ["']\.\.\/shared\/functions["']/);
  const shared=changes.find(p=>p.file==="shared/functions.ts")!.after!;
  assert.match(shared,/export async function cart/);
  assert.match(shared,/from ["']\.\.\/flows\/urls["']/);
});

test("adding beside generated entries requires confirmation for the current config", () => {
  const config = newTypeScriptProject("Shop").replace("smoke: {", "...shared, [key]: {}, // keep\n        smoke: {");
  const flow = { ...typescriptOutline(starterFlow).outline[0], file: "flows/main.ts", detail: "flows/main.ts#default" };
  const add = (name: string, confirmed?: string) => createEntity({"": config}, [flow], "tests", name, confirmed);
  assert.throws(() => add("Promethus"), /override/);
  assert.throws(() => add("Promethus", config + " "), /override/);
  assert.throws(() => add("smoke", config), /already exists/);
  const added = add("Promethus", config)[0].after!;
  assert.ok(added.includes("...shared, [key]: {}, // keep"));
  assert.ok(typescriptOutline(added).outline.some(n => n.kind === "test" && n.label === "Promethus"));
});

test("computed literal names participate in duplicate checks without a warning", () => {
  const sources = {"": 'export default defineProject({ profiles: { ["local"]: {} } });'};
  assert.throws(() => createEntity(sources, [], "profiles", "local"), /already exists/);
  const taken = 'export default defineProject({ profiles: { ["profile"]: {}, profile2: {}, ...shared } });';
  assert.equal(nextEntityName(typescriptOutline(taken).outline, "profiles", taken), "profile3");
  assert.match(createEntity(sources, [], "profiles", "prod")[0].after!, /\["local"\]: {},\s+prod: {}/);
});

test("quick creation picks free editable test and profile names", () => {
  const config = newTypeScriptProject("Shop");
  const sources = { "": config, "flows/main.ts": starterFlow };
  const flow = { ...typescriptOutline(starterFlow).outline[0], file: "flows/main.ts", detail: "flows/main.ts#default" };
  for (const section of ["tests", "profiles"] as const) {
    for (const suffix of ["", "2", "3"]) {
      const outline = [...typescriptOutline(sources[""]).outline, flow];
      const name = nextEntityName(outline, section);
      assert.equal(name, section.slice(0, -1) + suffix);
      const patch = createEntity(sources, outline, section, name).find(p => p.file === "")!;
      sources[""] = patch.after!;
      assert.ok(typescriptOutline(sources[""]).outline.some(n => n.section === section && n.label === name));
    }
  }
});

test("new tests and profiles can be deleted immediately with editor declarations installed", () => {
  const config = newTypeScriptProject("Shop");
  const flow = { ...typescriptOutline(starterFlow).outline[0], file: "flows/main.ts", detail: "flows/main.ts#default" };
  const sources = {
    "": config,
    "flows/main.ts": starterFlow,
    "breaktest.d.ts": 'interface VU { stop(scope: "iteration" | "user" | "test"): never }',
    "types/generated.d.ts": 'type Setting = "profile";',
  };
  const outline = [...typescriptOutline(config).outline, flow];
  for (const section of ["tests", "profiles"] as const) {
    const name = nextEntityName(outline, section);
    const added = createEntity(sources, outline, section, name).find(p => p.file === "")!.after!;
    const node = typescriptOutline(added).outline.find(n => n.section === section && n.label === name)!;
    const updated = { ...sources, "": added };
    const [removed] = deleteEntity(updated, node);
    assert.equal(removed.after, config);
    if (section === "profiles") {
      const used = { ...updated, "flows/main.ts": 'export default flow({ profile: "profile" }, async vu => {});' };
      assert.throws(() => deleteEntity(used, node), /Still used at flows\/main.ts:1/);
    }
  }
});

test("tests and profiles with everyday names can be deleted; a real reference still refuses it", () => {
  const config = newTypeScriptProject("Shop"), flows = typescriptOutline(starterFlow).outline.map(n => ({ ...n, file: "flows/main.ts", detail: "flows/main.ts#default" }));
  const sources = { "": config, "flows/main.ts": starterFlow };
  for (const [section, kind] of [["tests", "test"], ["profiles", "profile"]] as const) {
    const next = createEntity(sources, flows, section, kind)[0].after!;
    const node = typescriptOutline(next).outline.find(n => n.kind === kind && n.label === kind)!;
    const remove = (code: string) => deleteEntity({ "": next, "flows/main.ts": starterFlow, "helpers.ts": code }, node);
    assert.ok(remove(`export const test = 1, profile = 2;\nexport const stop = (vu: any) => vu.stop("test") || vu.set("profile", "test");\n`)[0].after);
    assert.throws(() => remove(`export const x = (project: any) => project.${section}.${kind};\n`), /Still used at helpers.ts/);
  }
  const next = createEntity(sources, flows, "profiles", "staging")[0].after!;
  const node = typescriptOutline(next).outline.find(n => n.kind === "profile" && n.label === "staging")!;
  for (const value of [`"staging"`, `slow ? "staging" : "other"`])
    assert.throws(() => deleteEntity({ "": next, "a.ts": `const slow = true;\nexport const o = { profile: ${value} };\n` }, node), /Still used at a.ts/);
});

test("profile deletion follows local and imported aliases without matching unrelated names", () => {
  const config = createEntity({ "": newTypeScriptProject("Shop") }, [], "profiles", "staging")[0].after!;
  const node = typescriptOutline(config).outline.find(n => n.kind === "profile" && n.label === "staging")!;
  const remove = (code: string) => deleteEntity({
    "": config, "settings.ts": 'export const selected = "staging";', "a.ts": code,
  }, node);
  for (const code of [
    'const selected: string = "staging"; const o = { profile: selected };',
    'import { selected as env } from "./settings"; const profile = env; export const o = { profile };',
    'const selected = "staging"; const o = { profile: slow ? selected : "local" };',
    'const o = { profile: choose("staging") };',
  ]) assert.throws(() => remove(code), /Still used at a.ts/);
  assert.ok(remove('const selected = "staging"; function build(selected: string) { return { profile: selected }; }')[0].after);
});

test("profile deletion sees a name taken from an object, an enum or a default", () => {
  const config = createEntity({ "": newTypeScriptProject("Shop") }, [], "profiles", "staging")[0].after!;
  const node = typescriptOutline(config).outline.find(n => n.kind === "profile" && n.label === "staging")!;
  const remove = (code: string) => deleteEntity({ "": config, "a.ts": code }, node);
  for (const code of [
    'const key = "env"; const s = { env: "staging" }; const o = { profile: s[key] };',
    'const key = "env"; const s = { env: "staging" } as const; const o = { profile: s[key] };',
    'const s = { env: "staging" } as const; const o = { profile: s["env"] };',
    'const env = "staging"; const s = { env }; const o = { profile: s.env };',
    'const { env } = { env: "staging" }; const o = { profile: env };',
    'const { env: chosen = "staging" } = {} as { env?: string }; const o = { profile: chosen };',
    'function f(env = "staging") { return { profile: env }; }',
    'enum E { S = "staging" } const o = { profile: E.S };',
  ]) assert.throws(() => remove(code), /Still used at a.ts/, code);
  for (const code of [
    'const key = "staging"; const s = { staging: "local" }; const o = { profile: s[key] };',
    'const s = { env: "local", other: "staging" }; const { env } = s; const o = { profile: env };',
    'const { a } = b, { b } = a; const o = { profile: a };',
  ]) assert.ok(remove(code)[0].after, code);
});
