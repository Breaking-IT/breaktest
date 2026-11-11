import {test} from 'node:test';
import assert from 'node:assert/strict';
import {applyAgentEdit} from '../src/lib/agent-chat.ts';

test('MCP updates the exact live buffer, including unsaved content',()=>{
  assert.equal(applyAgentEdit('/plan.yaml','unsaved',{id:'1',path:'/plan.yaml',expected:'unsaved',text:'updated'}),'updated');
});
test('an agent cannot overwrite typing or a different open document',()=>{
  const edit={id:'1',path:'/plan.yaml',expected:'old',text:'updated'};
  assert.throws(()=>applyAgentEdit('/plan.yaml','user typed',edit),/document changed/i);
  assert.throws(()=>applyAgentEdit('/other.yaml','old',edit),/document changed/i);
});
