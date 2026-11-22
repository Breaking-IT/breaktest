import {test} from 'node:test';
import assert from 'node:assert/strict';
import {schemaAt, schemaVariants, variantIndex, fieldValue, editFormValue, addFormItem, renameFormKey, resolveSchema} from '../src/lib/form-schema.ts';
// A TypeScript request's form model is `{request: options}`.
const path=['request'];

test('form changes retain unknown properties, key order and string types',()=>{
  const source:any={request:{path:'/items',report:'always',extract:{token:{regex:'token=(.*)',default:'',required:false}},futureSetting:{nested:[1,'two']}}};
  let next:any=editFormValue(source,[...path,'report'],'onError');
  next=editFormValue(next,[...path,'extract','token','default'],'001');
  const request=next.request;
  assert.equal(request.report,'onError');
  assert.deepEqual(Object.keys(request),['path','report','extract','futureSetting']);
  assert.equal(request.extract.token.default,'001');
  assert.deepEqual(request.futureSetting,{nested:[1,'two']});
  assert.equal(source.request.report,'always','the model edited is not changed');
  assert.equal(fieldValue('false',schemaAt([...path,'extract','token','default'])),'false');
  assert.equal(fieldValue('12',schemaAt(['profiles','local','http','maxConnectionsPerHost'])),12);
  assert.throws(()=>fieldValue('1.5',schemaAt(['profiles','local','http','maxConnectionsPerHost'])),/number/);
});

test('forms find nested schemas for all parity controls and structured values',()=>{
  for(const field of ['pacing','newUserEachIteration','stages']) assert.ok(schemaVariants(schemaAt(['tests','load','flows',0,field])).length);
  for(const field of ['from','which','required','xpath','boundary']) assert.ok(schemaVariants(schemaAt([...path,'extract','token',field])).length);
  const input=schemaAt([...path,'extract','token','from']);
  assert.ok(schemaVariants(input)[variantIndex(input,{variable:'page'})].properties?.variable);
  const status=schemaAt([...path,'assert',0,'status']);
  assert.equal(schemaVariants(status)[variantIndex(status,[200,'3xx'])].type,'array');
  const stage=schemaAt(['tests','load','flows',0,'stages',0]);
  assert.ok(schemaVariants(stage)[0].properties.rampTo);
  assert.equal(schemaVariants(input).some(v=>v.type==='string' && v.properties),false);
});

test('legacy extractor fields migrate individually without duplicate aliases',()=>{
  const source={request:{path:'/',extract:{id:{regex:'(.*)',match:'all',source:'responseHeaders'}}}};
  const which=editFormValue(source,[...path,'extract','id','which'],'random');
  const from:any=editFormValue(which,[...path,'extract','id','from'],{variable:'page'});
  const extract=from.request.extract.id;
  assert.deepEqual(extract,{regex:'(.*)',which:'random',from:{variable:'page'}});
});

test('nested lists and map renames preserve sibling checks and key order',()=>{
  const source={request:{path:'/',extract:{first:{regex:'x'},token:{regex:'abc'},last:{regex:'y'}},assert:[{status:[200,'3xx']},{not:{contains:'error'}}]}};
  let next:any=renameFormKey(source,[...path,'extract'],'token','csrf');
  next=addFormItem(next,[...path,'assert'],{size:{max:'2MB'}});
  next=editFormValue(next,[...path,'assert',1,'not','contains'],'fatal');
  const request=next.request;
  assert.deepEqual(request.assert,[{status:[200,'3xx']},{not:{contains:'fatal'}},{size:{max:'2MB'}}]);
  assert.deepEqual(request.extract,{first:{regex:'x'},csrf:{regex:'abc'},last:{regex:'y'}});
  assert.deepEqual(Object.keys(request.extract),['first','csrf','last']);
  assert.throws(()=>renameFormKey({values:{one:1,two:2}},['values'],'one','two'),/already exists/);
  assert.throws(()=>renameFormKey({values:{one:1}},['values'],'one',' '),/nonempty/);
  // A name every object has through its prototype is free.
  assert.deepEqual(renameFormKey({values:{one:1}},['values'],'one','toString'),{values:{toString:1}});
});

test('const-based enums choose the existing value and complete all choices',()=>{
  const scope=schemaAt(['flows','main','onError']);
  const variants=schemaVariants(scope);
  assert.equal(variants[variantIndex(scope,'continue')].const,'continue');
  assert.equal(variants[variantIndex(scope,'stop')].const,'stop');
  assert.deepEqual(variants.map((v:any)=>v.const),['stop','continue','stopUser','stopTest']);
});

test('the parallel limit has no default value (every branch at once) and is written only when set',async()=>{
  const {formDefault}=await import('../src/lib/form-schema.ts');
  const at=['parallel','maxConcurrency'];
  assert.equal(formDefault(at,schemaAt(at)),undefined);
  const source={parallel:{}};
  const set:any=editFormValue(source,at,4);
  assert.equal(set.parallel.maxConcurrency,4);
  assert.deepEqual(editFormValue(set,at,undefined,true),source);
});

test('a step form model gets the forms of its kind',()=>{
  assert.deepEqual(schemaAt(['request','assert']),resolveSchema({$ref:'#/$defs/Request'}).properties.assert);
  assert.deepEqual(resolveSchema(schemaAt(['think'])),resolveSchema({$ref:'#/$defs/Think'}));
  assert.deepEqual(Object.keys(schemaVariants(schemaAt(['transaction']))[0].properties),['name']);
  const parallel=schemaVariants(schemaAt(['parallel']));
  assert.equal(parallel.length,1);
  assert.deepEqual(Object.keys(parallel[0].properties),['maxConcurrency']);
  assert.equal(parallel[0].properties.maxConcurrency.minimum,1);
  // Paths of a plan start at the plan.
  assert.ok(schemaVariants(schemaAt(['flows','main','overrides','http']))[0].properties.responseTimeout);
});
