// The form fields of the request form: the header table and `${…}` completion in inputs, both
// on the form model (the step as data, typescript-forms.ts).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { parseDocument, stringify } from 'yaml';

test('header table preserves string values, comments, order and case-insensitive uniqueness', async () => {
  const {editHeader}=await import('../src/lib/header-edit.ts');
  const input='headers:\n  Accept: text/plain # keep this\n  X-Count: "001"\n';
  const renamed=editHeader(input,['headers'],{type:'name',name:'Accept',value:'accept'});
  assert.match(renamed, /keep this/);
  assert.throws(()=>editHeader(renamed,['headers'],{type:'name',name:'X-Count',value:'ACCEPT'}),/already exists/);
  const value=editHeader(renamed,['headers'],{type:'value',name:'X-Count',value:'false'});
  assert.equal(parseDocument(value).toJS().headers['X-Count'],'false');
  assert.deepEqual(Object.keys(parseDocument(value).toJS().headers),['accept','X-Count']);
  assert.throws(()=>editHeader(input,['headers'],{type:'name',name:'Accept',value:'Bad Header'}),/valid HTTP/);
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
  const {parse}=await import('yaml');
  const source=`import { flow } from "breaktest";\nexport default flow({ name: "F" }, async (vu) => {\n    await vu.get("/a", { name: "A", headers: { authorization: "x" } });\n});`;
  const node=typescriptOutline(source).outline[0].children[0];
  const value=variableInputSuggestions({names:['token'],secrets:[]},'Bearer ${to',11)[0].value;
  const model=formModel(source,node)!, plan=parse(model.yaml);
  plan.flows.flow.steps[0].request.headers.authorization=value;
  const next=applyForm(source,source,node,stringify(plan));
  assert.match(next,/"authorization": `Bearer \$\{vu\.vars\.token\}`/);
  const again=formModel(next,typescriptOutline(next).outline[0].children[0])!;
  assert.equal(parse(again.yaml).flows.flow.steps[0].request.headers.authorization,'Bearer ${vu.vars.token}');
});
