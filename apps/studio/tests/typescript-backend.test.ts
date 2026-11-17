import { test } from "node:test";
import assert from "node:assert/strict";
import { withTypeScript, YAML_UNSUPPORTED } from "../src/lib/typescript-backend.ts";
import type { FileEntry, Transport } from "../src/lib/backend.ts";

test("static multi-file outline expands imported helpers with distinct caller identities", async()=>{
  const files:Record<string,string>={
    '/project/flow.ts':`import {flow} from "breaktest"; import {home as openHome} from './home'; export default flow({name:'Shop'},async vu=>{await openHome(vu); await openHome(vu);});`,
    '/project/home.ts':`export async function home(vu) { await vu.get('/home',{name:'Home',rec:'r1'}); }`,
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

test("a project opens by its breaktest.config.ts or a .ts file; a YAML plan gets a clear message", async () => {
  const config = `import { defineProject } from "breaktest";\nimport { a } from "./flows/a";\nexport default defineProject({ name: "Shop", tests: { load: { duration: "1m", flows: [{ flow: a, loops: 1 }] } } });\n`;
  const files: Record<string, string> = {
    "/p/breaktest.config.ts": config,
    "/p/flows/a.ts": `import { flow } from "breaktest";\nexport const a = flow({ name: "A" }, async (vu) => { await vu.get("/a"); });\n`,
    "/y/breaktest.yaml": "version: 3\nname: Old\n",
  };
  const entry = (name: string): FileEntry => ({ name, path: name, dir: false, size: 1, children: [] });
  const listings: Record<string, FileEntry[]> = { "/y": [entry("breaktest.yaml")], "/empty": [entry("notes.txt")] };
  const read: string[] = [];
  const api = withTypeScript({
    readFile: async (path: string) => { read.push(path); if (!(path in files)) throw new Error(`missing ${path}`); return files[path]; },
    listFiles: async (dir: string) => { if (!(dir in listings)) throw new Error(`no folder ${dir}`); return listings[dir]; },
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
  // YAML: a plan file, or a folder that only has a breaktest.yaml.
  await assert.rejects(api.open("/y/breaktest.yaml"), { message: YAML_UNSUPPORTED });
  await assert.rejects(api.open("/y/plan.yml"), { message: YAML_UNSUPPORTED });
  await assert.rejects(api.open("/y"), { message: YAML_UNSUPPORTED });
  await assert.rejects(api.check("/y/breaktest.yaml", {}), { message: YAML_UNSUPPORTED });
  assert.ok(!read.includes("/y/breaktest.yaml"), "a YAML plan is not read");
  assert.match(YAML_UNSUPPORTED, /^YAML plans are no longer supported; open a TypeScript project \(breaktest\.config\.ts\)$/);
  // Neither a project nor a YAML plan.
  await assert.rejects(api.open("/empty"), /not a TypeScript project/);
  await assert.rejects(api.open("/nowhere"), /not a TypeScript project/);
});
