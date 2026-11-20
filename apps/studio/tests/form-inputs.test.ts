// The form fields of the request form: the header table and `${…}` completion in inputs, both
// on the form model (the step as data, typescript-forms.ts).
import { test } from 'node:test';
import assert from 'node:assert/strict';

test('header table preserves string values, order and case-insensitive uniqueness', async () => {
  const {editHeader}=await import('../src/lib/header-edit.ts');
  const input={headers:{Accept:'text/plain','X-Count':'001'}};
  const renamed:any=editHeader(input,['headers'],{type:'name',name:'Accept',value:'accept'});
  assert.deepEqual(renamed,{headers:{accept:'text/plain','X-Count':'001'}});
  assert.throws(()=>editHeader(renamed,['headers'],{type:'name',name:'X-Count',value:'ACCEPT'}),/already exists/);
  const value:any=editHeader(renamed,['headers'],{type:'value',name:'X-Count',value:'false'});
  assert.equal(value.headers['X-Count'],'false');
  assert.deepEqual(Object.keys(value.headers),['accept','X-Count']);
  const moved:any=editHeader(value,['headers'],{type:'move',name:'X-Count',by:-1});
  assert.deepEqual(Object.keys(moved.headers),['X-Count','accept']);
  assert.equal(moved.headers['X-Count'],'false');
  assert.throws(()=>editHeader(input,['headers'],{type:'name',name:'Accept',value:'Bad Header'}),/valid HTTP/);
  assert.throws(()=>editHeader(input,['headers'],{type:'name',name:'Gone',value:'x-gone'}),/changed/);
  // Added headers get a free name; headers are made where there are none; one goes on removal.
  const added:any=editHeader(editHeader({headers:{'x-header':'1'}},['headers'],{type:'add'}),['headers'],{type:'add'});
  assert.deepEqual(Object.keys(added.headers),['x-header','X-Header-2','X-Header-3']);
  assert.deepEqual(editHeader({request:{path:'/'}},['request','headers'],{type:'add'}),{request:{path:'/',headers:{'X-Header':''}}});
  assert.deepEqual(editHeader(renamed,['headers'],{type:'remove',name:'accept'}),{headers:{'X-Count':'001'}});
  assert.throws(()=>editHeader({headers:'none'},['headers'],{type:'add'}),/name\/value mapping/);
  assert.deepEqual(input,{headers:{Accept:'text/plain','X-Count':'001'}},'the model edited is not changed');
});

test('the header table order is written back for every kind of header editor', async () => {
  const {editHeader} = await import('../src/lib/header-edit.ts');
  const {formModel, applyForm} = await import('../src/lib/typescript-forms.ts');
  const {typescriptOutline} = await import('../src/lib/typescript-plan.ts');
  const {getIn} = await import('../src/lib/form-value.ts');
  const headers = '{\n    "Accept": "text/plain",\n    // Correlate requests\n    "X-Request-ID": "123",\n}';
  const flow = `import { flow } from "breaktest";
  export default flow({ name: "F", overrides: { headers: ${headers} } }, async vu => {
    await vu.get("/", { headers: ${headers} });
  });`;
  const cases = [
    [`export default defineProject({ profiles: { local: { headers: ${headers} } } });`, 'profile', ['headers']],
    [flow, 'flow', ['overrides', 'headers']],
    [flow, 'request', ['headers']],
    [`export const shared = ${headers};`, 'headerProfile', []],
  ] as const;
  for (const [source, kind, path] of cases) {
    function nodeOf(text: string) {
      const rows = typescriptOutline(text).outline;
      return [...rows, ...rows.flatMap(row => row.children ?? [])].find(row => row.kind === kind)!;
    }
    const node = nodeOf(source), form = formModel(source, node)!;
    const next = applyForm(source, source, node, editHeader(form.data, [...form.path, ...path], {type:'move',name:'X-Request-ID',by:-1}));
    assert.match(next, /\/\/ Correlate requests\n    "X-Request-ID": "123",\n    "Accept": "text\/plain"/);
    assert.deepEqual(typescriptOutline(next).diagnostics, []);
    const reopened = formModel(next, nodeOf(next))!;
    assert.deepEqual(Object.keys(getIn(reopened.data, [...reopened.path, ...path])!), ['X-Request-ID','Accept']);
  }
});

test('variables of a field: the config, CSV columns, the flow and earlier requests of its file', async () => {
  const {fieldVariables}=await import('../src/lib/input-complete.ts');
  const config=`import { defineProject } from "breaktest";
export default defineProject({
    secrets: ["API_KEY"],
    profiles: {
        acc: { default: true, variables: { user: "demo" }, files: ["data/customers.csv", { file: "data/x.txt", variables: ["sku", "price"] }] },
        prod: { variables: { region: "eu" } },
    },
});`;
  const flow=`import { flow } from "breaktest";
export default flow({ name: "F", overrides: { variables: { lang: "en" } } }, async (vu) => {
    await vu.get("/login", { extract: { csrf: { css: "input" } } });
    vu.vars.cart = "1";
    await vu.get("/HERE");
    await vu.get("/later", { extract: { orderId: { jsonpath: "$.id" } } });
});`;
  const vars=fieldVariables(config,flow,flow.indexOf('await vu.get("/HERE")'),['email','firstName']);
  // Extracted later in the flow is not there yet.
  assert.deepEqual(vars.names,['cart','csrf','email','firstName','lang','price','region','sku','user']);
  assert.deepEqual(vars.secrets,['API_KEY']);
  // A single-file project is config and flow at once.
  const single=config.replace('profiles: {','profiles: {\n        local: { variables: { here: "1" } },');
  assert.ok(fieldVariables(single,single,0).names.includes('here'));
  assert.deepEqual(fieldVariables(single,single,0).secrets,['API_KEY']);
});

test('completion inserts vu.vars expressions the form writes back as TypeScript', async () => {
  const {variableInputSuggestions}=await import('../src/lib/input-complete.ts');
  const vars={names:['token','user-id'],secrets:['API_KEY']};
  // Typed by name or by its vu.vars form; the rest of the field stays.
  assert.deepEqual(variableInputSuggestions(vars,'Bearer ${tok',12)[0],{label:'vu.vars.token',detail:'variable',value:'Bearer ${vu.vars.token}',cursor:23});
  assert.equal(variableInputSuggestions(vars,'Bearer ${vu.vars.to',19)[0].value,'Bearer ${vu.vars.token}');
  assert.equal(variableInputSuggestions(vars,'${tok}/tail',5)[0].value,'${vu.vars.token}/tail');
  assert.equal(variableInputSuggestions(vars,'${user',6)[0].value,'${vu.vars["user-id"]}');
  // The API's own values; no YAML template functions.
  const all=variableInputSuggestions(vars,'${',2).map((s)=>s.label);
  assert.deepEqual(all,['vu.vars.token','vu.vars["user-id"]','vu.secret("API_KEY")','vu.id','vu.iteration']);
  assert.equal(variableInputSuggestions(vars,'${rand',6).length,0);
  // `$${` is text.
  assert.deepEqual(variableInputSuggestions(vars,'$${tok',6),[]);
  assert.ok(variableInputSuggestions(vars,'$$${tok',7).length);
});

test('a completed value is written as TypeScript and reads back the same', async () => {
  const {variableInputSuggestions}=await import('../src/lib/input-complete.ts');
  const {formModel,applyForm}=await import('../src/lib/typescript-forms.ts');
  const {typescriptOutline}=await import('../src/lib/typescript-plan.ts');
  const source=`import { flow } from "breaktest";\nexport default flow({ name: "F" }, async (vu) => {\n    await vu.get("/a", { name: "A", headers: { authorization: "x" } });\n});`;
  const node=typescriptOutline(source).outline[0].children[0];
  const value=variableInputSuggestions({names:['token'],secrets:[]},'Bearer ${to',11)[0].value;
  const model=formModel(source,node)!, plan:any=structuredClone(model.data);
  plan.flows.flow.steps[0].request.headers.authorization=value;
  const next=applyForm(source,source,node,plan);
  assert.match(next,/"authorization": `Bearer \$\{vu\.vars\.token\}`/);
  const again=formModel(next,typescriptOutline(next).outline[0].children[0])!;
  assert.equal((again.data as any).flows.flow.steps[0].request.headers.authorization,'Bearer ${vu.vars.token}');
});
