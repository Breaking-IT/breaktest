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

test('variable hints follow the selected flow', async () => {
  const {variableNames}=await import('../src/lib/input-complete.ts');
  const source={
    profiles:{local:{variables:{shared:'yes'}}},
    flows:{
      first:{steps:[{set:{firstVar:'value'}},{script:{inline:"vars.put('scriptVar', 'value')"}},{request:{path:'/${firstVar}'}}]},
      second:{steps:[{set:{otherVar:'value'}}]},
    },
  };
  assert.deepEqual(variableNames(source,['flows','first']),['firstVar','scriptVar','shared']);
  assert.deepEqual(variableNames(source,['flows','second']),['otherVar','shared']);
  // Without an item: the variables of every flow.
  assert.deepEqual(variableNames(source),['firstVar','otherVar','scriptVar','shared']);
});

test('UI suggestions preserve surrounding text and avoid duplicate variable endings', async () => {
  const {variableInputSuggestions}=await import('../src/lib/input-complete.ts');
  const options={data:{profiles:{local:{variables:{token:'example'}}}}};
  assert.deepEqual(variableInputSuggestions(options,'Bearer ${tok',12)[0],{label:'token',value:'Bearer ${token}',cursor:15});
  const value='Bearer ${token}/suffix';
  assert.equal(variableInputSuggestions(options,value,12)[0].value,value);
  assert.deepEqual(variableInputSuggestions(options,'$${tok',6),[]);
});
