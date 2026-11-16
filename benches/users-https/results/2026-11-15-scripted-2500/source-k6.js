// Many users, each one HTTPS GET per second on its own keep-alive connection.
import http from 'k6/http';
import encoding from 'k6/encoding';
import { check, sleep } from 'k6';
const base = __ENV.BASE_URL || 'https://127.0.0.1:18443';
const users = Number(__ENV.USERS || 2500);
const ramp = __ENV.RAMP || '5s';
const seconds = Number(__ENV.SECONDS || 30);
const rampSeconds = parseFloat(ramp);
export const options = {
  scenarios: {
    many: rampSeconds > 0
      ? {executor: 'ramping-vus', startVUs: 0, stages: [{duration: ramp, target: users}, {duration: `${seconds - rampSeconds}s`, target: users}], gracefulRampDown: '0s', gracefulStop: '0s'}
      : {executor: 'constant-vus', vus: users, duration: `${seconds}s`, gracefulStop: '0s'},
  },
  insecureSkipTLSVerify: true,
  discardResponseBodies: false,
  thresholds: {checks: ['rate==1'], http_req_failed: ['rate==0']},
  noConnectionReuse: false,
  noVUConnectionReuse: false,
};
const vars = {counter: 0, token: 'benchmark-token-0123456789'};
export default function () {
  const began = Date.now();
  const counter = Number(vars.counter) + 1;
  const token = vars.token;
  const stamp = new Date().toISOString();
  const random = Math.floor(Math.random() * 1000000);
  vars.counter = String(counter);
  vars.stamp = stamp;
  vars.encoded = encoding.b64encode(token + '|' + counter + '|' + stamp + '|' + random);
  const response = http.get(`${base}/request/0`, {tags: {name: 'Request'}, headers: {'User-Agent': 'benchmark-client', 'Accept': 'application/octet-stream', 'Accept-Encoding': 'gzip'}});
  const match = /token=(benchmark-token-[0-9]+)/.exec(response.body || '');
  vars.token = match ? match[1] : '';
  check(response, {'status 200': r => r.status === 200, 'payload end': r => (r.body || '').includes('END-OF-PAYLOAD'), 'token': () => vars.token === 'benchmark-token-0123456789'});
  const remaining = 1000 - (Date.now() - began);
  if (remaining > 0) sleep(remaining / 1000);
}
export function handleSummary(data) { return {[__ENV.SUMMARY_FILE || 'k6-summary.json']: JSON.stringify(data, null, 2)}; }
