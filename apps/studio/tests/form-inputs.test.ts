// The form fields of the request form: the header table and `${…}` completion in inputs, both
// on the form model (the step as data, typescript-forms.ts).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { parseDocument } from 'yaml';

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

test('variable hints follow the selected flow', async () => {
  const {variableNames}=await import('../src/lib/input-complete.ts');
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
  assert.deepEqual(variableNames(source,source.length,['flows','second']),['otherVar','shared']);
});

test('UI suggestions preserve surrounding text and avoid duplicate variable endings', async () => {
  const {variableInputSuggestions}=await import('../src/lib/input-complete.ts');
  const options={text:'profiles: {local: {variables: {token: example}}}'};
  assert.deepEqual(variableInputSuggestions(options,'Bearer ${tok',12)[0],{label:'token',value:'Bearer ${token}',cursor:15});
  const value='Bearer ${token}/suffix';
  assert.equal(variableInputSuggestions(options,value,12)[0].value,value);
  assert.deepEqual(variableInputSuggestions(options,'$${tok',6),[]);
});
