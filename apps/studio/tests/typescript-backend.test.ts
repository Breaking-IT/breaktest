import { test } from "node:test";
import assert from "node:assert/strict";
import { withTypeScript } from "../src/lib/typescript-backend.ts";
import type { Transport } from "../src/lib/backend.ts";

test("static multi-file outline expands imported helpers with distinct caller identities", async()=>{
  const files:Record<string,string>={
    '/project/flow.ts':`import {flow} from "breaktest"; import {home as openHome} from './home'; export default flow({name:'Shop'},async vu=>{await openHome(vu); await openHome(vu);});`,
    '/project/home.ts':`export async function home(vu) { await vu.get('/home',{name:'Home',id:'r1'}); }`,
  };
  const backend=withTypeScript({readFile:async(path:string)=>{if(!(path in files))throw new Error('missing');return files[path];}} as unknown as Transport);
  const checked=await backend.check('/project/flow.ts',{});
  assert.equal(checked.diagnostics.length,0);
  const flow=checked.outline.find(n=>n.kind==='flow')!;
  assert.equal(flow.detail,'flow.ts#default');
  assert.equal(flow.children[0].children[0].kind,'request');
  assert.notDeepEqual(flow.children[0].children[0].path,flow.children[1].children[0].path);
  assert.equal(flow.children[0].children[0].file,'home.ts');
});

test("a project opens by its breaktest.config.ts or a .ts file; anything else says it is not a TypeScript project", async () => {
  const config = `import { defineProject } from "breaktest";\nimport { a } from "./flows/a";\nexport default defineProject({ name: "Shop", tests: { load: { duration: "1m", flows: [{ flow: a, loops: 1 }] } } });\n`;
  const files: Record<string, string> = {
    "/p/breaktest.config.ts": config,
    "/p/flows/a.ts": `import { flow } from "breaktest";\nexport const a = flow({ name: "A" }, async (vu) => { await vu.get("/a"); });\n`,
    "/y/breaktest.yaml": "version: 3\nname: Old\n",
  };
  const read: string[] = [];
  const api = withTypeScript({
    readFile: async (path: string) => { read.push(path); if (!(path in files)) throw new Error(`missing ${path}`); return files[path]; },
  } as unknown as Transport);
  // A folder opens as its breaktest.config.ts, with a trailing separator too.
  for (const folder of ["/p", "/p/"]) {
    const opened = await api.open(folder);
    assert.equal(opened.path, "/p/breaktest.config.ts");
    assert.equal(opened.text, config);
    assert.equal(opened.checked.root, "/p");
    assert.deepEqual(opened.checked.tests.map(([id]) => id), ["load"]);
    assert.ok(opened.checked.outline.some((n) => n.kind === "flow" && n.file === "flows/a.ts"));
  }
  // A .ts file is opened as it is.
  assert.equal((await api.open("/p/flows/a.ts")).path, "/p/flows/a.ts");
  // A file that is not TypeScript, or a folder without a breaktest.config.ts.
  await assert.rejects(api.open("/y/breaktest.yaml"), /not a TypeScript project/);
  await assert.rejects(api.open("/y"), /not a TypeScript project/);
  await assert.rejects(api.check("/y/breaktest.yaml", {}), /not a TypeScript file/);
  assert.ok(!read.includes("/y/breaktest.yaml"), "a non-TypeScript file is not read");
  await assert.rejects(api.open("/empty"), /not a TypeScript project/);
  await assert.rejects(api.open("/nowhere"), /not a TypeScript project/);
});

test("preview equals the checked tree across edits and stamped unchanged files are read once",async()=>{
 const file="/p/main.ts", dep="/p/dep.ts", base="import './dep'; export default flow({},async vu=>{await vu.get('";
 let reads=0;
 const api=withTypeScript({listFiles:async()=>[{name:"dep.ts",path:"dep.ts",dir:false,modified:1,size:4,children:[]}],readFile:async(f:string)=>{assert.equal(f,dep);reads++;return "export const headers={Accept:'*/*'}";}} as unknown as Transport);
 const code=(i:number)=>base+i+"');});";
 await api.check(file,{[file]:code(0)});
 let seed=97531;
 for(let i=0;i<30;i++){
   seed=(seed*16807)%2147483647;
   const text=code(seed);
   assert.deepEqual(api.preview!(file,file,text),(await api.check(file,{[file]:text})).outline);
 }
 assert.equal(reads,1);
});

test("optimistic and fresh outlines agree across seeded structural edits",async()=>{
 const {addTypeScriptStep,removeTypeScriptStep,moveTypeScriptStep,duplicateTypeScriptStep,toggleTypeScriptStep}=await import("../src/lib/typescript-plan.ts");
 const file="/p/flow.ts", transport={readFile:async()=>{throw new Error("missing")},listFiles:async()=>[]} as unknown as Transport;
 const api=withTypeScript(transport);
 let code="export default flow({},async vu=>{\n  await vu.get('/a');\n  await vu.get('/b');\n  await vu.get('/c');\n});", seed=247;
 let tree=(await api.check(file,{[file]:code})).outline;
 for(let i=0;i<60;i++){
   seed=(seed*48271)%2147483647;
   const flow=tree[0], steps=flow.children, j=seed%steps.length, node=steps[j];
   const action=seed%5;
   if(!node || action===0)code=addTypeScriptStep(code,code,flow,"request","inside").text;
   else if(action===1 && steps.length>1)code=removeTypeScriptStep(code,code,node).text;
   else if(action===2 && !node.disabled)code=duplicateTypeScriptStep(code,code,node).text;
   else if(action===3 && steps.length>1)code=moveTypeScriptStep(code,code,node,steps[(j+1)%steps.length],"after").text;
   else code=toggleTypeScriptStep(code,code,node).text;
   tree=api.preview!(file,file,code)!;
   assert.deepEqual(tree,(await withTypeScript(transport).check(file,{[file]:code})).outline);
 }
});

test("the engine's diagnostics replace the interface's own; without the engine the project still opens", async () => {
  const files: Record<string, string> = {
    "/p/breaktest.config.ts": `import { defineProject } from "breaktest";\nimport { a } from "./flows/absent";\nexport default defineProject({ name: "Shop", tests: {} });\n`,
  };
  const readFile = async (path: string) => { if (!(path in files)) throw new Error(`missing ${path}`); return files[path]; };
  const engine = [{ severity: "error" as const, code: "ts-import", message: "from the engine", file: "/p/breaktest.config.ts", line: 2, column: 1, path: "" }];
  const asked: [string, Record<string, string>][] = [];
  const checked = await withTypeScript({ readFile, configurationCheck: async (plan: string, buffers: Record<string, string>) => { asked.push([plan, buffers]); return { diagnostics: engine }; } } as unknown as Transport).check("/p/breaktest.config.ts", {});
  assert.deepEqual(asked, [["/p/breaktest.config.ts", files]]);
  assert.deepEqual(checked.diagnostics, engine);
  assert.equal(checked.browser, undefined);
  // The engine also says which flows and tests drive a browser.
  const browser = { flows: ["flows/shop.ts#default"], tests: ["load"] };
  const withBrowser = await withTypeScript({ readFile, configurationCheck: async () => ({ diagnostics: engine, browser }) } as unknown as Transport).check("/p/breaktest.config.ts", {});
  assert.deepEqual(withBrowser.browser, browser);
  // None does: the lists are empty, which is known, not the absence of an answer.
  const noBrowser = await withTypeScript({ readFile, configurationCheck: async () => ({ diagnostics: engine, browser: { flows: [], tests: [] } }) } as unknown as Transport).check("/p/breaktest.config.ts", {});
  assert.deepEqual(noBrowser.browser, { flows: [], tests: [] });
  // The browser preview's stand-in says only which flows drive a browser: the interface's own diagnostics stand.
  const standIn = await withTypeScript({ readFile, configurationCheck: async () => ({ browser }) } as unknown as Transport).check("/p/breaktest.config.ts", {});
  assert.deepEqual(standIn.diagnostics.map((d) => [d.code, d.message === "from the engine"]), [["ts-import", false]]);
  assert.deepEqual(standIn.browser, browser);

  const alone = await withTypeScript({ readFile, configurationCheck: async () => { throw "cannot start the engine (bt): No such file or directory"; } } as unknown as Transport).check("/p/breaktest.config.ts", {});
  assert.equal(alone.name, "Shop");
  assert.deepEqual(alone.diagnostics.map((d) => d.code), ["ts-import", "engine"]);
  assert.equal(alone.diagnostics[1].message, "The engine could not check the configuration: cannot start the engine (bt): No such file or directory");
});

test("request functions of an OpenAPI import, in modules the configuration only imports, are in the outline", async () => {
  const files: Record<string, string> = {
    "/p/breaktest.config.ts": `import { defineProject } from "breaktest";\nimport main from "./flows/main";\nimport "./api/shop/pets";\nexport default defineProject({ name: "Shop", tests: { smoke: { duration: "1m", flows: [{ flow: main, loops: 1 }] } } });\n`,
    "/p/flows/main.ts": `import { flow } from "breaktest";\nexport default flow({ name: "Main" }, async (vu) => { await vu.get("/"); });\n`,
    "/p/api/shop/pets.ts": `// pets: 2 requests imported from shop.json, with sample values.\nimport { type VU } from "breaktest";\n\n/** GET /pets: List the pets */\nexport async function listPets(vu: VU) {\n    await vu.get("/v2/pets", { name: "GET /pets", query: { limit: "5" } });\n}\n\n/** DELETE /pets/{petId} */\nexport async function deletePet(vu: VU) {\n    await vu.delete("/v2/pets/55048419", { name: "DELETE /pets/{petId}" });\n}\n`,
  };
  const api = withTypeScript({ readFile: async (path: string) => { if (!(path in files)) throw new Error(`missing ${path}`); return files[path]; } } as unknown as Transport);
  const checked = await api.check("/p/breaktest.config.ts", {});
  assert.deepEqual(checked.diagnostics, []);
  const functions = checked.outline.filter((n) => n.kind === "fragment");
  assert.deepEqual(functions.map((n) => [n.label, n.file, n.section]), [["listPets", "api/shop/pets.ts", "shared"], ["deletePet", "api/shop/pets.ts", "shared"]]);
  assert.deepEqual(functions.map((n) => n.children.map((c) => [c.kind, c.label])), [[["request", "GET /pets"]], [["request", "DELETE /pets/{petId}"]]]);
});
