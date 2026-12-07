import { test } from "node:test";
import assert from "node:assert/strict";
import { addTypeScriptStep, editControlField, controlFields, changeSamplerRewrite, samplerRewriteRows, parseSource, insertSamplerRewrite, insertBrowserAllowance, browserAllowanceUrlProblem, typescriptOutline, editTypeScriptProperty, replaceTypeScriptNode, moveTypeScriptStatement } from "../src/lib/typescript-plan.ts";
import { formModel } from "../src/lib/typescript-forms.ts";
import { requestIds } from "../src/lib/request-ids.ts";
import { scanVars } from "../src/lib/list-vars.ts";
const source = `import { flow } from "breaktest";
export default flow({name: "Recorded"}, async vu => {
  // First request comment
  await vu.get("/one", { name: "One", id: "r1", after(response, sample) { sample.fail("bad"); } });
  await vu.parallel([
    () => vu.get("/two", {name: "Two"}),
    async () => { await vu.get("/three", {name: "Three"}); }
  ], {concurrency: 2});
  await Promise.all([vu.get("/four")]);
});`;
test("structured TypeScript outline preserves after/parallel and unsupported code", () => {
  const checked=typescriptOutline(source);
  assert.equal(checked.diagnostics.length,0);
  const flow=checked.outline[0];
  assert.equal(flow.kind,"flow"); assert.equal(flow.children[0].kind,"request");
  assert.equal(flow.children[0].children[0].label,"After response");
  assert.equal(flow.children[1].children.length,2);
  assert.equal(flow.children[2].kind,"code");
});
test("property edit preserves surrounding comments and rejects stale/unsafe edits", () => {
  const node=typescriptOutline(source).outline[0].children[0];
  const next=editTypeScriptProperty(source,source,node,"name",'"Renamed"');
  assert.ok(next.includes('// First request comment')); assert.ok(next.includes('id: "r1"'));
  assert.ok(next.includes('sample.fail("bad")'));
  assert.throws(()=>editTypeScriptProperty(source+'\n',source,node,"name",'"New"'),/changed/);
  const spread=source.replace('name: "One",','...options, name: "One",');
  assert.throws(()=>editTypeScriptProperty(spread,spread,typescriptOutline(spread).outline[0].children[0],"name",'"New"'),/Computed/);
});
test("after code edits and same-line calls use independent spans", () => {
  const node=typescriptOutline(source).outline[0].children[0].children[0];
  const next=replaceTypeScriptNode(source,source,node,'after(response, sample) { sample.fail("changed"); }');
  assert.ok(next.includes('sample.fail("changed")'));
  const line='export default flow({}, async vu => { await vu.get("/a", {}); await vu.get("/b", {}); });';
  const nodes=typescriptOutline(line).outline[0].children;
  assert.notDeepEqual(nodes[0].path,nodes[1].path);
});
test("substantial recording reorders sibling requests without losing comments or IDs", () => {
  const recording='export default flow({name:"Large"}, async vu => {\n'+Array.from({length:300},(_,i)=>`// Request ${i}\nawait vu.get("/${i}", {name:"Request ${i}", id:"r${i}"});`).join('\n')+'\n});';
  const nodes=typescriptOutline(recording).outline[0].children;
  assert.equal(nodes.length,300);
  const moved=moveTypeScriptStatement(recording,recording,nodes[0],nodes[299],"after");
  assert.equal(typescriptOutline(moved).outline[0].children.length,300);
  assert.ok(moved.indexOf('id:"r299"') < moved.indexOf('id:"r0"'));
  assert.ok(moved.includes('// Request 0'));
});

test("runtime call spans use UTF-8 bytes and reject stale source hashes", async () => {
  const {locateTypeScriptCall}=await import('../src/lib/typescript-plan.ts');
  const source='// café\nexport default flow({}, async vu => { await vu.get("/a", {}); await vu.get("/b", {}); });';
  const call='vu.get("/b", {})', start=source.indexOf(call);
  const hash=Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',new TextEncoder().encode(source))),b=>b.toString(16).padStart(2,'0')).join('');
  const path=['@ts','flow.ts',String(new TextEncoder().encode(source.slice(0,start)).length),String(new TextEncoder().encode(source.slice(0,start+call.length)).length),hash];
  assert.equal((await locateTypeScriptCall(source,path))?.label,'GET /b');
  assert.equal(await locateTypeScriptCall(source+'\n',path),null);
});

test("recorded response selections add native rules while preserving comments and after", async()=>{
  const {addTypeScriptResponseRule}=await import('../src/lib/typescript-plan.ts');
  let text=source, node=typescriptOutline(text).outline[0].children[0];
  text=addTypeScriptResponseRule(text,text,node,{kind:'assert',value:{contains:'Expected'},label:'body check'}).text;
  node=typescriptOutline(text).outline[0].children[0];
  text=addTypeScriptResponseRule(text,text,node,{kind:'extract',name:'token',value:{jsonpath:'$.token'},label:'token'}).text;
  assert.ok(text.includes('"check"')||text.includes('check:'));assert.ok(text.includes('$.token'));
  assert.ok(text.includes('// First request comment'));assert.ok(text.includes('sample.fail("bad")'));
  assert.equal(typescriptOutline(text).diagnostics.length,0);
});
test("try catch finally and switch expose nested native requests", () => {
  const result=typescriptOutline(`export default flow({},async vu=>{try{await vu.get('/a')}catch(error){await vu.get('/b')}finally{switch(vu.iteration){case 1: await vu.get('/c');break;default:{await vu.get('/d')}}}})`);
  const all=(nodes:any[]):any[]=>nodes.flatMap(n=>[n,...all(n.children)]);
  assert.equal(all(result.outline).filter(n=>n.kind==='request').length,4);
});

test("HEAD is an editable request with a recording ID and a header extractor", () => {
  const text = `export default flow({}, async vu => {
    await vu.head("/health", {
      id: "health",
      extract: { tag: { header: "etag" } },
    });
  });`;
  const node = typescriptOutline(text).outline[0].children[0];
  assert.equal(node.kind, "request");
  assert.equal(formModel(text, node)?.kind, "request");
  const file = parseSource(text, "flow.ts");
  assert.deepEqual(requestIds(file).map(id => text.slice(id.from, id.to).trim()), ['id: "health",']);
  const [tag] = scanVars(file, "flow.ts");
  assert.equal(tag.name, "tag");
  assert.match(tag.detail, /extracted by HEAD \/health/);
});

test("registered credentials are one step, shown by the URL they cover and edited as code", async () => {
  const { typescriptOutline } = await import("../src/lib/typescript-plan.ts");
  const { formModel } = await import("../src/lib/typescript-forms.ts");
  const text = `export default flow({}, async vu => {
    vu.auth.add({
        url: \`https://\${vu.vars.fedHost}/adfs/ls/\`,
        username: vu.vars.user,
        password: vu.vars.password,
        domain: "BZ",
        mechanism: "ntlm",
    });
    await vu.get("/home");
});`;
  const checked = typescriptOutline(text);
  const [auth, request] = checked.outline[0].children;
  assert.deepEqual({ kind: auth.kind, label: auth.label, detail: auth.detail }, { kind: "auth", label: "Credentials https://${vu.vars.fedHost}/adfs/ls/", detail: "ntlm" });
  assert.equal(request.kind, "request");
  assert.equal(formModel(text, auth), null);
});

test("insert the URL allowance before the owning transaction, retaining its comment and receiver", () => {
  const script = `export default flow({}, async user => {
  // The page can refresh its credentials during navigation.
  await user.transaction("Home", () => page.goto("/"));
});`;
  const target = typescriptOutline(script).outline[0].children[0];
  const url = 'https://example.test/refresh?v=1';
  const after = insertBrowserAllowance(script, target, url, 401);
  assert.equal(after, script.replace('  //', '  user.allowedBrowserErrors.add({ url: "https://example.test/refresh?v=1", status: 401 });\n  //'));
  const next = typescriptOutline(after).outline[0].children[1];
  assert.equal(insertBrowserAllowance(after, next, url, 401), after);
  const pattern = insertBrowserAllowance(script, target, "example.test/api/**");
  assert.match(pattern, /user\.allowedBrowserErrors\.add\(\{ url: "example\.test\/api\/\*\*" \}\);/);
});

test("browser error rule URLs are exact URLs or block-style patterns", () => {
  for (const ok of ["https://example.test/a?b=1", "example.test", "*.example.test", "localhost:8080", "example.test/api/**", "https://example.test/auth/*", "**/collect?**"])
    assert.equal(browserAllowanceUrlProblem(ok), "", ok);
  for (const bad of ["", "  ", "https://example.test/#top", "ws://example.test/", "example.test/a b", "example.test/{a,b}", "example.test/***"])
    assert.notEqual(browserAllowanceUrlProblem(bad), "", bad);
});

test("adds project sampler rewrites in order and preserves an existing rule", () => {
  const config = "export default defineProject({ tests: {}, });";
  const first = insertSamplerRewrite(config, "/guide/[0-9]+/", "/guide/{channel}/");
  const next = insertSamplerRewrite(first, "/thumbnail/[0-9]+", "/thumbnail/{id}");
  assert.equal(insertSamplerRewrite(next, "/guide/[0-9]+/", "/guide/{channel}/"), next);
  const commented = "export default defineProject({\n  tests: {} // keep this with tests\n});";
  assert.ok(insertSamplerRewrite(commented, "a", "b").includes("tests: {}, // keep this with tests\n  samplerNameRewrites:"));
  assert.ok(next.indexOf("/guide/") < next.indexOf("/thumbnail/"));
  assert.equal(typescriptOutline(next).diagnostics.length, 0);
  assert.throws(() => insertSamplerRewrite("export default defineProject({ samplerNameRewrites: rules });", "a", "b"), /code editor/);
});

test("writes one sampler rewrite per line for new and existing inline arrays", () => {
  const fields = '{ pattern: "a", replacement: "A" }, { pattern: "b", replacement: "B" }';
  for (const original of ["", "    samplerNameRewrites: [" + fields + "],\r\n"]) {
    const source = "export default defineProject({\r\n    tests: {},\r\n" + original + "});";
    const next = insertSamplerRewrite(source, "c", "C");
    const rows = next.split("\r\n").filter(line => line.includes("pattern:"));
    assert.equal(rows.length, original ? 3 : 1);
    assert.ok(rows.every(line => /^ {8}\{ pattern: .*\}, *$/.test(line)), next);
    assert.ok(next.includes("\r\n    ],"));
  }
});

test("allow and remove browser errors are editable steps on the scoped user", () => {
  let text = "export default flow({}, async user => {});";
  const flow = () => typescriptOutline(text).outline[0];
  const step = () => flow().children[0];
  const edit = (name: string, value: string) => { text = editControlField(text, step(), name, value); };
  text = addTypeScriptStep(text, text, flow(), "allowBrowserError", "inside").text;
  assert.match(text, /user\.allowedBrowserErrors\.add/);
  assert.equal(step().kind, "allowBrowserError");
  edit("url", "https://example.test/refresh");
  edit("status", "401");
  assert.ok(!controlFields(text, step()).some(f => f.name === "networkError"));
  edit("method", "POST");
  edit("status", "");
  edit("networkError", "net::ERR_CONNECTION_RESET");
  edit("method", "");
  assert.equal(typescriptOutline(text).diagnostics.length, 0);
  assert.match(text, /url: "https:\/\/example.test\/refresh", networkError: "net::ERR_CONNECTION_RESET"/);
  text = addTypeScriptStep(text, text, step(), "removeBrowserAllowance", "after").text;
  assert.equal(flow().children[1].kind, "removeBrowserAllowance");
  text = 'export default flow({}, async user => { await user.background({key:"poll"}, async child => {}); });';
  const nested = addTypeScriptStep(text, text, step(), "allowBrowserError", "inside").text;
  assert.match(nested, /child\.allowedBrowserErrors\.add/);
});

test("project UI edits literal rewrite fields in place and preserves computed rows", () => {
  let text = 'export default defineProject({ samplerNameRewrites: [external, { replacement: "logo", /* matcher */ pattern: "png" }, { pattern: "js", replacement: "app" }] });';
  assert.equal(samplerRewriteRows(text)[0], null);
  text = changeSamplerRewrite(text, 1, {pattern:"[0-9]+", replacement:"{id}"});
  assert.ok(text.includes('replacement: "{id}", /* matcher */ pattern: "[0-9]+"'));
  text = changeSamplerRewrite(text, 1, null);
  assert.deepEqual(samplerRewriteRows(text).map(row => row?.pattern), [undefined, "js"]);
  assert.throws(() => changeSamplerRewrite(text, 0, null));
});
