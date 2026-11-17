import { test } from "node:test";
import assert from "node:assert/strict";
import { withTypeScript } from "../src/lib/typescript-backend.ts";
import type { Backend } from "../src/lib/backend.ts";

test("static multi-file outline expands imported helpers with distinct caller identities", async()=>{
  const files:Record<string,string>={
    '/project/flow.ts':`import {flow} from "breaktest"; import {home as openHome} from './home'; export default flow({name:'Shop'},async vu=>{await openHome(vu); await openHome(vu);});`,
    '/project/home.ts':`export async function home(vu) { await vu.get('/home',{name:'Home',rec:'r1'}); }`,
  };
  const backend=withTypeScript({readFile:async(path:string)=>{if(!(path in files))throw new Error('missing');return files[path];}} as Backend);
  const checked=await backend.check('/project/flow.ts',{});
  assert.equal(checked.diagnostics.length,0);
  const flow=checked.outline.find(n=>n.kind==='flow')!;
  assert.equal(flow.detail,'flow.ts#default');
  assert.equal(flow.children[0].children[0].kind,'request');
  assert.notDeepEqual(flow.children[0].children[0].path,flow.children[1].children[0].path);
  assert.equal(flow.children[0].children[0].file,'home.ts');
});
