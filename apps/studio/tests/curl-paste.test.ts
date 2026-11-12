import test from 'node:test';
import assert from 'node:assert/strict';
import { countCurl, curlPlanName, looksLikeCurl } from '../src/lib/curl-paste.ts';

test('recognises curl commands, as browsers copy them', () => {
  assert.equal(looksLikeCurl("curl 'https://a.example.com/' -H 'x: y'"), true);
  assert.equal(looksLikeCurl('$ curl https://a.example.com/'), true);
  assert.equal(looksLikeCurl('curl.exe "https://a"'), true);
  assert.equal(looksLikeCurl('wget https://a.example.com/'), false);
  assert.equal(looksLikeCurl(''), false);
});

test('counts the commands of a copy-all, with continuations', () => {
  const all = "curl 'https://a.example.com/one' \\\n  -H 'a: b' ;\ncurl 'https://a.example.com/two' ^\n  -X POST\ncurl x && curl y";
  assert.equal(countCurl(all), 4);
  assert.equal(countCurl('echo hi'), 0);
});

test('names the plan after the first host', () => {
  assert.equal(curlPlanName("curl -X POST 'https://api.example.com:8443/v1?x=1'"), 'api.example.com');
  assert.equal(curlPlanName('curl localhost/x'), 'curl');
});
