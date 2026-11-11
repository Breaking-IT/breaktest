import test from 'node:test';
import assert from 'node:assert/strict';
import {parse} from 'yaml';
import {groupHosts, groupSelection} from '../src/lib/host-groups.ts';
import {toggleEnabled, moveNode, insertNode} from '../src/lib/plan-edit.ts';

test('hosts group by registrable domain without merging public or private suffix tenants', ()=>{
  const groups = groupHosts([['cdn.lotteries-acc.nl', 8],['www.lotteries-acc.nl', 3],['lotteries-acc.nl', 2],['a.example.co.uk', 1],['b.example.co.uk', 1],['other.co.uk', 1],['alice.github.io', 1],['bob.github.io', 1],['127.0.0.1', 2],['localhost', 1]]);
  const group = groups.find(g=>g.domain === 'lotteries-acc.nl')!;
  assert.equal(group.hosts.length, 3); assert.equal(group.requests, 13);
  assert.deepEqual(groupSelection(group, {'cdn.lotteries-acc.nl': true}), {checked: false, indeterminate: true});
  assert.deepEqual(groupSelection(group, Object.fromEntries(group.hosts.map(([h])=>[h,true]))), {checked: true, indeterminate: false});
  assert.deepEqual(groupSelection(group, {}), {checked: false, indeterminate: false});
  assert.equal(groups.find(g=>g.domain==='example.co.uk')?.hosts.length, 2);
  assert(groups.some(g=>g.domain==='alice.github.io')); assert(groups.some(g=>g.domain==='bob.github.io'));
  assert(groups.some(g=>g.domain==='127.0.0.1')); assert(groups.some(g=>g.domain==='localhost'));
});

test('disable preserves scalar and controller nodes, comments, order and drag/drop', ()=>{
  const yaml = 'flows:\n  main:\n    steps:\n      - think: 2s # keep me\n      - transaction:\n          name: Browse\n          steps: []\n';
  const think = {kind:'think', path:['flows','main','steps','0','think']};
  const tx = {kind:'transaction', path:['flows','main','steps','1','transaction']};
  const disabled = toggleEnabled(yaml, think);
  assert.equal(parse(disabled).flows.main.steps[0].enabled, false);
  const moved = moveNode(disabled, think, tx, 'inside');
  assert.equal(parse(moved.text).flows.main.steps[0].transaction.steps[0].enabled, false);
  const enabled = toggleEnabled(moved.text, {kind:'think',path:moved.path});
  assert(!enabled.includes('enabled:')); assert(enabled.includes('# keep me'));
  const controller = toggleEnabled(enabled, {kind:'transaction',path:['flows','main','steps','0','transaction']});
  assert.equal(parse(controller).flows.main.steps[0].enabled, false);
});

test('new elements omit optional defaults and scenario enabling removes the flag', ()=>{
  let text = 'flows: {main: {steps: []}}\nscenarios: {load: {enabled: false, workloads: []}}\n';
  for(const kind of ['request','parallel','while','if']) text=insertNode(text,{kind:'flow',path:['flows','main']},kind).text;
  for(const unnecessary of ['method:', 'maxConcurrency:', 'maxIterations:', 'else:']) assert(!text.includes(unnecessary));
  text=toggleEnabled(text,{kind:'scenario',path:['scenarios','load']});
  assert(!text.includes('enabled:'));
});
