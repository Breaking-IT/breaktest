import {test} from 'node:test';
import assert from 'node:assert/strict';
import {parseDocument} from 'yaml';
import {schemaAt, schemaVariants, formVariants, variantIndex, fieldValue, editFormValue, addFormItem, renameFormKey, arrayItemSeed} from '../src/lib/form-schema.ts';
import {variableInputSuggestions, variableNames} from '../src/lib/input-complete.ts';
const path=['flows','browse','steps',0,'request'];

test('form changes retain comments, unknown properties and string types',()=>{
  const source=`# Plan\nflows:\n  browse:\n    steps:\n      - request:\n          path: /items # endpoint\n          report: always # reporting\n          extract:\n            token: {regex: 'token=(.*)', default: '', required: false}\n          futureSetting: {nested: [1, two]}\n`;
  let next=editFormValue(source,[...path,'report'],'onError');
  next=editFormValue(next,[...path,'extract','token','default'],'001');
  assert.match(next, /report: onError # reporting/);
  assert.match(next, /# endpoint/);
  const request=parseDocument(next).toJS().flows.browse.steps[0].request;
  assert.equal(request.extract.token.default,'001');
  assert.deepEqual(request.futureSetting,{nested:[1,'two']});
  assert.equal(fieldValue('false',schemaAt([...path,'extract','token','default'])),'false');
  assert.equal(fieldValue('000',schemaAt(['flows','browse','steps',0,'counter','format'])),'000');
  assert.equal(fieldValue('12',schemaAt(['profiles','local','http','maxConnectionsPerHost'])),12);
  assert.throws(()=>fieldValue('1.5',schemaAt(['profiles','local','http','maxConnectionsPerHost'])),/number/);
});

test('forms find nested schemas for all parity controls and structured values',()=>{
  for(const field of ['maxRate','rateScope','startAfter','stages']) assert.ok(schemaVariants(schemaAt(['tests','load','flows',0,field])).length);
  for(const field of ['from','which','required','xpath','boundary']) assert.ok(schemaVariants(schemaAt([...path,'extract','token',field])).length);
  const input=schemaAt([...path,'extract','token','from']);
  assert.ok(schemaVariants(input)[variantIndex(input,{variable:'page'})].properties?.variable);
  const status=schemaAt([...path,'assert',0,'status']);
  assert.equal(schemaVariants(status)[variantIndex(status,[200,'3xx'])].type,'array');
  const stage=schemaAt(['tests','load','flows',0,'stages',0]);
  assert.ok(schemaVariants(stage)[0].properties.rampTo);
  const step=schemaAt(['flows','browse','steps',0]);
  assert.ok(schemaVariants(step)[variantIndex(step,{choose:{by:'random',options:[]}})].properties.choose);
  const scalar=schemaAt(['flows','browse','steps',0,'repeat','count']);
  assert.equal(schemaVariants(scalar)[variantIndex(scalar,'${count}')].type,'string');
  assert.equal(schemaVariants(scalar)[variantIndex(scalar,3)].type,'number');
  assert.equal(schemaVariants(input).some(v=>v.type==='string' && v.properties),false);
});

test('legacy extractor fields migrate individually without duplicate aliases',()=>{
  const source='flows: {browse: {steps: [{request: {path: /, extract: {id: {regex: "(.*)", match: all, source: responseHeaders}}}}]}}';
  const which=editFormValue(source,[...path,'extract','id','which'],'random');
  const from=editFormValue(which,[...path,'extract','id','from'],{variable:'page'});
  const extract=parseDocument(from).toJS().flows.browse.steps[0].request.extract.id;
  assert.deepEqual(extract,{regex:'(.*)',which:'random',from:{variable:'page'}});
});

test('nested lists and map renames preserve sibling checks and comments',()=>{
  const source=`flows:\n  browse:\n    steps:\n      - request:\n          path: /\n          extract:\n            token: # token comment\n              regex: abc\n          assert:\n            - status: [200, 3xx] # acceptable statuses\n            - not: {contains: error}\n`;
  let next=renameFormKey(source,[...path,'extract'],'token','csrf');
  next=addFormItem(next,[...path,'assert'],{size:{max:'2MB'}});
  next=editFormValue(next,[...path,'assert',1,'not','contains'],'fatal');
  const checks=parseDocument(next).toJS().flows.browse.steps[0].request.assert;
  assert.deepEqual(checks,[{status:[200,'3xx']},{not:{contains:'fatal'}},{size:{max:'2MB'}}]);
  assert.match(next, /# acceptable statuses/); assert.match(next, /# token comment/);
  assert.throws(()=>renameFormKey('values: {one: 1, two: 2}',['values'],'one','two'),/already exists/);
});

test('a new item of a step list starts as a request to /',()=>{
  const seeded=arrayItemSeed(['flows','browse','setup'],schemaAt(['flows','browse','setup',0]));
  assert.deepEqual(seeded,{request:{path:'/'}});
});

test('function completion in a form field keeps trailing text and puts the caret inside the arguments',()=>{
  const text='profiles: {local: {variables: {token: value}}}';
  const input=variableInputSuggestions({text},'id=${rand}/tail',9).find(s=>s.label==='random(min, max)')!;
  assert.equal(input.value,'id=${random()}/tail');
  assert.equal(input.cursor,12);
  assert.ok(variableInputSuggestions({text},'$$${u',5).some(s=>s.label==='uuid()'));
  assert.deepEqual(variableInputSuggestions({text},'$${u',4),[]);
});

test('variable hints of a form include lifecycle, choice, counter and called fragment outputs without recursion',()=>{
  const text=`flows:
  browse:
    setup: [{counter: {variable: visit}}]
    steps:
      - choose: {by: random, options: [{steps: [{random: {variable: chance, min: 1, max: 10}}]}]}
      - repeat: {count: 2, index: loop, steps: [{call: shared}]}
    teardown: [{set: {finished: yes}}]
shared:
  transactions:
    shared:
      steps:
        - request: {path: /, extract: {ids: {jsonpath: '$.*', which: all, compat: jmeterNames}}}
        - call: shared
`;
  assert.deepEqual(variableNames(text,text.length,['flows','browse']),['chance','finished','ids','ids_count','ids_matchNr','loop','visit']);
});

test('const-based enums choose the existing value and complete all choices',()=>{
  const scope=schemaAt(['tests','load','flows',0,'rateScope']);
  const variants=schemaVariants(scope);
  assert.equal(variants[variantIndex(scope,'user')].const,'user');
  assert.equal(variants[variantIndex(scope,'workload')].const,'workload');
  assert.deepEqual(variants.map((v:any)=>v.const),['workload','user']);
});

test('a throttle form does not offer a bare string as its type',()=>{
  const at=['flows','browse','steps',0,'throttle'];
  const spec=schemaAt(at);
  assert.equal(schemaVariants(spec).length,2);
  assert.equal(formVariants(spec,at,undefined).length,1);
  assert.equal(formVariants(spec,at,{rate:'1/s'}).length,1);
  assert.equal(formVariants(spec,at,'1/s').length,2);
});

test('the parallel limit shows the engine default and is written only when set',async()=>{
  const {formDefault}=await import('../src/lib/form-schema.ts');
  const at=['flows','browse','steps',0,'parallel','maxConcurrency'];
  assert.equal(formDefault(at,schemaAt(at)),100);
  const source='flows:\n  browse:\n    steps:\n      - parallel:\n          steps: []\n';
  assert.doesNotMatch(source,/maxConcurrency/);
  const set=editFormValue(source,at,4);
  assert.equal(parseDocument(set).toJS().flows.browse.steps[0].parallel.maxConcurrency,4);
  assert.doesNotMatch(editFormValue(set,at,undefined,true),/maxConcurrency/);
});

test('a step at the top of a form model gets the same forms as one inside a flow',()=>{
  const inFile=schemaVariants(schemaAt(['steps',3,'transaction','steps',1,'parallel']));
  assert.equal(inFile.length,1);
  assert.deepEqual(Object.keys(inFile[0].properties),['maxConcurrency','steps']);
  assert.deepEqual(schemaAt(['steps',0,'parallel']),schemaAt(['flows','main','steps',0,'parallel']));
  assert.deepEqual(schemaAt(['overrides','http']),schemaAt(['flows','main','overrides','http']));
});
