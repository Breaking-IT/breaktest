'use strict';
// Isolate the client-side cost of navigation handles retained by Playwright.
// node --expose-gc tools/playwright-client/benchmark-retention.js [path-to-bundle]
// Use a fresh process for each build. This measures live JS heap, excluding the
// browser, Playwright server and everything else in the load generator.
const assert = require('node:assert/strict');
const path = require('node:path');
const fixture = require('../../crates/bt-engine/tests/browser/playwright-1.65.1.json');
require(process.argv[2] ? path.resolve(process.argv[2]) : '../../crates/bt-engine/src/browser/playwright-client.js');

if (!global.gc) throw new Error('Run with node --expose-gc');
const client = globalThis.__btPlaywrightClient(setTimeout, clearTimeout, performance);
const connection = client.createConnection();
connection.onmessage = () => {};
let context, frame, page;
for (const message of fixture.flatMap(call => call.replies)) {
  if (message.id !== undefined) continue;
  connection.dispatch(message);
  const { type, guid } = message.params;
  if (type === 'BrowserContext') context = guid;
  if (type === 'Frame') frame = { guid };
  if (type === 'Page') page = { guid };
}

const headers = obj => Object.entries(obj).map(([name, value]) => ({ name, value }));
const requestHeaders = headers({
  Accept: 'text/html', 'Accept-Language': 'en-US', Connection: 'keep-alive', 'User-Agent': 'Chromium',
  Referer: 'http://shop.test/', 'Sec-Fetch-Mode': 'navigate', 'Sec-Fetch-Site': 'same-origin', Cookie: 'a=b',
});
const responseHeaders = headers({
  'Cache-Control': 'no-store', 'Content-Type': 'text/html', Date: 'Mon, 01 Jan 2024 00:00:00 GMT',
  Connection: 'keep-alive', 'Content-Length': '232', 'Set-Cookie': 'c=d',
});
const timing = {
  startTime: 1, domainLookupStart: 1, domainLookupEnd: 1, connectStart: 1, secureConnectionStart: 1,
  connectEnd: 1, requestStart: 1, responseStart: 2,
};
function send(method, params) {
  // Each message arrives separately over the wire, with its own header arrays.
  connection.dispatch(JSON.parse(JSON.stringify({ guid: context, method, params })));
}
function navigate(i) {
  const request = { guid: 'request@' + i }, response = { guid: 'response@' + i };
  const url = 'http://shop.test/path?q=' + i;
  send('__create__', { guid: request.guid, type: 'Request', initializer: {
    frame, url, resourceType: 'document', method: 'GET', headers: requestHeaders, isNavigationRequest: true,
  } });
  send('request', { page, request });
  send('__create__', { guid: response.guid, type: 'Response', initializer: {
    request, url, status: 200, statusText: 'OK', headers: responseHeaders, timing, fromServiceWorker: false,
  } });
  send('response', { page, response });
  send('requestFinished', { page, request, response, responseEndTiming: 3 });
}

function heap() {
  global.gc();
  global.gc();
  return process.memoryUsage().heapUsed;
}
const count = 5000;
for (let i = -100; i < 0; i++) navigate(i);
const objects = connection._objects.size;
const start = heap();
for (let i = 0; i < count; i++) navigate(i);
const bytes = heap() - start;
assert.equal(connection._objects.size - objects, 2 * count);
const first = connection._objects.get('response@0');
assert.equal(first.request().headers().cookie, 'a=b');
assert.equal(first.headers()['set-cookie'], 'c=d');
console.log({ count, bytes, bytesPerPair: Math.round(bytes / count) });

// After measuring, exercise a leaf channel that suddenly needs listeners and a child.
async function checkChannel() {
  const owner = first.request();
  assert.deepEqual(owner.eventNames(), []);
  await owner.removeAllListeners(undefined, { behavior: 'wait' });
  let release;
  const gate = new Promise(resolve => { release = resolve; });
  const calls = [];
  owner.on('test', async () => { await gate; calls.push('done'); });
  owner.emit('test');
  const drained = owner.removeAllListeners('test', { behavior: 'wait' }).then(() => calls.push('drained'));
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(calls, []);
  release();
  await drained;
  assert.deepEqual(calls, ['done', 'drained']);
  assert.equal(owner.listenerCount('test'), 0);

  assert.deepEqual(owner._debugScopeState().objects, []);
  connection.dispatch({ guid: owner._guid, method: '__adopt__', params: { guid: first._guid } });
  assert.equal(owner._debugScopeState().objects[0]._guid, first._guid);
  connection.dispatch({ guid: owner._guid, method: '__dispose__', params: { reason: 'gc' } });
  assert.equal(connection._objects.size, objects + 2 * count - 2);
  assert.equal(first._wasCollected, true);
  assert.equal(owner._wasCollected, true);
}
checkChannel().catch(error => {
  console.error(error);
  process.exitCode = 1;
});
