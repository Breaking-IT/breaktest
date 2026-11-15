import { test } from 'node:test';
import assert from 'node:assert/strict';
import { parseDocument } from 'yaml';
import { EditorState } from '@codemirror/state';
import { moveNode, accepts } from '../src/lib/plan-edit.ts';
import { namedFolds, namedYamlFolding, collapseNamed, revealLine } from '../src/lib/yaml-fold.ts';

const text = `# Plan comment
flows:
  main:
    steps:
      - request: # A comment
          name: A
          path: /a
      - transaction:
          name: Group
          steps:
            - request:
                name: B
                path: /b
      - request:
          name: C
          path: /c
  empty:
    steps: []
`;
const a = { kind: 'request', path: ['flows','main','steps','0','request'] };
const group = { kind: 'transaction', path: ['flows','main','steps','1','transaction'] };
const b = { kind: 'request', path: [...group.path,'steps','0','request'] };
const c = { kind: 'request', path: ['flows','main','steps','2','request'] };
test('moves downward and upward within a list, carrying comments', () => {
  const result = moveNode(text,a,c,'after');
  const steps = parseDocument(result.text).toJS().flows.main.steps;
  assert.deepEqual(steps.map((s: any) => (s.request ?? s.transaction).name), ['Group','C','A']);
  assert.match(result.text, /# Plan comment/); assert.match(result.text, /# A comment/);
  assert.deepEqual(result.path,['flows','main','steps','2','request']);
  const restored = moveNode(result.text,{...a,path:result.path},{kind:'transaction',path:['flows','main','steps','0','transaction']},'before');
  assert.equal(parseDocument(restored.text).toJS().flows.main.steps[0].request.name,'A');
});
test('moves into groups and empty flows, tracking shifted ancestor indexes', () => {
  const nested=moveNode(text,a,group,'inside');
  assert.deepEqual(nested.path,['flows','main','steps','0','transaction','steps','1','request']);
  assert.equal(parseDocument(nested.text).toJS().flows.main.steps[0].transaction.steps[1].request.name,'A');
  const empty=moveNode(text,b,{kind:'flow',path:['flows','empty']},'inside');
  assert.equal(parseDocument(empty.text).toJS().flows.empty.steps[0].request.name,'B');
});
test('rejects self/descendant and incompatible drops', () => {
  assert.equal(accepts(group,b,'inside'),false);
  assert.throws(() => moveNode(text,group,b,'before'));
  assert.equal(accepts(a,{kind:'profile',path:['profiles','local']},'inside'),false);
});
test('can reorder flows without changing their keys', () => {
  const result=moveNode(text,{kind:'flow',path:['flows','main']},{kind:'flow',path:['flows','empty']},'after');
  assert.deepEqual(Object.keys(parseDocument(result.text).toJS().flows),['empty','main']);
});
test('fold labels use names, not nested names or YAML-looking strings', () => {
  const state=EditorState.create({doc:text});
  assert.deepEqual(namedFolds(state).map(f=>f.label),['A','Group','B','C']);
  const special=EditorState.create({doc:'steps:\n  - request:\n      path: /fallback\n      body: |\n        name: fake\n  - request:\n      name: "Checkout: payment"\n      path: /pay\n'});
  assert.deepEqual(namedFolds(special).map(f=>f.label),['GET /fallback','Checkout: payment']);
});
test('collapse requests keeps groups visible and navigation reveals folded content', () => {
  let state=EditorState.create({doc:text,extensions:[namedYamlFolding]});
  const effects=collapseNamed(state,true);
  assert.equal(effects.length,3);
  state=state.update({effects}).state;
  assert.equal(revealLine(state,text.indexOf('path: /b')).length,1);
  assert.equal(revealLine(state,text.indexOf('            - request:')).length,1);
  assert.equal(state.doc.toString(),text);
});

test('moves between conditional branches without losing the else list', () => {
  const yaml='flows:\n  f:\n    steps:\n      - if:\n          condition: true\n          then:\n            - request: {name: A, path: /a}\n          else:\n            - request: {name: B, path: /b}\n';
  const prefix=['flows','f','steps','0','if'];
  const result=moveNode(yaml,{kind:'request',path:[...prefix,'then','0','request']},{kind:'request',path:[...prefix,'else','0','request']},'after');
  const branch=parseDocument(result.text).toJS().flows.f.steps[0].if;
  assert.equal(branch.then.length,0);
  assert.deepEqual(branch.else.map((s:any)=>s.request.name),['B','A']);
});
test('moves flow entries between tests', () => {
  const yaml='tests:\n  one:\n    duration: 1m\n    flows:\n      - {flow: f, loops: 2}\n  two:\n    duration: 1m\n    flows: []\n';
  const result=moveNode(yaml,{kind:'workload',path:['tests','one','flows','0']},{kind:'test',path:['tests','two']},'inside');
  assert.deepEqual(result.path,['tests','two','flows','0']);
  assert.equal(parseDocument(result.text).toJS().tests.two.flows[0].loops,2);
});
test('rejects moves that invalidate anchor ordering', () => {
  const yaml='flows:\n  f:\n    steps:\n      - request: {name: A, headers: &headers {Accept: text/plain}}\n      - request: {name: B, headers: *headers}\n';
  assert.throws(()=>moveNode(yaml,{kind:'request',path:['flows','f','steps','1','request']},{kind:'request',path:['flows','f','steps','0','request']},'before'),/alias/);
});
test('does not treat arbitrary request-shaped JSON fields as plan steps', () => {
  const state=EditorState.create({doc:'steps:\n  - request:\n      name: Real\n      body:\n        json:\n          request:\n            name: Fake\n            path: /not-a-step\n'});
  assert.deepEqual(namedFolds(state).map(f=>f.label),['Real']);
});

test('lifts a sampler before its parallel controller and can nest it again', () => {
  const yaml='flows:\n  f:\n    steps:\n      - parallel:\n          steps:\n            - request: {name: A, path: /a}\n            - request: {name: B, path: /b}\n';
  const parent={kind:'parallel',path:['flows','f','steps','0','parallel']};
  const child={kind:'request',path:[...parent.path,'steps','0','request']};
  const lifted=moveNode(yaml,child,parent,'before');
  const steps=parseDocument(lifted.text).toJS().flows.f.steps;
  assert.equal(steps[0].request.name,'A');
  assert.deepEqual(steps[1].parallel.steps.map((s:any)=>s.request.name),['B']);
  const restored=moveNode(lifted.text,{...child,path:lifted.path},{...parent,path:['flows','f','steps','1','parallel']},'inside');
  assert.deepEqual(parseDocument(restored.text).toJS().flows.f.steps[0].parallel.steps.map((s:any)=>s.request.name),['B','A']);
});

test('inserts every supported step into a controller without losing comments', async () => {
  const { elements, insertNode } = await import('../src/lib/plan-edit.ts');
  for (const element of elements) {
    const added = insertNode(text, group, element.kind);
    const steps = parseDocument(added.text).toJS().flows.main.steps;
    assert.deepEqual(steps[1].transaction.steps[1][element.kind], element.value);
    assert.match(added.text, /# A comment/);
    assert.deepEqual(added.path, [...group.path, 'steps', '1', element.kind]);
  }
});
test('inserts siblings, empty flows and conditional branches; uses unique flow keys', async () => {
  const { insertNode } = await import('../src/lib/plan-edit.ts');
  const before = insertNode(text, b, 'script', 'before');
  assert.ok(parseDocument(before.text).toJS().flows.main.steps[1].transaction.steps[0].script.inline);
  const empty = insertNode(text, {kind:'flow',path:['flows','empty']}, 'request');
  assert.equal(parseDocument(empty.text).toJS().flows.empty.steps[0].request.name, 'New request');
  const first = insertNode(text, null, 'flow');
  const second = insertNode(first.text, null, 'flow');
  assert.deepEqual(Object.keys(parseDocument(second.text).toJS().flows), ['main','empty','flow','flow2']);
  assert.throws(() => insertNode(text, {kind:'profile',path:['profiles','local']}, 'request'));
  const conditional = insertNode(text, a, 'if', 'after');
  const child = insertNode(conditional.text,{kind:'if',path:conditional.path},'request');
  assert.equal(parseDocument(child.text).toJS().flows.main.steps[1].if.then.length,1);
});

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

test('YAML completion follows schema context and suggests plan references and local variables', async () => {
  const {yamlSuggestions}=await import('../src/lib/yaml-complete.ts');
  const labels=(text:string)=>yamlSuggestions(text,text.length)?.options.map(o=>o.label) ?? [];
  assert.ok(labels('profiles:\n  local:\n    http:\n      resp').includes('responseTimeout'));
  assert.ok(!labels('profiles:\n  local:\n    http:\n      resp').includes('steps'));
  assert.ok(labels('flows:\n  f:\n    steps:\n      - req').includes('request'));
  assert.ok(labels('flows:\n  f:\n    steps:\n      - request:\n          method: G').includes('GET'));
  assert.ok(labels('shared:\n  headers:\n    api: {Accept: application/json}\nflows:\n  f:\n    steps:\n      - request:\n          useHeaders: [a').includes('api'));
  const vars='profiles:\n  local:\n    variables: {baseUrl: http://localhost}\nflows:\n  f:\n    steps:\n      - set: {token: abc}\n      - request:\n          path: /${to';
  assert.ok(labels(vars).includes('token'));
  assert.ok(labels(vars).includes('baseUrl'));
  assert.equal(yamlSuggestions('path: /$${literal',17),null);
});


test('completion works before typing a value, including references and booleans', async () => {
  const {yamlSuggestions}=await import('../src/lib/yaml-complete.ts');
  const labels=(text:string)=>yamlSuggestions(text,text.length)?.options.map(o=>o.label) ?? [];
  assert.ok(labels('flows:\n  main:\n    steps:\n      - request:\n          method: ').includes('GET'));
  assert.ok(labels('profiles:\n  local: {}\ntests:\n  load:\n    workloads:\n      - profile: ').includes('local'));
  assert.ok(labels('shared:\n  headers:\n    browser: {}\nflows:\n  main:\n    steps:\n      - request:\n          useHeaders: [').includes('browser'));
  assert.ok(labels('flows:\n  main:\n    steps:\n      - request:\n          followRedirects: ').includes('false'));
});

test('variable hints follow the selected flow and replace the suffix at the caret', async () => {
  const {variableNames,yamlSuggestions}=await import('../src/lib/yaml-complete.ts');
  const source=`profiles:
  local: {variables: {shared: yes}}
flows:
  first:
    steps:
      - set: {firstVar: value}
      - script: {inline: "vars.put('scriptVar', 'value')"}
      - request: {path: '/\${firstVar}'}
  second:
    steps:
      - set: {otherVar: value}
`;
  assert.deepEqual(variableNames(source,source.length,['flows','first']),['firstVar','scriptVar','shared']);
  const pos=source.indexOf('${firstVar}')+4;
  const result=yamlSuggestions(source,pos)!;
  const choice=result.options.find(o=>o.label==='firstVar')!;
  const applied=source.slice(0,result.from)+choice.apply+source.slice(result.to??pos);
  assert.equal(applied,source);
});

test('UI suggestions preserve surrounding text and avoid duplicate variable endings', async () => {
  const {variableInputSuggestions}=await import('../src/lib/input-complete.ts');
  const options={text:'profiles: {local: {variables: {token: example}}}'};
  assert.deepEqual(variableInputSuggestions(options,'Bearer ${tok',12)[0],{label:'token',value:'Bearer ${token}',cursor:15});
  const value='Bearer ${token}/suffix';
  assert.equal(variableInputSuggestions(options,value,12)[0].value,value);
  assert.deepEqual(variableInputSuggestions(options,'$${tok',6),[]);
});

test('inlining scripts includes hooks and steps, preserves data, and fails atomically',async()=>{
  const {inlineScriptFiles}=await import('../src/lib/script-storage.ts');
  const source=`flows:
  main:
    steps:
      - script: {file: shared.js}
      - request:
          body: {json: {script: {file: data.js}}}
          after: [{script: {file: shared.js}}]
`;
  let reads=0;
  const result=parseDocument(await inlineScriptFiles(source,async file=>{reads++;assert.equal(file,'shared.js');return 'log.info("hello");\n';})).toJS();
  assert.equal(reads,1);
  assert.equal(result.flows.main.steps[0].script.inline,'log.info("hello");\n');
  assert.equal(result.flows.main.steps[1].request.after[0].script.inline,'log.info("hello");\n');
  assert.equal(result.flows.main.steps[1].request.body.json.script.file,'data.js');
  await assert.rejects(inlineScriptFiles(source,async()=>{throw new Error('Missing file');}),/Missing file/);
});
