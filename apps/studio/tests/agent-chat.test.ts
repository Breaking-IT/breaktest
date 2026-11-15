import {test} from 'node:test';
import assert from 'node:assert/strict';
import {applyAgentEdit, reloadSaved} from '../src/lib/agent-chat.ts';
import {menuMove, runBlockedMessage} from '../src/lib/run-menu.ts';

test('Run with a plan that cannot be read says so, not that a test is missing',()=>{
  assert.match(runBlockedMessage(2),/plan has 2 errors/);
  assert.match(runBlockedMessage(1),/plan has 1 error;/);
  assert.match(runBlockedMessage(0),/Add a test/);
});

test('the list of tests moves with the arrow keys and wraps',()=>{
  assert.equal(menuMove(0,'ArrowDown',3),1);
  assert.equal(menuMove(2,'ArrowDown',3),0);
  assert.equal(menuMove(0,'ArrowUp',3),2);
  assert.equal(menuMove(-1,'ArrowDown',3),0);
  assert.equal(menuMove(-1,'ArrowUp',3),2);
  assert.equal(menuMove(1,'Home',3),0);
  assert.equal(menuMove(1,'End',3),2);
  assert.equal(menuMove(1,'a',3),null);
  assert.equal(menuMove(0,'ArrowDown',0),null);
});

test('MCP updates the exact live buffer, including unsaved content',()=>{
  assert.equal(applyAgentEdit('/plan.yaml','unsaved',{id:'1',path:'/plan.yaml',expected:'unsaved',text:'updated'}),'updated');
});
test('an agent cannot overwrite typing or a different open document',()=>{
  const edit={id:'1',path:'/plan.yaml',expected:'old',text:'updated'};
  assert.throws(()=>applyAgentEdit('/plan.yaml','user typed',edit),/document changed/i);
  assert.throws(()=>applyAgentEdit('/other.yaml','old',edit),/document changed/i);
});

test('files the agent saved are read again, not dropped, so the plan text stays',async()=>{
  const others:Record<string,{text:string;saved:string}>={
    '/p/breaktest.yaml':{text:'old plan',saved:'old plan'},
    '/p/flows/a.yaml':{text:'typed',saved:'on disk'},
    '/p/flows/gone.yaml':{text:'kept',saved:'kept'},
  };
  const disk:Record<string,string>={'/p/breaktest.yaml':'new plan','/p/flows/a.yaml':'agent'};
  await reloadSaved(others,['/p/breaktest.yaml','/p/flows/a.yaml','/p/flows/gone.yaml','/p/not-open.yaml'],async(file)=>{if(!(file in disk))throw new Error('missing');return disk[file];});
  assert.deepEqual(others['/p/breaktest.yaml'],{text:'new plan',saved:'new plan'});
  // Unsaved typing wins; a file that cannot be read keeps its buffer; nothing is added.
  assert.deepEqual(others['/p/flows/a.yaml'],{text:'typed',saved:'on disk'});
  assert.deepEqual(others['/p/flows/gone.yaml'],{text:'kept',saved:'kept'});
  assert.equal('/p/not-open.yaml' in others,false);
});
