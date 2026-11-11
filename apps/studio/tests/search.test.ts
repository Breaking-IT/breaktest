import {test} from 'node:test';
import assert from 'node:assert/strict';
import {parseDocument} from 'yaml';
import {searchPlan,replaceHits,removeHits,type SearchOptions} from '../src/lib/search-plan.ts';
const yaml=`# keep comment
flows:
  main:
    steps:
      - request:
          name: First
          path: /old/123
          headers: {X-One: old, X-Two: other}
          query: {Name: old, name: other}
          body:
            json:
              before: old
              headers: old
          before:
            - script: {inline: "vars.set('x', 'old')"}
      - parallel:
          steps: []
      - request: {name: Last, path: /old/456}
`;
const make=(kind:string,path:string[],label=kind,children:any[]=[])=>({kind,path,label,children,line:1,detail:''});
const nodes=[make('flow',['flows','main'],'Main',[make('request',['flows','main','steps','0','request'],'First'),make('parallel',['flows','main','steps','1','parallel']),make('request',['flows','main','steps','2','request'],'Last')])];
const options:SearchOptions={query:'old',regex:false,caseSensitive:false,scope:[],areas:[],rowField:'both',types:[],byType:false};
test('scoped field search separates headers, body and scripts, and never returns schema keys',()=>{
  const headers=searchPlan(yaml,nodes,{...options,areas:['headers']});assert.equal(headers.length,1);assert.equal(headers[0].path.at(-1),'X-One');
  assert.equal(searchPlan(yaml,nodes,{...options,areas:['body']}).length,2);
  assert.equal(searchPlan(yaml,nodes,{...options,scope:['flows','main','steps','2']}).length,1);
  assert.equal(searchPlan(yaml,nodes,{...options,query:'headers'}).length,0);
  assert.throws(()=>searchPlan(yaml,nodes,{...options,regex:true,query:'['}));
});
test('regex replacements preserve YAML comments and literal replacements preserve dollar syntax',()=>{
  const opts={...options,regex:true,query:'/old/(\\d+)',areas:['path']};
  const hits=searchPlan(yaml,nodes,opts);const result=replaceHits(yaml,hits,opts,'/new/$1');
  assert.match(result, /keep comment/);assert.equal(parseDocument(result).toJS().flows.main.steps[2].request.path,'/new/456');
  const literal=replaceHits(yaml,searchPlan(yaml,nodes,options),options,'${token}');assert.match(literal,/\$\{token\}/);
  assert.throws(()=>replaceHits(yaml.replace('/old/123','/changed'),hits,opts,'x'),/changed/);
});
test('row removal deduplicates name/value matches; element removal uses descending indices',()=>{
  const opts={...options,areas:['headers'],regex:true,query:'X-One|old'};
  const result=removeHits(yaml,searchPlan(yaml,nodes,opts),true);
  assert.deepEqual(parseDocument(result).toJS().flows.main.steps[0].request.headers,{'X-Two':'other'});
  const removed=removeHits(yaml,searchPlan(yaml,nodes,{...options,areas:['path']}),false);
  assert.equal(parseDocument(removed).toJS().flows.main.steps.length,1);
  assert.ok(parseDocument(removed).toJS().flows.main.steps[0].parallel);
});
test('type flagging includes empty controllers and preprocessor removal leaves its sampler',()=>{
  assert.equal(searchPlan(yaml,nodes,{...options,byType:true,types:['parallel']}).length,1);
  const hooks=searchPlan(yaml,nodes,{...options,byType:true,types:['preprocessor']});assert.equal(hooks.length,1);
  const result=parseDocument(removeHits(yaml,hooks,false)).toJS();assert.equal(result.flows.main.steps[0].request.before.length,0);assert.equal(result.flows.main.steps[0].request.name,'First');
});
test('row rename detects header collisions but keeps case-sensitive query names',()=>{
  const opts={...options,query:'X-One',areas:['headers'],rowField:'names' as const};
  assert.throws(()=>replaceHits(yaml,searchPlan(yaml,nodes,opts),opts,'x-two'),/duplicate/);
  const queryOpts={...options,areas:['parameters'],rowField:'values' as const};
  assert.doesNotThrow(()=>replaceHits(yaml,searchPlan(yaml,nodes,queryOpts),queryOpts,'new'));
});


test('controller cleanup removes nested empty groups but preserves flow roots and request bodies', async () => {
  const {cleanupEmptyControllers}=await import('../src/lib/search-plan.ts');
  const source=`flows:
  main:
    steps:
      - transaction:
          name: Empty parent
          steps:
            - parallel: {steps: []}
      - if:
          condition: 'true'
          then: []
          else:
            - request: {path: /keep, body: {json: {parallel: {steps: []}}}}
  empty: {steps: []}
`;
  const output=parseDocument(cleanupEmptyControllers(source)).toJS();
  assert.equal(output.flows.main.steps.length,1);
  assert.equal(output.flows.main.steps[0].if.else[0].request.path,'/keep');
  assert.deepEqual(output.flows.main.steps[0].if.else[0].request.body.json.parallel.steps,[]);
  assert.deepEqual(output.flows.empty.steps,[]);
});

test('parameter filters do not mistake nested JSON form data for request form fields',()=>{
  const source=yaml.replace('before: old','form: {data: old}');
  const parameterHits=searchPlan(source,nodes,{...options,areas:['parameters']});
  assert.ok(parameterHits.every(h=>h.path.includes('query')));
  const bodyHits=searchPlan(source,nodes,{...options,areas:['body']});
  assert.ok(bodyHits.some(h=>h.path.includes('form')));
});
