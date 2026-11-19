import { test } from 'node:test';
import assert from 'node:assert/strict';
import { phases, waterfalls } from '../src/lib/result-timing.ts';
import { formatBody } from '../src/lib/format-body.ts';
import { responseViewFormat } from '../src/lib/response-view.ts';
import type { Sample } from '../src/lib/backend.ts';
const sample = (fields: Partial<Sample>): Sample => ({ type:'sample', kind:'request', name:'r', ms:10, startMs:0, transaction:'Same name', transactionId:'one', ok:true, status:200, sent:0, received:0, error:null, url:null, requestHeaders:null, responseHeaders:null, responseBody:null, ...fields });

test('waterfalls preserve parallel overlap and separate repeated transaction names', () => {
  const groups = waterfalls([{flow:'main'}, sample({name:'later',startMs:105}), sample({name:'earlier',startMs:100}), sample({kind:'transaction',name:'Same name',transaction:null,startMs:100,ms:15}), sample({transactionId:'two',startMs:200})]);
  assert.equal(groups.length,2);
  assert.deepEqual(groups[0].requests.map(r=>r.name),['earlier','later']);
  assert.equal(groups[0].start,100); assert.equal(groups[0].span,15);
  assert.equal(groups[1].start,200);
});
test('timing phases exclude overhead and retain setup and earlier exchanges in order', () => {
  const parts = phases(sample({ms:51,responseStats:{dnsMs:2,connectionMs:3,sslMs:4,reused:false,ttfbMs:20,waitMs:10,gapMs:1,priorMs:5,receiveMs:26,totalMs:51,overheadMs:900,source:null,destination:null,tlsVersion:null,encodedBytes:0,decodedBytes:0,compression:null}}));
  assert.equal(parts.reduce((sum,p)=>sum+p.ms,0),51);
  assert.deepEqual(parts.map(p=>p.key),['prior','dns','connect','tls','gap','wait','receive']);
});
test('pretty print formats request JSON and form data and response HTML, JS and CSS',async()=>{
  assert.equal(await formatBody('{"a":1}','content-type: application/json'),'{\n  "a": 1\n}');
  assert.equal(await formatBody('a=hello+world&b=2','content-type: application/x-www-form-urlencoded'),'a = hello world\nb = 2');
  assert.match(await formatBody('<div><p>Hello</p></div>','content-type: text/html'),/\n/);
  assert.match(await formatBody('function f(){return 1;}','content-type: application/javascript'),/\n  return 1;/);
  assert.match(await formatBody('a{color:red}','content-type: text/css'),/\n  color: red;/);
  await assert.rejects(formatBody('{"incomplete":','content-type: application/json'));
});

test('response views are offered for recognizable HTML and valid JSON', () => {
  assert.equal(responseViewFormat('<article><p>Hello</p></article>', ''), 'html');
  assert.equal(responseViewFormat('<span>Hello</span>', 'TEXT/HTML; charset=utf-8'), 'html');
  assert.equal(responseViewFormat('{"ok":true}', 'application/problem+json'), 'json');
  assert.equal(responseViewFormat('[1,2]', 'text/plain'), 'json');
  assert.equal(responseViewFormat('false', 'application/json'), 'json');
  assert.equal(responseViewFormat('[Wed Nov 19] Finished', 'text/plain'), null);
  assert.equal(responseViewFormat('{"incomplete":', 'application/json'), null);
  assert.equal(responseViewFormat('body { color: red; }', 'text/css'), null);
});

test('live transaction waterfall includes initial delay and keeps its origin on completion', () => {
  const requests = [sample({startMs:130,transactionStartMs:100,ms:20}), sample({startMs:135,transactionStartMs:100,ms:30})];
  const live = waterfalls(requests)[0];
  assert.equal(live.start,100);
  assert.equal(live.span,65);
  assert.deepEqual(live.requests.map(r => r.startMs! - live.start),[30,35]);
  const done = waterfalls([...requests, sample({kind:'transaction',name:'Same name',startMs:100,ms:70})])[0];
  assert.equal(done.start,100);
  assert.equal(done.span,70);
});

test('interleaved flows keep separate requests even with identical transaction IDs', () => {
  const a = {flowId:"a", flowName:"First"}, b = {flowId:"b", flowName:"Second"};
  const groups = waterfalls([{flow:"First"},{flow:"Second"},sample(a),sample(b),
    sample({...a, transactionId:"next"}),sample({...b,kind:"transaction"}),sample(a)]);
  assert.deepEqual(groups.map(g=>[g.flow,g.flowStart,g.requests.length,!!g.transaction]),[
    ["First",true,2,false],["First",false,1,false],["Second",true,1,true],
  ]);
});
