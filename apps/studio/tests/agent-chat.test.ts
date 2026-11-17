import {test} from 'node:test';
import assert from 'node:assert/strict';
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
