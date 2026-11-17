import test from 'node:test';
import assert from 'node:assert/strict';
import {groupHosts, groupSelection} from '../src/lib/host-groups.ts';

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
